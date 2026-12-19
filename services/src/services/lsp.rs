//! The Language Server Protocol client: completion, hover, go to definition and the rest in the Files editor.
//!
//! A language pack (services/languages.rs) names the server for a kind of file. The first time a file of that kind
//! opens in a trusted project, its server starts in the project's folder and stays running for the project, and
//! every open file of that kind is kept in step with it: opened with its text, changed with each edit as the lines it
//! replaced, and closed. The window asks questions about a place in a file and gets plain answers back, with paths
//! relative to the project; places outside the project are left out, since Files can't open them.
//!
//! The server's errors and warnings come as they are found, and go to every screen as `lsp-diagnostics`. A server that
//! stops is said once as `lsp-status`, and starts again when a file of its kind is next opened.
//!
//! The protocol is JSON-RPC over the server's stdin and stdout, each message after a `Content-Length` header.
//! [`Connection`] does that over any reader and writer, so tests run it against a fake server in a thread.
use crate::prelude::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::AtomicI64;
use tokio::sync::oneshot;

/// How long a question may take. rust-analyzer can take a while on a large project's first questions.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// The most completion items, references or symbols sent to the window.
const MOST_ITEMS: usize = 500;
/// The largest message read from a server.
const FRAME_MAX: usize = 64 * 1024 * 1024;
const STOPPED: &str = "The language server stopped.";
/// The longest header line read from a server: `Content-Length` and a number are a few dozen bytes.
const HEADER_MAX: usize = 8 * 1024;
/// The most of one line a server prints about itself that is kept.
const SAID_LINE_MAX: usize = 4 * 1024;
/// The most waiting to be written to a server that isn't reading what it's sent, before it's taken for stopped.
const OUTBOX_MAX: usize = 64 * 1024 * 1024;

/* ---- Framing ---- */

/// Writes one message with its header.
pub(crate) fn write_frame(out: &mut dyn Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    write!(out, "Content-Length: {}\r\n\r\n", body.len())?;
    out.write_all(&body)?;
    out.flush()
}

/// Reads one line through its line end, as bytes, keeping at most `most` of them: the line and whether it was
/// longer, or None at the end of the stream. The rest of a longer line is read and left out when `skip_rest`; else
/// the line is given back as soon as it's too long, the rest unread.
fn read_line_capped(input: &mut dyn BufRead, most: usize, skip_rest: bool) -> io::Result<Option<(Vec<u8>, bool)>> {
    let mut line = Vec::new();
    let mut over = false;
    let mut any = false;
    loop {
        let buffer = match input.fill_buf() {
            Ok(buffer) => buffer,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        if buffer.is_empty() {
            break;
        }
        any = true;
        let (take, ended) = match buffer.iter().position(|byte| *byte == b'\n') {
            Some(at) => (at + 1, true),
            None => (buffer.len(), false),
        };
        let kept = take.min(most - line.len());
        over |= take > kept;
        line.extend_from_slice(&buffer[..kept]);
        if over && !skip_rest {
            input.consume(kept);
            break;
        }
        input.consume(take);
        if ended {
            break;
        }
    }
    Ok(any.then_some((line, over)))
}

/// Reads one message, or None at the end of the stream.
pub(crate) fn read_frame(input: &mut dyn BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        // (A header line of any length was once read whole, so a program printing something else, with no line end,
        // was held in memory for as long as it printed)
        let Some((line, over)) = read_line_capped(input, HEADER_MAX, false)? else {
            return Ok(None);
        };
        if over {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "header too long"));
        }
        let line = String::from_utf8_lossy(&line);
        let line = line.trim_end();
        if line.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let length = length.unwrap_or(0);
    if length > FRAME_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "message too large",
        ));
    }
    let mut body = vec![0; length];
    input.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/* ---- Connection ---- */

type Pending = Mutex<HashMap<i64, oneshot::Sender<Result<Value, String>>>>;

/// One server's JSON-RPC connection: requests wait for their answers, notifications go to `on_notification`, and
/// the server's own requests are answered here.
pub(crate) struct Connection {
    /// The messages to write, in order, to the thread that writes them: a server that stops reading what it's sent
    /// then holds up that thread alone, never whoever sends (an edit is sent with every key typed).
    outbox: Mutex<std::sync::mpsc::Sender<Vec<u8>>>,
    /// The bytes waiting to be written.
    queued: Arc<std::sync::atomic::AtomicUsize>,
    pending: Arc<Pending>,
    next_id: AtomicI64,
    alive: Arc<AtomicBool>,
}

impl Connection {
    /// Starts reading `reader` in a thread. `settings` answers `workspace/configuration`; `on_end` runs once when the
    /// server's output ends.
    pub(crate) fn start(
        reader: impl Read + Send + 'static,
        writer: impl Write + Send + 'static,
        settings: Value,
        folders: Value,
        on_notification: impl Fn(&str, Value) + Send + Sync + 'static,
        on_end: impl FnOnce() + Send + 'static,
    ) -> Arc<Connection> {
        let (outbox, frames) = std::sync::mpsc::channel::<Vec<u8>>();
        let queued = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let written = queued.clone();
        let pending: Arc<Pending> = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let (write_pending, write_alive) = (pending.clone(), alive.clone());
        std::thread::spawn(move || {
            let mut writer = writer;
            for frame in frames {
                let wrote = writer.write_all(&frame).and_then(|_| writer.flush());
                written.fetch_sub(frame.len(), Ordering::SeqCst);
                if wrote.is_err() {
                    // (Its input closed: stopped, so the questions waiting on it end now, and another is started when
                    // a file next needs one, rather than every message failing while it was kept as running)
                    write_alive.store(false, Ordering::SeqCst);
                    if let Ok(mut list) = write_pending.lock() {
                        for (_, waiting) in list.drain() {
                            let _ = waiting.send(Err(STOPPED.to_string()));
                        }
                    }
                    break;
                }
            }
        });
        let connection = Arc::new(Connection {
            outbox: Mutex::new(outbox),
            queued,
            pending,
            next_id: AtomicI64::new(1),
            alive,
        });
        let weak = Arc::downgrade(&connection);
        let pending = connection.pending.clone();
        let alive = connection.alive.clone();
        std::thread::spawn(move || {
            let mut input = BufReader::new(reader);
            while let Ok(Some(message)) = read_frame(&mut input) {
                let method = message
                    .get("method")
                    .and_then(Value::as_str)
                    .map(String::from);
                let id = message.get("id").cloned();
                match (method, id) {
                    (Some(method), Some(id)) => {
                        let answer =
                            server_request(&method, message.get("params"), &settings, &folders);
                        if let Some(connection) = weak.upgrade() {
                            connection.answer(id, answer);
                        }
                    }
                    (Some(method), None) => on_notification(
                        &method,
                        message.get("params").cloned().unwrap_or(Value::Null),
                    ),
                    (None, Some(id)) => {
                        let Some(id) = id.as_i64() else { continue };
                        let waiting = pending.lock().ok().and_then(|mut list| list.remove(&id));
                        if let Some(waiting) = waiting {
                            let result = match message.get("error") {
                                Some(error) => Err(error
                                    .get("message")
                                    .and_then(Value::as_str)
                                    .unwrap_or("The language server refused.")
                                    .to_string()),
                                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
                            };
                            let _ = waiting.send(result);
                        }
                    }
                    (None, None) => {}
                }
            }
            alive.store(false, Ordering::SeqCst);
            if let Ok(mut list) = pending.lock() {
                for (_, waiting) in list.drain() {
                    let _ = waiting.send(Err(STOPPED.to_string()));
                }
            }
            on_end();
        });
        connection
    }

    pub(crate) fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    fn send(&self, message: &Value) -> Result<(), String> {
        if !self.is_alive() {
            return Err(STOPPED.to_string());
        }
        let mut frame = Vec::new();
        write_frame(&mut frame, message).map_err(|_| STOPPED.to_string())?;
        let size = frame.len();
        if self.queued.fetch_add(size, Ordering::SeqCst) + size > OUTBOX_MAX {
            // It isn't reading what it's sent: taken for stopped, so another is started when a file next needs one
            // (and this one's process ended then, `keep_server`).
            self.queued.fetch_sub(size, Ordering::SeqCst);
            self.alive.store(false, Ordering::SeqCst);
            return Err(STOPPED.to_string());
        }
        self.outbox
            .lock()
            .map_err(|err| err.to_string())?
            .send(frame)
            .map_err(|_| STOPPED.to_string())
    }

    pub(crate) fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.send(&serde_json::json!({ "jsonrpc": "2.0", "method": method, "params": params }))
    }

    fn answer(&self, id: Value, answer: Result<Value, (i64, String)>) {
        let message = match answer {
            Ok(result) => serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result }),
            Err((code, message)) => serde_json::json!({
                "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message }
            }),
        };
        let _ = self.send(&message);
    }

    /// Asks the server, and waits for its answer. A question it takes too long over is cancelled.
    pub(crate) async fn request(&self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (sender, receiver) = oneshot::channel();
        self.pending
            .lock()
            .map_err(|err| err.to_string())?
            .insert(id, sender);
        let sent = self.send(
            &serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }),
        );
        if let Err(err) = sent {
            self.forget(id);
            return Err(err);
        }
        match tokio::time::timeout(REQUEST_TIMEOUT, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(STOPPED.to_string()),
            Err(_) => {
                self.forget(id);
                let _ = self.notify("$/cancelRequest", serde_json::json!({ "id": id }));
                Err(String::from("The language server took too long to answer."))
            }
        }
    }

    fn forget(&self, id: i64) {
        if let Ok(mut list) = self.pending.lock() {
            list.remove(&id);
        }
    }
}

/// What the client answers a server's own requests with.
fn server_request(
    method: &str,
    params: Option<&Value>,
    settings: &Value,
    folders: &Value,
) -> Result<Value, (i64, String)> {
    match method {
        "workspace/configuration" => {
            let items = params
                .and_then(|params| params.get("items"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Ok(Value::Array(
                items
                    .iter()
                    .map(|item| {
                        let section = item.get("section").and_then(Value::as_str).unwrap_or("");
                        setting(settings, section)
                    })
                    .collect(),
            ))
        }
        "workspace/workspaceFolders" => Ok(folders.clone()),
        "client/registerCapability"
        | "client/unregisterCapability"
        | "window/workDoneProgress/create"
        | "window/showMessageRequest"
        | "workspace/semanticTokens/refresh"
        | "workspace/inlayHint/refresh"
        | "workspace/codeLens/refresh"
        | "workspace/diagnostic/refresh" => Ok(Value::Null),
        // Edits the server asks for on its own are not made: the window makes edits it shows first.
        "workspace/applyEdit" => Ok(serde_json::json!({ "applied": false })),
        _ => Err((-32601, format!("{} is not supported.", method))),
    }
}

/// The value at a dotted `section` of `settings`, or all of them for no section.
fn setting(settings: &Value, section: &str) -> Value {
    if section.is_empty() {
        return settings.clone();
    }
    if let Some(found) = settings.get(section) {
        return found.clone();
    }
    section
        .split('.')
        .try_fold(settings, |value, part| value.get(part))
        .cloned()
        .unwrap_or(Value::Null)
}

/* ---- Documents ---- */

/// A file the server has open, as the server has it.
pub(crate) struct Doc {
    version: i32,
    lines: Vec<String>,
    /// Its language, as it was opened with, to open it again in a server started in this one's place.
    language_id: String,
}

/// Replaces `lines[from..to]` with `new` and returns the change as the protocol says it: a range and its new text.
pub(crate) fn line_change(
    lines: &mut Vec<String>,
    from: usize,
    to: usize,
    new: Vec<String>,
) -> Result<Value, String> {
    let count = lines.len();
    if from > to || to > count || (new.is_empty() && from == 0 && to == count) {
        return Err(String::from("The edit doesn't fit the file."));
    }
    let utf16 = |line: &str| line.encode_utf16().count();
    let (start, end, text) = if to < count {
        let text = new
            .iter()
            .map(|line| format!("{}\n", line))
            .collect::<String>();
        ((from, 0), (to, 0), text)
    } else if from > 0 {
        // Through the end of the file, which has no line break after its last line: from the end of the line before.
        let text = new
            .iter()
            .map(|line| format!("\n{}", line))
            .collect::<String>();
        (
            (from - 1, utf16(&lines[from - 1])),
            (count - 1, utf16(&lines[count - 1])),
            text,
        )
    } else {
        (
            (0, 0),
            (count - 1, utf16(&lines[count - 1])),
            new.join("\n"),
        )
    };
    lines.splice(from..to, new);
    Ok(serde_json::json!({
        "range": {
            "start": { "line": start.0, "character": start.1 },
            "end": { "line": end.0, "character": end.1 },
        },
        "text": text,
    }))
}

/* ---- Servers ---- */

/// A running server for one language pack in one project.
pub(crate) struct Server {
    pub(crate) pack_id: String,
    pub(crate) name: String,
    root: PathBuf,
    connection: Arc<Connection>,
    capabilities: Value,
    docs: Mutex<HashMap<String, Doc>>,
    /// Each file's diagnostics as the server sent them, by URI: a request for its fixes sends back those it is about.
    sent_diagnostics: SentDiagnostics,
    child: Mutex<Option<Box<dyn crate::os::BlockingProcess>>>,
    /// The pack it was started for, to start it again (None for one made in a test).
    pack: Option<super::languages::LanguagePack>,
    /// The project's variables it was started with (`project_env`), to start it again when they change.
    env: Vec<(String, String)>,
}

/// Each file's diagnostics as a server sent them, by URI.
pub(crate) type SentDiagnostics = Arc<Mutex<HashMap<String, Vec<Value>>>>;

/// Keeps a `textDocument/publishDiagnostics` notification's diagnostics, as sent, in `kept`.
fn keep_diagnostics(kept: &SentDiagnostics, params: &Value) {
    let (Some(uri), Ok(mut kept)) = (params["uri"].as_str(), kept.lock()) else { return };
    let list: Vec<Value> = params["diagnostics"].as_array().map(|l| l.iter().take(MOST_ITEMS).cloned().collect()).unwrap_or_default();
    if list.is_empty() {
        kept.remove(uri);
    } else {
        kept.insert(uri.to_string(), list);
    }
}

/// Whether a protocol range (`start`, `end`) and the place from `from` to `to` (line, character) overlap or touch.
fn touches(range: &Value, from: (u64, u64), to: (u64, u64)) -> bool {
    let at = |name: &str| (range[name]["line"].as_u64().unwrap_or(0), range[name]["character"].as_u64().unwrap_or(0));
    at("start") <= to && at("end") >= from
}

/// What the window needs to know about a server: whether it runs, and what it can be asked.
#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LspStatus {
    pub pack: String,
    pub language: String,
    /// "running", "untrusted", "missing" (the server wasn't found) or "failed".
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    pub features: Vec<String>,
    pub completion_triggers: Vec<String>,
    pub signature_triggers: Vec<String>,
}

const FEATURES: [(&str, &str); 11] = [
    ("completion", "completionProvider"),
    ("hover", "hoverProvider"),
    ("signatureHelp", "signatureHelpProvider"),
    ("definition", "definitionProvider"),
    ("references", "referencesProvider"),
    ("rename", "renameProvider"),
    ("formatting", "documentFormattingProvider"),
    ("documentSymbol", "documentSymbolProvider"),
    ("foldingRange", "foldingRangeProvider"),
    ("typeDefinition", "typeDefinitionProvider"),
    ("codeActions", "codeActionProvider"),
];

fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

impl Server {
    /// Starts the protocol with a server already connected: initialize, then initialized.
    pub(crate) async fn initialize(
        connection: Arc<Connection>,
        root: &Path,
        pack_id: &str,
        name: &str,
        options: Option<Value>,
    ) -> Result<Server, String> {
        let root_uri = path_uri(root)?;
        let folder_name = root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let params = serde_json::json!({
            "processId": std::process::id(),
            "clientInfo": { "name": "Task Proxy" },
            "rootUri": root_uri,
            "rootPath": root.to_string_lossy(),
            "workspaceFolders": [{ "uri": root_uri, "name": folder_name }],
            "initializationOptions": options,
            "capabilities": client_capabilities(),
        });
        let result = connection.request("initialize", params).await?;
        connection.notify("initialized", serde_json::json!({}))?;
        Ok(Server {
            pack_id: pack_id.to_string(),
            name: name.to_string(),
            root: root.to_path_buf(),
            connection,
            capabilities: result.get("capabilities").cloned().unwrap_or(Value::Null),
            docs: Mutex::new(HashMap::new()),
            sent_diagnostics: SentDiagnostics::default(),
            child: Mutex::new(None),
            pack: None,
            env: Vec::new(),
        })
    }

    fn has(&self, capability: &str) -> bool {
        self.capabilities
            .get(capability)
            .is_some_and(|value| !value.is_null() && value != &Value::Bool(false))
    }

    pub(crate) fn status(&self) -> LspStatus {
        LspStatus {
            pack: self.pack_id.clone(),
            language: self.name.clone(),
            state: String::from("running"),
            message: None,
            features: FEATURES
                .iter()
                .filter(|(_, capability)| self.has(capability))
                .map(|(feature, _)| feature.to_string())
                .collect(),
            completion_triggers: strings(
                self.capabilities
                    .pointer("/completionProvider/triggerCharacters"),
            ),
            signature_triggers: strings(
                self.capabilities
                    .pointer("/signatureHelpProvider/triggerCharacters"),
            ),
        }
    }

    /// Whether the server wants the whole text with each change, rather than the lines that changed.
    fn wants_full_text(&self) -> bool {
        let sync = &self.capabilities["textDocumentSync"];
        let kind = sync
            .as_i64()
            .or_else(|| sync.get("change").and_then(Value::as_i64));
        kind == Some(1)
    }

    fn uri(&self, path: &str) -> Result<String, String> {
        path_uri(&self.root.join(safe_relative_path(path)?))
    }

    pub(crate) fn open(&self, path: &str, language_id: &str, text: &str) -> Result<(), String> {
        let uri = self.uri(path)?;
        let mut docs = self.docs.lock().map_err(|err| err.to_string())?;
        if docs.remove(path).is_some() {
            self.connection.notify(
                "textDocument/didClose",
                serde_json::json!({ "textDocument": { "uri": uri } }),
            )?;
        }
        self.connection.notify(
            "textDocument/didOpen",
            serde_json::json!({
                "textDocument": { "uri": uri, "languageId": language_id, "version": 1, "text": text }
            }),
        )?;
        docs.insert(
            path.to_string(),
            Doc {
                version: 1,
                lines: text.split('\n').map(String::from).collect(),
                language_id: language_id.to_string(),
            },
        );
        Ok(())
    }

    /// Sends an edit. False when the server doesn't have the file open, so the window opens it again.
    pub(crate) fn change(
        &self,
        path: &str,
        from: usize,
        to: usize,
        lines: Vec<String>,
    ) -> Result<bool, String> {
        let uri = self.uri(path)?;
        let mut docs = self.docs.lock().map_err(|err| err.to_string())?;
        let Some(doc) = docs.get_mut(path) else {
            return Ok(false);
        };
        let change = match line_change(&mut doc.lines, from, to, lines) {
            Ok(change) => change,
            Err(_) => {
                // Out of step with the window: forget the file, so it is opened again with its whole text.
                docs.remove(path);
                return Ok(false);
            }
        };
        doc.version += 1;
        let change = if self.wants_full_text() {
            serde_json::json!({ "text": doc.lines.join("\n") })
        } else {
            change
        };
        self.connection.notify(
            "textDocument/didChange",
            serde_json::json!({
                "textDocument": { "uri": uri, "version": doc.version },
                "contentChanges": [change],
            }),
        )?;
        Ok(true)
    }

    pub(crate) fn close(&self, path: &str) -> Result<(), String> {
        let uri = self.uri(path)?;
        let open = self
            .docs
            .lock()
            .map_err(|err| err.to_string())?
            .remove(path)
            .is_some();
        if open {
            self.connection.notify(
                "textDocument/didClose",
                serde_json::json!({ "textDocument": { "uri": uri } }),
            )?;
        }
        Ok(())
    }

    pub(crate) fn saved(&self, path: &str) -> Result<(), String> {
        let uri = self.uri(path)?;
        if self
            .docs
            .lock()
            .map_err(|err| err.to_string())?
            .contains_key(path)
        {
            self.connection.notify(
                "textDocument/didSave",
                serde_json::json!({ "textDocument": { "uri": uri } }),
            )?;
        }
        Ok(())
    }

    /// Asks `kind` about `path` at `line` and `ch`, and returns the answer as the window uses it.
    pub(crate) async fn ask(
        &self,
        path: &str,
        kind: &str,
        line: u32,
        ch: u32,
        extra: &Value,
    ) -> Result<Value, String> {
        let uri = self.uri(path)?;
        if !self
            .docs
            .lock()
            .map_err(|err| err.to_string())?
            .contains_key(path)
        {
            return Err(String::from(
                "The file isn't open with the language server.",
            ));
        }
        let document = serde_json::json!({ "uri": uri });
        let at = serde_json::json!({ "textDocument": document, "position": { "line": line, "character": ch } });
        let root = self.root.as_path();
        match kind {
            "completion" => Ok(completion_items(
                &self
                    .connection
                    .request("textDocument/completion", at)
                    .await?,
            )),
            "hover" => {
                let result = self.connection.request("textDocument/hover", at).await?;
                Ok(serde_json::json!({ "text": markup_text(&result["contents"]) }))
            }
            "signatureHelp" => Ok(signature(
                &self
                    .connection
                    .request("textDocument/signatureHelp", at)
                    .await?,
            )),
            "definition" | "typeDefinition" | "references" => {
                let method = format!("textDocument/{}", kind);
                let mut params = at;
                if kind == "references" {
                    params["context"] = serde_json::json!({ "includeDeclaration": true });
                }
                Ok(locations(
                    &self.connection.request(&method, params).await?,
                    root,
                ))
            }
            "rename" => {
                let new_name = extra
                    .get("newName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if new_name.is_empty() {
                    return Err(String::from("Give the new name."));
                }
                let mut params = at;
                params["newName"] = Value::String(new_name.to_string());
                workspace_edit(
                    &self
                        .connection
                        .request("textDocument/rename", params)
                        .await?,
                    root,
                )
            }
            "formatting" => {
                let tab_size = extra.get("tabSize").and_then(Value::as_u64).unwrap_or(4);
                let spaces = extra
                    .get("insertSpaces")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let params = serde_json::json!({
                    "textDocument": document,
                    "options": { "tabSize": tab_size, "insertSpaces": spaces },
                });
                Ok(text_edits(
                    &self
                        .connection
                        .request("textDocument/formatting", params)
                        .await?,
                ))
            }
            "documentSymbol" => {
                let params = serde_json::json!({ "textDocument": document });
                Ok(symbols(
                    &self
                        .connection
                        .request("textDocument/documentSymbol", params)
                        .await?,
                ))
            }
            "foldingRange" => {
                let params = serde_json::json!({ "textDocument": document });
                Ok(folding(
                    &self
                        .connection
                        .request("textDocument/foldingRange", params)
                        .await?,
                ))
            }
            "codeActions" => {
                // The fixes for what is wrong from (line, ch) to (endLine, endCh)
                let number = |name: &str, or: u32| extra.get(name).and_then(Value::as_u64).unwrap_or(or as u64);
                let (to_line, to_ch) = (number("endLine", line), number("endCh", ch));
                let actions = self.fixes(&uri, (line as u64, ch as u64), (to_line, to_ch), "quickfix").await?;
                Ok(serde_json::json!({ "actions": actions }))
            }
            "fixAll" => {
                // Every fix the server makes at once (Biome's and ESLint's Fix All), over the whole file
                let end = self.docs.lock().ok().and_then(|docs| docs.get(path).map(|doc| {
                    let last = doc.lines.len().saturating_sub(1);
                    (last as u64, doc.lines.get(last).map_or(0, |l| l.encode_utf16().count()) as u64)
                })).unwrap_or((0, 0));
                let actions = self.fixes(&uri, (0, 0), end, "source.fixAll").await?;
                Ok(actions.into_iter().next().unwrap_or(Value::Null))
            }
            _ => Err(format!(
                "{} is not something a language server is asked here.",
                kind
            )),
        }
    }

    /// The server's code actions of `kind` (and kinds under it) for the place from `from` to `to` in the file at `uri`,
    /// sent with the diagnostics there: each that comes with edits (resolved when the server sends them only once
    /// asked) as its title, whether the server prefers it, and its edits by file. Actions that only run a command on
    /// the server are left out, since they'd change files without the window seeing it first.
    async fn fixes(&self, uri: &str, from: (u64, u64), to: (u64, u64), kind: &str) -> Result<Vec<Value>, String> {
        if !self.has("codeActionProvider") {
            return Ok(Vec::new());
        }
        let diagnostics: Vec<Value> = self.sent_diagnostics.lock().ok()
            .and_then(|kept| kept.get(uri).cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|d| kind != "quickfix" || touches(&d["range"], from, to))
            .collect();
        let params = serde_json::json!({
            "textDocument": { "uri": uri },
            "range": { "start": { "line": from.0, "character": from.1 }, "end": { "line": to.0, "character": to.1 } },
            "context": { "diagnostics": diagnostics, "only": [kind], "triggerKind": 1 },
        });
        let answer = self.connection.request("textDocument/codeAction", params).await?;
        let resolves = self.capabilities.pointer("/codeActionProvider/resolveProvider").and_then(Value::as_bool).unwrap_or(false);
        let mut found = Vec::new();
        for action in answer.as_array().into_iter().flatten().take(MOST_ITEMS) {
            // (A bare Command has a string `command` and nothing to look at first)
            if action["command"].is_string() || action.get("disabled").is_some() {
                continue;
            }
            let of_kind = action["kind"].as_str().is_none_or(|k| k == kind || k.starts_with(&format!("{kind}.")));
            if !of_kind {
                continue;
            }
            let mut action = action.clone();
            if action.get("edit").is_none() && resolves {
                action = self.connection.request("codeAction/resolve", action).await.unwrap_or(Value::Null);
            }
            let Some(edit) = action.get("edit").filter(|e| !e.is_null()) else { continue };
            let Ok(files) = workspace_edit(edit, &self.root) else { continue };
            if files["files"].as_object().is_none_or(|f| f.values().all(|e| e.as_array().is_none_or(Vec::is_empty))) {
                continue;
            }
            found.push(serde_json::json!({
                "title": action["title"].as_str().unwrap_or("Fix"),
                "preferred": action["isPreferred"].as_bool().unwrap_or(false),
                "files": files["files"],
            }));
        }
        // (The one the server prefers first)
        found.sort_by_key(|a| !a["preferred"].as_bool().unwrap_or(false));
        Ok(found)
    }

    /// Asks the server to stop, and stops it if it doesn't.
    pub(crate) async fn stop(&self) {
        if self.connection.is_alive() {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                self.connection.request("shutdown", Value::Null),
            )
            .await;
            let _ = self.connection.notify("exit", Value::Null);
        }
        let child = self.child.lock().ok().and_then(|mut child| child.take());
        if let Some(mut child) = child {
            let _ = task::spawn_blocking(move || {
                for _ in 0..20 {
                    if matches!(child.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                child.kill();
                let _ = child.wait();
            })
            .await;
        }
    }
}

/// What this client can do, so servers send what it shows.
fn client_capabilities() -> Value {
    serde_json::json!({
        "general": { "positionEncodings": ["utf-16"] },
        "workspace": { "configuration": true, "workspaceFolders": true, "applyEdit": false },
        "textDocument": {
            "synchronization": { "didSave": true, "dynamicRegistration": false },
            "completion": {
                "completionItem": {
                    "snippetSupport": false,
                    "documentationFormat": ["markdown", "plaintext"],
                    "insertReplaceSupport": false,
                },
                "contextSupport": true,
            },
            "hover": { "contentFormat": ["markdown", "plaintext"] },
            "signatureHelp": {
                "signatureInformation": {
                    "documentationFormat": ["markdown", "plaintext"],
                    "parameterInformation": { "labelOffsetSupport": true },
                },
            },
            "definition": { "linkSupport": true },
            "typeDefinition": { "linkSupport": true },
            "references": {},
            "rename": { "prepareSupport": false },
            "formatting": {},
            "documentSymbol": { "hierarchicalDocumentSymbolSupport": true },
            "foldingRange": { "lineFoldingOnly": true },
            "publishDiagnostics": { "relatedInformation": false },
            "codeAction": {
                "codeActionLiteralSupport": { "codeActionKind": { "valueSet": ["quickfix", "source", "source.fixAll"] } },
                "isPreferredSupport": true,
                "resolveSupport": { "properties": ["edit"] },
            },
        },
    })
}

/* ---- Answers, as the window uses them ---- */

pub(crate) fn path_uri(path: &Path) -> Result<String, String> {
    url::Url::from_file_path(path)
        .map(String::from)
        .map_err(|_| format!("{} is not a full path.", path.display()))
}

/// The path in the project of a file:// URI, or None when it is outside the project.
pub(crate) fn uri_path(uri: &str, root: &Path) -> Option<String> {
    let path = url::Url::parse(uri).ok()?.to_file_path().ok()?;
    let relative = path.strip_prefix(root).ok()?;
    let text = relative.to_string_lossy().replace('\\', "/");
    safe_relative_path(&text).ok()?;
    Some(text)
}

fn range(value: &Value) -> Value {
    let number = |pointer: &str| value.pointer(pointer).and_then(Value::as_u64).unwrap_or(0);
    serde_json::json!({
        "line": number("/start/line"),
        "ch": number("/start/character"),
        "endLine": number("/end/line"),
        "endCh": number("/end/character"),
    })
}

/// Text from MarkupContent, a MarkedString, or a list of them, as markdown.
pub(crate) fn markup_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(list) => list
            .iter()
            .map(markup_text)
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        Value::Object(object) => {
            let text = object.get("value").and_then(Value::as_str).unwrap_or("");
            match object.get("language").and_then(Value::as_str) {
                Some(language) => format!("```{}\n{}\n```", language, text),
                None => text.to_string(),
            }
        }
        _ => String::new(),
    }
}

/// A snippet's text with its tab stops and placeholders filled in plainly: `${1:name}` is `name`, `$1` nothing.
pub(crate) fn plain_snippet(text: &str) -> String {
    plain_snippet_within(text, 0)
}

/// How deep placeholders inside placeholders are filled in: a server's snippet nested deeper (thousands deep, it
/// overflowed the stack and ended the app) keeps the rest as its text.
const SNIPPET_DEPTH: usize = 16;

/// `plain_snippet` for a placeholder `nested` placeholders deep.
fn plain_snippet_within(text: &str, nested: usize) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            }
            '$' if chars.peek() == Some(&'{') => {
                chars.next();
                while chars.peek().is_some_and(char::is_ascii_digit) {
                    chars.next();
                }
                match chars.next() {
                    Some(':') => {
                        // The placeholder's own text, which may hold more placeholders.
                        let mut depth = 1;
                        let mut inner = String::new();
                        for ch in chars.by_ref() {
                            match ch {
                                '{' => depth += 1,
                                '}' => {
                                    depth -= 1;
                                    if depth == 0 {
                                        break;
                                    }
                                }
                                _ => {}
                            }
                            inner.push(ch);
                        }
                        if nested < SNIPPET_DEPTH {
                            out.push_str(&plain_snippet_within(&inner, nested + 1));
                        } else {
                            out.push_str(&inner);
                        }
                    }
                    Some('|') => {
                        // A choice: the first one.
                        let mut choice = String::new();
                        let mut done = false;
                        for ch in chars.by_ref() {
                            if ch == '}' {
                                break;
                            }
                            if ch == ',' || ch == '|' {
                                done = true;
                            }
                            if !done {
                                choice.push(ch);
                            }
                        }
                        out.push_str(&choice);
                    }
                    _ => {}
                }
            }
            '$' if chars.peek().is_some_and(char::is_ascii_digit) => {
                while chars.peek().is_some_and(char::is_ascii_digit) {
                    chars.next();
                }
            }
            _ => out.push(ch),
        }
    }
    out
}

const COMPLETION_KINDS: [&str; 26] = [
    "",
    "text",
    "method",
    "function",
    "constructor",
    "field",
    "variable",
    "class",
    "interface",
    "module",
    "property",
    "unit",
    "value",
    "enum",
    "keyword",
    "snippet",
    "color",
    "file",
    "reference",
    "folder",
    "enum-member",
    "constant",
    "struct",
    "event",
    "operator",
    "type-parameter",
];

pub(crate) fn completion_items(result: &Value) -> Value {
    let (list, incomplete) = match result {
        Value::Array(list) => (list.clone(), false),
        Value::Object(object) => (
            object
                .get("items")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default(),
            object
                .get("isIncomplete")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        ),
        _ => (Vec::new(), false),
    };
    let snippet = |item: &Value| item.get("insertTextFormat").and_then(Value::as_u64) == Some(2);
    let mut items: Vec<Value> = list
        .iter()
        .map(|item| {
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let edit = item.get("textEdit");
            let mut text = edit
                .and_then(|edit| edit.get("newText"))
                .or_else(|| item.get("insertText"))
                .and_then(Value::as_str)
                .unwrap_or(&label)
                .to_string();
            if snippet(item) {
                text = plain_snippet(&text);
            }
            let kind = item.get("kind").and_then(Value::as_u64).unwrap_or(0) as usize;
            let mut out = serde_json::json!({
                "label": label,
                "kind": COMPLETION_KINDS.get(kind).copied().unwrap_or(""),
                "detail": item.get("detail").and_then(Value::as_str).unwrap_or(""),
                "documentation": markup_text(item.get("documentation").unwrap_or(&Value::Null)),
                "insertText": text,
                "filterText": item.get("filterText").and_then(Value::as_str).unwrap_or(&label),
                "sortText": item.get("sortText").and_then(Value::as_str).unwrap_or(&label),
            });
            // An edit with insert and replace ranges uses the insert one.
            if let Some(edit) = edit {
                let place = edit.get("range").or_else(|| edit.get("insert"));
                if let Some(place) = place {
                    out["range"] = range(place);
                }
            }
            out
        })
        .collect();
    items.sort_by(|a, b| a["sortText"].as_str().cmp(&b["sortText"].as_str()));
    let total = items.len();
    items.truncate(MOST_ITEMS);
    serde_json::json!({ "items": items, "incomplete": incomplete || total > MOST_ITEMS })
}

pub(crate) fn signature(result: &Value) -> Value {
    let Some(list) = result.get("signatures").and_then(Value::as_array) else {
        return Value::Null;
    };
    let active = result
        .get("activeSignature")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;
    let Some(chosen) = list.get(active).or_else(|| list.first()) else {
        return Value::Null;
    };
    let label = chosen.get("label").and_then(Value::as_str).unwrap_or("");
    let parameters: Vec<Value> = chosen
        .get("parameters")
        .and_then(Value::as_array)
        .map(|parameters| {
            parameters
                .iter()
                .map(|parameter| match parameter.get("label") {
                    // Offsets into the label, in UTF-16 units.
                    Some(Value::Array(offsets)) => serde_json::json!(offsets),
                    Some(Value::String(text)) => {
                        let at = label
                            .find(text.as_str())
                            .map(|at| label[..at].encode_utf16().count());
                        match at {
                            Some(at) => serde_json::json!([at, at + text.encode_utf16().count()]),
                            None => Value::Null,
                        }
                    }
                    _ => Value::Null,
                })
                .collect()
        })
        .unwrap_or_default();
    let active_parameter = chosen
        .get("activeParameter")
        .or_else(|| result.get("activeParameter"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    serde_json::json!({
        "label": label,
        "documentation": markup_text(chosen.get("documentation").unwrap_or(&Value::Null)),
        "parameters": parameters,
        "active": active_parameter,
    })
}

/// Locations in the project, from a Location, a list of them, or LocationLinks. `outside` counts the ones left out.
pub(crate) fn locations(result: &Value, root: &Path) -> Value {
    let list = match result {
        Value::Array(list) => list.clone(),
        Value::Object(_) => vec![result.clone()],
        _ => Vec::new(),
    };
    let mut found = Vec::new();
    let mut outside = 0;
    for item in &list {
        let uri = item
            .get("uri")
            .or_else(|| item.get("targetUri"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let place = item
            .get("range")
            .or_else(|| item.get("targetSelectionRange"))
            .or_else(|| item.get("targetRange"));
        match (uri_path(uri, root), place) {
            (Some(path), Some(place)) if found.len() < MOST_ITEMS => {
                let mut location = range(place);
                location["path"] = Value::String(path);
                found.push(location);
            }
            _ => outside += 1,
        }
    }
    serde_json::json!({ "locations": found, "outside": outside })
}

pub(crate) fn text_edits(result: &Value) -> Value {
    Value::Array(
        result
            .as_array()
            .map(|edits| {
                edits
                    .iter()
                    .map(|edit| {
                        let mut out = range(&edit["range"]);
                        out["text"] = edit
                            .get("newText")
                            .cloned()
                            .unwrap_or(Value::String(String::new()));
                        out
                    })
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// A rename's edits by file. Refused when it would change a file outside the project, or create, rename or delete one.
pub(crate) fn workspace_edit(result: &Value, root: &Path) -> Result<Value, String> {
    let mut files = serde_json::Map::new();
    let mut add = |uri: &str, edits: &Value| -> Result<(), String> {
        let path = uri_path(uri, root).ok_or_else(|| {
            String::from("The change would reach files outside the project, so it wasn't made.")
        })?;
        let entry = files
            .entry(path)
            .or_insert_with(|| Value::Array(Vec::new()));
        if let (Value::Array(list), Value::Array(more)) = (entry, text_edits(edits)) {
            list.extend(more);
        }
        Ok(())
    };
    if let Some(changes) = result.get("documentChanges").and_then(Value::as_array) {
        for change in changes {
            if change.get("kind").is_some() {
                return Err(String::from(
                    "The change would create, rename or delete files, which Task Proxy doesn't do.",
                ));
            }
            add(
                change
                    .pointer("/textDocument/uri")
                    .and_then(Value::as_str)
                    .unwrap_or(""),
                &change["edits"],
            )?;
        }
    } else if let Some(changes) = result.get("changes").and_then(Value::as_object) {
        for (uri, edits) in changes {
            add(uri, edits)?;
        }
    }
    Ok(serde_json::json!({ "files": files }))
}

const SYMBOL_KINDS: [&str; 27] = [
    "",
    "file",
    "module",
    "namespace",
    "package",
    "class",
    "method",
    "property",
    "field",
    "constructor",
    "enum",
    "interface",
    "function",
    "variable",
    "constant",
    "string",
    "number",
    "boolean",
    "array",
    "object",
    "key",
    "null",
    "enum-member",
    "struct",
    "event",
    "operator",
    "type-parameter",
];

/// Symbols in order, each with its depth, from DocumentSymbols or SymbolInformation.
pub(crate) fn symbols(result: &Value) -> Value {
    fn walk(list: &[Value], depth: usize, out: &mut Vec<Value>) {
        for symbol in list {
            if out.len() >= MOST_ITEMS {
                return;
            }
            let place = symbol
                .get("selectionRange")
                .or_else(|| symbol.get("range"))
                .or_else(|| symbol.pointer("/location/range"))
                .cloned()
                .unwrap_or(Value::Null);
            let kind = symbol.get("kind").and_then(Value::as_u64).unwrap_or(0) as usize;
            let mut item = range(&place);
            item["name"] = symbol
                .get("name")
                .cloned()
                .unwrap_or(Value::String(String::new()));
            item["detail"] = symbol
                .get("detail")
                .cloned()
                .unwrap_or(Value::String(String::new()));
            item["kind"] = Value::String(SYMBOL_KINDS.get(kind).copied().unwrap_or("").to_string());
            item["depth"] = serde_json::json!(depth);
            out.push(item);
            if let Some(children) = symbol.get("children").and_then(Value::as_array) {
                walk(children, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    if let Some(list) = result.as_array() {
        walk(list, 0, &mut out);
    }
    Value::Array(out)
}

pub(crate) fn folding(result: &Value) -> Value {
    Value::Array(
        result
            .as_array()
            .map(|list| {
                list.iter()
                    .filter_map(|range| {
                        let start = range.get("startLine")?.as_u64()?;
                        let end = range.get("endLine")?.as_u64()?;
                        (end > start).then(|| serde_json::json!({ "start": start, "end": end }))
                    })
                    .collect()
            })
            .unwrap_or_default(),
    )
}

/// The errors and warnings in a `publishDiagnostics`, for a file in the project.
pub(crate) fn diagnostics(params: &Value, root: &Path) -> Option<Value> {
    let path = uri_path(params.get("uri")?.as_str()?, root)?;
    let list: Vec<Value> = params
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .take(MOST_ITEMS)
                .map(|item| {
                    let mut out = range(&item["range"]);
                    out["severity"] = Value::String(
                        match item.get("severity").and_then(Value::as_u64).unwrap_or(1) {
                            1 => "error",
                            2 => "warning",
                            3 => "info",
                            _ => "hint",
                        }
                        .to_string(),
                    );
                    out["message"] = item
                        .get("message")
                        .cloned()
                        .unwrap_or(Value::String(String::new()));
                    out["source"] = item
                        .get("source")
                        .cloned()
                        .unwrap_or(Value::String(String::new()));
                    out["code"] = match item.get("code") {
                        Some(Value::Number(number)) => Value::String(number.to_string()),
                        Some(Value::String(text)) => Value::String(text.clone()),
                        _ => Value::String(String::new()),
                    };
                    out
                })
                .collect()
        })
        .unwrap_or_default();
    Some(serde_json::json!({ "path": path, "diagnostics": list }))
}

/* ---- Running servers ---- */

/// The servers running, by project folder and pack.
type Servers = HashMap<(String, String), Arc<Server>>;

/// An app's running servers. Each app has its own: shared by the whole process, one test's app closing its project
/// stopped the servers of every other test's.
#[derive(Clone, Default)]
pub struct LspState {
    servers: Arc<Mutex<Servers>>,
    /// Held while a server starts, so two files opening at once start one server.
    starting: Arc<tokio::sync::Mutex<()>>,
}

fn state_of(app: &AppCtx) -> LspState {
    app.try_state::<LspState>().map(|state| (*state).clone()).unwrap_or_default()
}

fn key(root: &Path, pack: &str) -> (String, String) {
    (root.to_string_lossy().replace('\\', "/"), pack.to_string())
}

fn running(app: &AppCtx, root: &Path, pack: &str) -> Option<Arc<Server>> {
    let state = state_of(app);
    let servers = state.servers.lock().ok()?;
    servers
        .get(&key(root, pack))
        .filter(|server| server.connection.is_alive())
        .cloned()
}

/// Starts the pack's server in `root`, or gives the one running.
async fn server_for(
    app: &AppCtx,
    root: &Path,
    pack: &super::languages::LanguagePack,
) -> Result<Arc<Server>, Box<LspStatus>> {
    if let Some(server) = running(app, root, &pack.id) {
        return Ok(server);
    }
    let state = state_of(app);
    let _starting = state.starting.lock().await;
    if let Some(server) = running(app, root, &pack.id) {
        return Ok(server);
    }
    let failed = |state: &str, message: String| {
        Box::new(LspStatus {
            pack: pack.id.clone(),
            language: pack.name.clone(),
            state: state.to_string(),
            message: Some(message),
            ..Default::default()
        })
    };
    // Finding the server, running its check (up to `CHECK_TIMEOUT`) and starting it wait on the computer, so they run
    // off the async threads (2026-12-09: they ran here, holding up a runtime thread for as long as a check took).
    let os = crate::os::of(app);
    // (The project's variables passed to its programs, as its scripts get them: the C# server restores packages from
    // feeds whose credentials can be among them)
    let env = super::project_env::for_project(app, root).await;
    let (blocking_pack, cwd, vars) = (pack.clone(), root.to_path_buf(), env.clone());
    let started = crate::app::spawn_blocking(move || {
        let pack = blocking_pack;
        let program = match super::languages::check_server(os.as_ref(), &pack) {
            Ok(program) => program,
            Err(super::languages::ServerProblem::Missing) => {
                return Err((
                    "missing",
                    format!(
                        "{} wasn't found. Install it from Languages, in the Plugins tool.",
                        pack.server.command
                    ),
                ));
            }
            Err(super::languages::ServerProblem::Fails(why)) => {
                return Err((
                    "missing",
                    format!(
                        "{} was found, but doesn't run: {} Install it from Languages, in the Plugins tool.",
                        pack.server.command,
                        with_stop(&why)
                    ),
                ));
            }
        };
        let spec = crate::os::Spec::new(program.to_string_lossy())
            .args(pack.server.args.iter().cloned())
            .cwd(&cwd)
            .project_vars(&vars)
            .piped_in()
            .piped_out()
            .piped_err();
        os.start_blocking(&spec)
            .map_err(|err| ("failed", format!("{} couldn't start: {}", pack.server.command, err)))
    })
    .await
    .map_err(|err| failed("failed", format!("{} couldn't start: {}", pack.server.command, err)))?
    .map_err(|(state, message)| failed(state, message))?;
    let mut child = started.process;
    let (Some(stdin), Some(stdout)) = (started.stdin, started.stdout) else {
        child.kill();
        return Err(failed(
            "failed",
            format!("{} couldn't start.", pack.server.command),
        ));
    };
    // What the server prints about itself, read as it comes so its pipe never fills, keeping the last lines to say
    // why it stopped.
    let said = Arc::new(Mutex::new(std::collections::VecDeque::<String>::new()));
    if let Some(stderr) = started.stderr {
        let said = said.clone();
        std::thread::spawn(move || keep_last_lines(stderr, &said));
    }
    let root_text = root.to_string_lossy().replace('\\', "/");
    let notify_app = app.clone();
    let notify_root = root.to_path_buf();
    let sent_diagnostics = SentDiagnostics::default();
    let keep_sent = sent_diagnostics.clone();
    let end_app = app.clone();
    let (end_state, end_key) = (state.clone(), key(root, &pack.id));
    let (end_pack, end_name, end_root) = (pack.id.clone(), pack.name.clone(), root_text.clone());
    let folders = serde_json::json!([{
        "uri": path_uri(root).unwrap_or_default(),
        "name": root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default(),
    }]);
    let connection = Connection::start(
        stdout,
        stdin,
        pack.server.settings.clone().unwrap_or(Value::Null),
        folders,
        move |method, params| {
            if method == "textDocument/publishDiagnostics" {
                keep_diagnostics(&keep_sent, &params);
            }
            if method == "textDocument/publishDiagnostics"
                && let Some(mut found) = diagnostics(&params, &notify_root)
            {
                found["root"] = Value::String(notify_root.to_string_lossy().replace('\\', "/"));
                crate::events::send(&notify_app, "lsp-diagnostics", found);
            }
        },
        move || {
            // Said once, and only for a server that was running, not one that was asked to stop.
            if forget_ended(&end_state, &end_key) {
                crate::events::send(
                    &end_app,
                    "lsp-status",
                    serde_json::json!({
                        "root": end_root, "pack": end_pack, "language": end_name, "state": "stopped",
                        "message": format!("The {} language server stopped. It starts again when a file needs it.", end_name),
                    }),
                );
            }
        },
    );
    let mut server = match Server::initialize(
        connection,
        root,
        &pack.id,
        &pack.name,
        pack.server.initialization_options.clone(),
    )
    .await
    {
        Ok(server) => server,
        Err(err) => {
            child.kill();
            let _ = child.wait();
            let last = said.lock().ok().and_then(|lines| {
                super::languages::last_line(&lines.iter().cloned().collect::<Vec<_>>().join("\n"))
            });
            let why = match last {
                Some(line) => format!("{} It said: {}", with_stop(&err), with_stop(line.trim())),
                None => with_stop(&err),
            };
            return Err(failed(
                "failed",
                format!("{} didn't start. {}", pack.server.command, why),
            ));
        }
    };
    if let Ok(mut slot) = server.child.lock() {
        *slot = Some(child);
    }
    server.pack = Some(pack.clone());
    server.env = env;
    server.sent_diagnostics = sent_diagnostics;
    let server = Arc::new(server);
    keep_server(&state, key(root, &pack.id), server.clone());
    Ok(server)
}

/// Keeps `server` as the one running under `key`. One still kept there is no longer answering (its connection ended
/// as this one started, or it stopped reading what it was sent), or this one wouldn't have been started: its process
/// is ended, never left running with nothing to stop it.
fn keep_server(state: &LspState, key: (String, String), server: Arc<Server>) {
    let replaced = state.servers.lock().ok().and_then(|mut servers| servers.insert(key, server));
    if let Some(old) = replaced {
        crate::app::spawn(async move { old.stop().await });
    }
}

/// Reads what a server prints about itself until its output ends, so its pipe never fills, keeping the last lines in
/// `said`. Read as bytes: text that isn't UTF-8 (a Windows program's own code page) once ended the reading, and the
/// server then stopped for good the next time it printed with its pipe full.
fn keep_last_lines(output: impl Read, said: &Mutex<std::collections::VecDeque<String>>) {
    let mut input = BufReader::new(output);
    while let Ok(Some((line, _))) = read_line_capped(&mut input, SAID_LINE_MAX, true) {
        let line = String::from_utf8_lossy(&line).trim_end_matches(['\r', '\n']).to_string();
        if let Ok(mut lines) = said.lock() {
            if lines.len() >= 20 {
                lines.pop_front();
            }
            lines.push_back(line);
        }
    }
}

/// Forgets the server kept under `key` once its connection has ended, saying whether one was, and waits for its
/// process in the background (stopping it if it's still there), so none is left behind. A server started again under
/// the same key after the one ending was asked to stop is still running, so it's kept: forgetting it would leave its
/// process running with nothing to stop it.
fn forget_ended(state: &LspState, key: &(String, String)) -> bool {
    let ended = {
        let Ok(mut servers) = state.servers.lock() else {
            return false;
        };
        if !servers.get(key).is_some_and(|server| !server.connection.is_alive()) {
            return false;
        }
        servers.remove(key)
    };
    if let Some(server) = ended {
        crate::app::spawn(async move { server.stop().await });
    }
    true
}

/// Text ending in a full stop, to put another sentence after.
fn with_stop(text: &str) -> String {
    let text = text.trim();
    if text.ends_with(['.', '!', '?']) {
        text.to_string()
    } else {
        format!("{}.", text)
    }
}

/// Stops the servers of every project but `keep`, as a project closes.
pub(crate) fn stop_others(app: &AppCtx, keep: &str) {
    let keep = keep.replace('\\', "/");
    let leaving: Vec<Arc<Server>> = state_of(app)
        .servers
        .lock()
        .map(|mut servers| {
            let keys: Vec<_> = servers
                .keys()
                .filter(|(root, _)| *root != keep)
                .cloned()
                .collect();
            keys.into_iter()
                .filter_map(|key| servers.remove(&key))
                .collect()
        })
        .unwrap_or_default();
    for server in leaving {
        crate::app::spawn(async move { server.stop().await });
    }
}

/// Stops the servers of a pack, as it is removed.
pub(crate) fn stop_pack(app: &AppCtx, pack: &str) {
    let leaving: Vec<Arc<Server>> = state_of(app)
        .servers
        .lock()
        .map(|mut servers| {
            let keys: Vec<_> = servers
                .keys()
                .filter(|(_, id)| id == pack)
                .cloned()
                .collect();
            keys.into_iter()
                .filter_map(|key| servers.remove(&key))
                .collect()
        })
        .unwrap_or_default();
    for server in leaving {
        crate::app::spawn(async move { server.stop().await });
    }
}

/// The open project's variables, their values or its environment may have changed: each of its servers started with
/// other values than its programs get now is started again in its place, with the files it had open, so it sees
/// them. Looked at in the background, and only when the project has a server running.
pub(crate) fn env_may_have_changed(app: &AppCtx) {
    let Some(root) = app.try_state::<CurrentProject>().and_then(|p| p.lock().ok().map(|p| p.path.clone())).filter(|p| !p.is_empty()) else {
        return;
    };
    let root_key = root.replace('\\', "/");
    let any = state_of(app).servers.lock().is_ok_and(|servers| servers.keys().any(|(r, _)| *r == root_key));
    if !any {
        return;
    }
    let app = app.clone();
    crate::app::spawn(async move {
        restart_changed(&app, Path::new(&root)).await;
    });
}

/// Starts again each server of the project at `root` whose variables (`project_env`) aren't what its programs get now.
async fn restart_changed(app: &AppCtx, root: &Path) {
    let env = super::project_env::for_project(app, root).await;
    let state = state_of(app);
    let _starting = state.starting.lock().await;
    let root_key = root.to_string_lossy().replace('\\', "/");
    // (Taken out first, so the end of the one stopped isn't said as a server stopping)
    let stale: Vec<Arc<Server>> = state_of(app)
        .servers
        .lock()
        .map(|mut servers| {
            let keys: Vec<_> = servers.iter().filter(|((r, _), server)| *r == root_key && server.pack.is_some() && server.env != env).map(|(key, _)| key.clone()).collect();
            keys.into_iter().filter_map(|key| servers.remove(&key)).collect()
        })
        .unwrap_or_default();
    drop(_starting);
    for old in stale {
        let docs: Vec<(String, String, String)> = old
            .docs
            .lock()
            .map(|docs| docs.iter().map(|(path, doc)| (path.clone(), doc.language_id.clone(), doc.lines.join("\n"))).collect())
            .unwrap_or_default();
        old.stop().await;
        let Some(pack) = old.pack.clone() else { continue };
        match server_for(app, root, &pack).await {
            Ok(server) => {
                for (path, language_id, text) in docs {
                    let _ = server.open(&path, &language_id, &text);
                }
            }
            Err(status) => {
                let mut said = serde_json::to_value(*status).unwrap_or(Value::Null);
                said["root"] = Value::String(root_key.clone());
                crate::events::send(app, "lsp-status", said);
            }
        }
    }
}

/// Stops every server, as the app quits.
pub(crate) async fn stop_all(app: &AppCtx) {
    let all: Vec<Arc<Server>> = state_of(app)
        .servers
        .lock()
        .map(|mut servers| servers.drain().map(|(_, server)| server).collect())
        .unwrap_or_default();
    for server in all {
        server.stop().await;
    }
}

/* ---- Commands ---- */

fn trusted(app: &AppCtx, root: &Path) -> bool {
    app.state::<SharedAppData>()
        .lock()
        .map(|data| crate::services::page_scripts::is_trusted(&data.data, &root.to_string_lossy()))
        .unwrap_or(false)
}

fn project_root(state: &&CurrentProject) -> Result<PathBuf, String> {
    current_project_path(state, "Language server")
}

/// The running server for a file of the open project, if its pack has one running.
fn server_of(app: &AppCtx, state: &&CurrentProject, path: &str) -> Result<Option<Arc<Server>>, String> {
    let root = project_root(state)?;
    let Some((pack, _)) = super::languages::pack_for(path) else {
        return Ok(None);
    };
    Ok(running(app, &root, &pack.id))
}

/// Opens a file with its language's server, starting the server when needed. None when no pack covers the file.
pub(crate) async fn lsp_open(
    app: AppCtx,
    state: &CurrentProject,
    path: String,
    text: String,
) -> Result<Option<LspStatus>, String> {
    safe_relative_path(&path)?;
    let root = project_root(&state)?;
    let Some((pack, language_id)) = super::languages::pack_for(&path) else {
        return Ok(None);
    };
    if !trusted(&app, &root) {
        return Ok(Some(LspStatus {
            pack: pack.id.clone(),
            language: pack.name.clone(),
            state: String::from("untrusted"),
            message: Some(format!(
                "Trust this project to start the {} language server in it.",
                pack.name
            )),
            ..Default::default()
        }));
    }
    let server = match server_for(&app, &root, &pack).await {
        Ok(server) => server,
        Err(status) => return Ok(Some(*status)),
    };
    server.open(&path, &language_id, &text)?;
    Ok(Some(server.status()))
}

/// An edit to an open file, as the lines it replaced. False when the server doesn't have the file, which the window
/// then opens again.
pub(crate) async fn lsp_change(
    app: &AppCtx, state: &CurrentProject,
    path: String,
    from_line: usize,
    to_line: usize,
    lines: Vec<String>,
) -> Result<bool, String> {
    match server_of(app, &state, &path)? {
        Some(server) => server.change(&path, from_line, to_line, lines),
        None => Ok(false),
    }
}

pub(crate) async fn lsp_close(app: &AppCtx, state: &CurrentProject, path: String) -> Result<(), String> {
    match server_of(app, &state, &path)? {
        Some(server) => server.close(&path),
        None => Ok(()),
    }
}

pub(crate) async fn lsp_saved(app: &AppCtx, state: &CurrentProject, path: String) -> Result<(), String> {
    match server_of(app, &state, &path)? {
        Some(server) => server.saved(&path),
        None => Ok(()),
    }
}

/// Asks the file's server `kind` (completion, hover, signatureHelp, definition, typeDefinition, references, rename,
/// formatting, documentSymbol or foldingRange) at a place.
pub(crate) async fn lsp_request(
    app: &AppCtx, state: &CurrentProject,
    path: String,
    kind: String,
    line: u32,
    ch: u32,
    extra: Option<Value>,
) -> Result<Value, String> {
    let server = server_of(app, &state, &path)?
        .ok_or_else(|| String::from("No language server is running for this file."))?;
    server
        .ask(&path, &kind, line, ch, &extra.unwrap_or(Value::Null))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn frames_are_written_and_read_with_their_length() {
        let mut out = Vec::new();
        write_frame(&mut out, &serde_json::json!({ "a": "é" })).unwrap();
        let text = String::from_utf8(out.clone()).unwrap();
        assert!(text.starts_with("Content-Length: 10\r\n\r\n"));
        let mut input = Cursor::new([out.clone(), b"Content-Type: x\r\n".to_vec(), out].concat());
        assert_eq!(
            read_frame(&mut input).unwrap(),
            Some(serde_json::json!({ "a": "é" }))
        );
        assert_eq!(
            read_frame(&mut input).unwrap(),
            Some(serde_json::json!({ "a": "é" }))
        );
        assert_eq!(read_frame(&mut input).unwrap(), None);
    }

    /// A header line is read only as far as a header can be long: what isn't a language server's output, with no
    /// line end, is refused, never gathered for as long as it comes.
    #[test]
    fn a_header_line_that_never_ends_is_refused() {
        let mut input = Cursor::new(vec![b'x'; HEADER_MAX * 4]);
        let refused = read_frame(&mut input).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData);
        assert!((input.position() as usize) < HEADER_MAX * 4, "not read to its end");
        // A header that isn't UTF-8 is passed over, as any header that isn't the length is
        let mut frame = b"X-Note: caf\xe9\r\n".to_vec();
        write_frame(&mut frame, &serde_json::json!({ "a": 1 })).unwrap();
        assert_eq!(read_frame(&mut Cursor::new(frame)).unwrap(), Some(serde_json::json!({ "a": 1 })));
    }

    /// What a server prints about itself is read to its end whatever it holds: text that isn't UTF-8, and a line of
    /// any length, of which only its start is kept.
    #[test]
    fn what_a_server_prints_is_read_to_its_end_whatever_its_encoding() {
        let mut printed = b"starting\r\nerreur: fichier introuvable \xe9\xe8\n".to_vec();
        printed.extend(vec![b'y'; SAID_LINE_MAX * 3]);
        printed.extend(b"\nthe last line\n");
        let said = Mutex::new(std::collections::VecDeque::new());
        keep_last_lines(Cursor::new(printed), &said);
        let said: Vec<String> = said.into_inner().unwrap().into_iter().collect();
        assert_eq!(said.len(), 4, "{said:?}");
        assert_eq!(said[0], "starting");
        assert!(said[1].starts_with("erreur: fichier introuvable"), "{}", said[1]);
        assert_eq!(said[2].len(), SAID_LINE_MAX);
        assert_eq!(said[3], "the last line");
    }

    /// A writer that takes nothing until the test lets it: a server that has stopped reading what it's sent.
    struct Stuck(std::sync::mpsc::Receiver<()>);

    impl Write for Stuck {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A server that stops reading never holds up whoever sends to it (each edit typed is sent), and once more waits
    /// to be written than could be wanted it's taken for stopped.
    #[test]
    fn a_server_that_stops_reading_never_holds_up_what_is_sent_to_it() {
        let (release, held) = std::sync::mpsc::channel::<()>();
        let (reads, _still_open) = std::io::pipe().unwrap();
        let connection = Connection::start(reads, Stuck(held), Value::Null, Value::Null, |_, _| {}, || {});
        let (sent, done) = std::sync::mpsc::channel();
        let sending = connection.clone();
        std::thread::spawn(move || {
            let all: Vec<Result<(), String>> = (0..3).map(|_| sending.notify("textDocument/didChange", serde_json::json!({}))).collect();
            let _ = sent.send(all);
        });
        let all = done.recv_timeout(Duration::from_secs(60)).expect("sending waited on a server that isn't reading");
        assert!(all.iter().all(Result::is_ok), "{all:?}");
        assert!(connection.is_alive());
        let much = "x".repeat(8 * 1024 * 1024);
        let refused = (0..OUTBOX_MAX / much.len() + 2).find_map(|_| connection.notify("textDocument/didChange", serde_json::json!({ "text": much })).err());
        assert_eq!(refused.as_deref(), Some(STOPPED));
        assert!(!connection.is_alive(), "taken for stopped");
        drop(release);
    }

    /// A writer whose other end has closed: a server that closed its input.
    struct Closed;

    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// A server whose input has closed is taken for stopped at once: the question sent ends with that, and it isn't
    /// kept as running (the question waited out its time, and every later message failed while it was).
    #[tokio::test]
    async fn a_server_whose_input_closed_is_taken_for_stopped() {
        let (reads, _still_open) = std::io::pipe().unwrap();
        let connection = Connection::start(reads, Closed, Value::Null, Value::Null, |_, _| {}, || {});
        let asked = tokio::time::timeout(Duration::from_secs(60), connection.request("textDocument/hover", Value::Null)).await.expect("answered");
        assert_eq!(asked.unwrap_err(), STOPPED);
        assert!(!connection.is_alive());
    }

    /// A server started where one no longer answering is still kept ends that one's process, which nothing else
    /// would (it was dropped still running).
    #[tokio::test]
    async fn a_server_started_in_place_of_one_no_longer_answering_ends_its_process() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let played = crate::os::play(&app);
        played.set_session_var("PATH", "/usr/bin").program("fake-ls-kept", |mut call| {
            {
                let mut input = BufReader::new(&mut call.stdin);
                let out = &mut call.stdout;
                while let Ok(Some(message)) = read_frame(&mut input) {
                    match message.get("method").and_then(Value::as_str) {
                        Some("initialize") => {
                            let _ = write_frame(out, &serde_json::json!({ "jsonrpc": "2.0", "id": message["id"], "result": { "capabilities": {} } }));
                        }
                        Some("shutdown") => {
                            let _ = write_frame(out, &serde_json::json!({ "jsonrpc": "2.0", "id": message["id"], "result": null }));
                        }
                        Some("exit") => return 0,
                        _ => {}
                    }
                }
            }
            // (Never told to exit, it doesn't end by itself)
            call.wait_until_ended();
            0
        });
        let pack = super::super::languages::LanguagePack {
            id: String::from("fake-kept"),
            name: String::from("Fake"),
            server: super::super::languages::PackServer { command: String::from("fake-ls-kept"), ..Default::default() },
            ..Default::default()
        };
        let root = dir.path().join("project");
        std::fs::create_dir_all(&root).unwrap();
        let Ok(first) = server_for(&app, &root, &pack).await else { panic!("the first server starts") };
        let first_pid = played.calls_of("fake-ls-kept")[0].pid;
        // (As when it stops reading what it's sent)
        first.connection.alive.store(false, Ordering::SeqCst);
        drop(first);
        let Ok(second) = server_for(&app, &root, &pack).await else { panic!("the second server starts") };
        tokio::time::timeout(Duration::from_secs(60), played.ended(first_pid)).await.expect("the first server's process was left running");
        let second_pid = played.calls_of("fake-ls-kept")[1].pid;
        // (Another app closing its project leaves this one's running: each test's app is its own)
        let (other, _) = crate::app::tests::test_app(&dir.path().join("other"));
        stop_others(&other, "");
        assert!(running(&app, &root, &pack.id).is_some_and(|server| Arc::ptr_eq(&server, &second)), "stopped by another app");
        assert!(played.is_running(second_pid));
        second.stop().await;
        state_of(&app).servers.lock().unwrap().remove(&key(&root, &pack.id));
    }

    /// A language server gets the project's variables marked as environment variables (the C# server restores
    /// packages from a feed that needs them), and is started again with the files it had open when their values
    /// change, so it sees them.
    #[tokio::test]
    async fn a_server_gets_the_projects_marked_variables_and_restarts_when_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let played = crate::os::play(&app);
        played.set_session_var("PATH", "/usr/bin").program("fake-ls-env", |mut call| {
            let mut input = BufReader::new(&mut call.stdin);
            let out = &mut call.stdout;
            while let Ok(Some(message)) = read_frame(&mut input) {
                match message.get("method").and_then(Value::as_str) {
                    Some("initialize") | Some("shutdown") => {
                        let _ = write_frame(out, &serde_json::json!({ "jsonrpc": "2.0", "id": message["id"], "result": { "capabilities": {} } }));
                    }
                    Some("exit") => return 0,
                    _ => {}
                }
            }
            0
        });
        let pack = super::super::languages::LanguagePack {
            id: String::from("fake-env"),
            name: String::from("Fake"),
            server: super::super::languages::PackServer { command: String::from("fake-ls-env"), ..Default::default() },
            ..Default::default()
        };
        let root = dir.path().join("project");
        crate::services::project_env::tests::trusted_project(&app, &root, &["GH_USER|text|", "GH_PAT|secret|"], &[("GH_USER", serde_json::json!("erik")), ("GH_PAT", serde_json::json!("ghp_1"))]);
        let Ok(first) = server_for(&app, &root, &pack).await else { panic!("the server starts") };
        first.open("Program.cs", "csharp", "class A {}").unwrap();
        let call = played.calls_of("fake-ls-env").pop().unwrap();
        assert_eq!((call.var("GH_USER"), call.var("GH_PAT")), (Some("erik"), Some("ghp_1")));
        // Nothing changed: the same server
        restart_changed(&app, &root).await;
        assert_eq!(played.calls_of("fake-ls-env").len(), 1);
        app.state::<CurrentProject>().lock().unwrap().data.insert(String::from("GH_PAT"), serde_json::json!("ghp_2"));
        restart_changed(&app, &root).await;
        let calls = played.calls_of("fake-ls-env");
        assert_eq!(calls.len(), 2, "started again");
        assert_eq!(calls[1].var("GH_PAT"), Some("ghp_2"));
        tokio::time::timeout(Duration::from_secs(60), played.ended(calls[0].pid)).await.expect("the first one ended");
        let second = running(&app, &root, &pack.id).expect("kept in its place");
        assert!(second.docs.lock().unwrap().contains_key("Program.cs"), "its files opened again");
        second.stop().await;
        state_of(&app).servers.lock().unwrap().remove(&key(&root, &pack.id));
    }

    #[test]
    fn line_changes_cover_the_middle_the_end_and_the_whole_file() {
        let apply = |text: &str, change: &Value| {
            // Applies the change as a server would, from its range in UTF-16 units.
            let lines: Vec<&str> = text.split('\n').collect();
            let offset = |line: u64, ch: u64| {
                let before: usize = lines[..line as usize]
                    .iter()
                    .map(|line| line.len() + 1)
                    .sum();
                let units: Vec<u16> = lines[line as usize].encode_utf16().collect();
                before + String::from_utf16(&units[..ch as usize]).unwrap().len()
            };
            let start = offset(
                change["range"]["start"]["line"].as_u64().unwrap(),
                change["range"]["start"]["character"].as_u64().unwrap(),
            );
            let end = offset(
                change["range"]["end"]["line"].as_u64().unwrap(),
                change["range"]["end"]["character"].as_u64().unwrap(),
            );
            format!(
                "{}{}{}",
                &text[..start],
                change["text"].as_str().unwrap(),
                &text[end..]
            )
        };
        let cases: Vec<(&str, usize, usize, Vec<&str>)> = vec![
            ("a\nb\nc", 1, 2, vec!["x", "y"]),
            ("a\nb\nc", 1, 2, vec![]),
            ("a\nb\nc", 2, 3, vec!["z"]),
            ("a\nb\nc", 1, 3, vec![]),
            ("a\nb\nc", 0, 3, vec!["all"]),
            ("é\nañb", 1, 2, vec!["ñ"]),
            ("é\nañb", 0, 1, vec!["one", "two"]),
        ];
        for (text, from, to, new) in cases {
            let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
            let change = line_change(
                &mut lines,
                from,
                to,
                new.iter().map(|line| line.to_string()).collect(),
            )
            .unwrap();
            assert_eq!(
                apply(text, &change),
                lines.join("\n"),
                "{:?} {} {} {:?}",
                text,
                from,
                to,
                new
            );
        }
        let mut lines = vec![String::from("a")];
        assert!(line_change(&mut lines, 0, 1, vec![]).is_err());
        assert!(line_change(&mut lines, 0, 2, vec![String::new()]).is_err());
    }

    #[test]
    fn snippets_are_filled_in_plainly() {
        assert_eq!(plain_snippet("println!(\"$1\")$0"), "println!(\"\")");
        assert_eq!(
            plain_snippet("fn ${1:name}(${2:arg: ${3:u32}}) {}"),
            "fn name(arg: u32) {}"
        );
        assert_eq!(plain_snippet("${1|one,two|}"), "one");
        assert_eq!(plain_snippet("cost \\$5"), "cost $5");
    }

    /// A server's snippet of placeholders nested far deeper than any is written is filled in only so deep, the rest
    /// kept as its text, never followed to its bottom (which overflowed the stack and ended the app).
    #[test]
    fn a_snippet_nested_without_end_is_filled_in_only_so_deep() {
        let deep = 200_000;
        let snippet = format!("{}x{}", "${1:".repeat(deep), "}".repeat(deep));
        let filled = plain_snippet(&snippet);
        let kept = deep - SNIPPET_DEPTH - 1;
        assert_eq!(filled, format!("{}x{}", "${1:".repeat(kept), "}".repeat(kept)));
        let shallow = format!("{}x{}", "${1:".repeat(SNIPPET_DEPTH), "}".repeat(SNIPPET_DEPTH));
        assert_eq!(plain_snippet(&shallow), "x");
    }

    #[test]
    fn answers_are_turned_into_what_the_window_uses() {
        let root = std::env::temp_dir().join("lsp-answers");
        let inside = path_uri(&root.join("src/main.rs")).unwrap();
        let outside = path_uri(&std::env::temp_dir().join("other/lib.rs")).unwrap();
        let place = serde_json::json!({ "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 5 } });
        let found = locations(
            &serde_json::json!([
                { "uri": inside, "range": place },
                { "targetUri": outside, "targetRange": place, "targetSelectionRange": place },
            ]),
            &root,
        );
        assert_eq!(
            found,
            serde_json::json!({
                "locations": [{ "path": "src/main.rs", "line": 1, "ch": 2, "endLine": 1, "endCh": 5 }],
                "outside": 1,
            })
        );
        let items = completion_items(&serde_json::json!({ "isIncomplete": false, "items": [
            { "label": "b", "kind": 3, "insertText": "b(${1:x})", "insertTextFormat": 2, "sortText": "2" },
            { "label": "a", "kind": 6, "documentation": { "kind": "markdown", "value": "**doc**" }, "sortText": "1",
              "textEdit": { "range": place, "newText": "abc" } },
        ]}));
        assert_eq!(items["items"][0]["insertText"], "abc");
        assert_eq!(items["items"][0]["kind"], "variable");
        assert_eq!(items["items"][0]["documentation"], "**doc**");
        assert_eq!(items["items"][0]["range"]["ch"], 2);
        assert_eq!(items["items"][1]["insertText"], "b(x)");
        assert_eq!(
            markup_text(&serde_json::json!([{ "language": "rust", "value": "fn a()" }, "Docs"])),
            "```rust\nfn a()\n```\n\nDocs"
        );
        let help = signature(
            &serde_json::json!({ "signatures": [{ "label": "f(a: u32, b: u32)", "parameters": [{ "label": "a: u32" }, { "label": [10, 16] }] }], "activeParameter": 1 }),
        );
        assert_eq!(help["parameters"], serde_json::json!([[2, 8], [10, 16]]));
        assert_eq!(help["active"], 1);
        let renamed = workspace_edit(&serde_json::json!({ "changes": { inside.clone(): [{ "range": place, "newText": "n" }] } }), &root).unwrap();
        assert_eq!(renamed["files"]["src/main.rs"][0]["text"], "n");
        assert!(
            workspace_edit(
                &serde_json::json!({ "changes": { outside.clone(): [] } }),
                &root
            )
            .is_err()
        );
        assert!(
            workspace_edit(
                &serde_json::json!({ "documentChanges": [{ "kind": "create", "uri": inside }] }),
                &root
            )
            .is_err()
        );
        let listed = symbols(
            &serde_json::json!([{ "name": "A", "kind": 23, "range": place, "selectionRange": place,
            "children": [{ "name": "f", "kind": 6, "range": place, "selectionRange": place }] }]),
        );
        assert_eq!(
            listed
                .as_array()
                .unwrap()
                .iter()
                .map(|item| (
                    item["name"].clone(),
                    item["depth"].clone(),
                    item["kind"].clone()
                ))
                .collect::<Vec<_>>(),
            vec![
                (Value::from("A"), Value::from(0), Value::from("struct")),
                (Value::from("f"), Value::from(1), Value::from("method"))
            ]
        );
        assert_eq!(
            folding(
                &serde_json::json!([{ "startLine": 2, "endLine": 5 }, { "startLine": 3, "endLine": 3 }])
            ),
            serde_json::json!([{ "start": 2, "end": 5 }])
        );
        let found = diagnostics(&serde_json::json!({ "uri": inside, "diagnostics": [{ "range": place, "severity": 2, "message": "unused", "code": 7 }] }), &root).unwrap();
        assert_eq!(found["path"], "src/main.rs");
        assert_eq!(found["diagnostics"][0]["severity"], "warning");
        assert_eq!(found["diagnostics"][0]["code"], "7");
        assert!(
            diagnostics(
                &serde_json::json!({ "uri": outside, "diagnostics": [] }),
                &root
            )
            .is_none()
        );
    }

    /// A fake language server on the other end of two pipes: it answers initialize, completion and hover, sends
    /// diagnostics when a file opens, asks the client for its settings, and records what it was sent.
    fn fake_server() -> (
        std::io::PipeReader,
        std::io::PipeWriter,
        std::sync::mpsc::Receiver<Value>,
    ) {
        let (client_reads, server_writes) = std::io::pipe().unwrap();
        let (server_reads, client_writes) = std::io::pipe().unwrap();
        let (seen, record) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut input = BufReader::new(server_reads);
            let mut out = server_writes;
            while let Ok(Some(message)) = read_frame(&mut input) {
                let _ = seen.send(message.clone());
                let id = message.get("id").cloned();
                match message.get("method").and_then(Value::as_str) {
                    Some("initialize") => {
                        write_frame(&mut out, &serde_json::json!({ "jsonrpc": "2.0", "id": 99, "method": "workspace/configuration",
                            "params": { "items": [{ "section": "fake.check" }] } })).unwrap();
                        write_frame(&mut out, &serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "capabilities": {
                            "textDocumentSync": 2, "hoverProvider": true,
                            "completionProvider": { "triggerCharacters": ["."] } } } })).unwrap();
                    }
                    Some("textDocument/didOpen") => {
                        let uri = message["params"]["textDocument"]["uri"].clone();
                        write_frame(&mut out, &serde_json::json!({ "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                            "params": { "uri": uri, "diagnostics": [{ "range": { "start": { "line": 0, "character": 0 },
                            "end": { "line": 0, "character": 1 } }, "message": "bad" }] } })).unwrap();
                    }
                    Some("textDocument/hover") => {
                        write_frame(&mut out, &serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "contents": "a hover" } })).unwrap();
                    }
                    Some("textDocument/completion") => {
                        write_frame(&mut out, &serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32800, "message": "busy" } })).unwrap();
                    }
                    Some("shutdown") => {
                        write_frame(
                            &mut out,
                            &serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                        )
                        .unwrap();
                    }
                    Some("exit") => return,
                    _ => {}
                }
            }
        });
        (client_reads, client_writes, record)
    }

    fn next(record: &std::sync::mpsc::Receiver<Value>, method: &str) -> Value {
        loop {
            let message = record.recv_timeout(Duration::from_secs(60)).expect(method);
            if message.get("method").and_then(Value::as_str) == Some(method)
                || (method.is_empty() && message.get("method").is_none())
            {
                return message;
            }
        }
    }

    /// A server kept under `key`, its connection reading `reader`.
    fn kept_server(state: &LspState, key: &(String, String), reader: impl Read + Send + 'static) -> Arc<Server> {
        let connection = Connection::start(reader, std::io::sink(), Value::Null, Value::Null, |_, _| {}, || {});
        let server = Arc::new(Server {
            pack_id: key.1.clone(),
            name: key.1.clone(),
            root: PathBuf::from(&key.0),
            connection,
            capabilities: Value::Null,
            docs: Mutex::new(HashMap::new()),
            sent_diagnostics: SentDiagnostics::default(),
            child: Mutex::new(None),
            pack: None,
            env: Vec::new(),
        });
        state.servers.lock().unwrap().insert(key.clone(), server.clone());
        server
    }

    /// A process that says when it's been waited for.
    struct Waited(Arc<AtomicBool>);

    impl crate::os::BlockingProcess for Waited {
        fn id(&self) -> Option<u32> {
            None
        }
        fn wait(&mut self) -> io::Result<crate::os::Exit> {
            self.0.store(true, Ordering::SeqCst);
            Ok(crate::os::Exit { code: Some(0) })
        }
        fn try_wait(&mut self) -> io::Result<Option<crate::os::Exit>> {
            self.0.store(true, Ordering::SeqCst);
            Ok(Some(crate::os::Exit { code: Some(0) }))
        }
        fn kill(&mut self) {}
    }

    /// A server that ends by itself is forgotten and its process waited for, never left behind.
    #[test]
    fn a_server_that_ends_by_itself_has_its_process_waited_for() {
        let state = LspState::default();
        let key = (String::from("/reaped-project"), String::from("reaped"));
        let server = kept_server(&state, &key, Cursor::new(Vec::new()));
        let waited = Arc::new(AtomicBool::new(false));
        *server.child.lock().unwrap() = Some(Box::new(Waited(waited.clone())));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while server.connection.is_alive() {
            assert!(std::time::Instant::now() < deadline, "the connection never ended");
            std::thread::yield_now();
        }
        assert!(forget_ended(&state, &key));
        while !waited.load(Ordering::SeqCst) || server.child.lock().unwrap().is_some() {
            assert!(std::time::Instant::now() < deadline, "its process was never waited for");
            std::thread::yield_now();
        }
    }

    #[test]
    fn an_old_servers_end_never_forgets_the_server_started_again_in_its_place() {
        let state = LspState::default();
        let key = (String::from("/forget-ended-project"), String::from("forget-ended"));
        // The server started again under the key still runs (its output stays open).
        let (reads, _still_open) = std::io::pipe().unwrap();
        kept_server(&state, &key, reads);
        assert!(!forget_ended(&state, &key));
        assert!(state.servers.lock().unwrap().contains_key(&key));
        // One whose output has ended is forgotten.
        let ended = kept_server(&state, &key, Cursor::new(Vec::new()));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while ended.connection.is_alive() {
            assert!(std::time::Instant::now() < deadline, "the connection never ended");
            std::thread::yield_now();
        }
        assert!(forget_ended(&state, &key));
        assert!(!state.servers.lock().unwrap().contains_key(&key));
    }

    /// A server's check waits on the computer off the async threads: a task on the same single thread runs while the
    /// check is going (2026-12-09: the check ran on the thread, so nothing else there ran until it ended).
    #[tokio::test]
    async fn a_servers_check_never_holds_up_the_async_thread() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let heard = Arc::new(AtomicBool::new(false));
        let seen = heard.clone();
        crate::os::play(&app).program("fake-ls-check", move |mut call| {
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            while !seen.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
            call.eprint(if seen.load(Ordering::SeqCst) { "heard the app while checking" } else { "nothing else ran" });
            1
        });
        let pack = super::super::languages::LanguagePack {
            id: String::from("fake-check"),
            name: String::from("Fake"),
            server: super::super::languages::PackServer { command: String::from("fake-ls-check"), check: vec![String::from("--version")], ..Default::default() },
            ..Default::default()
        };
        let flag = heard.clone();
        tokio::spawn(async move { flag.store(true, Ordering::SeqCst) });
        let Err(status) = server_for(&app, &dir.path().join("project"), &pack).await else { panic!("the check failed, so no server") };
        assert!(status.message.as_deref().unwrap_or_default().contains("heard the app while checking"), "{status:?}");
    }

    /// A fake language server offering fixes: its diagnostic at the first line has a quick fix with its edit, one it
    /// sends only once resolved, and a command (never offered); Fix All is a `source.fixAll` action. It records what
    /// it was sent.
    fn fixing_server() -> (std::io::PipeReader, std::io::PipeWriter, std::sync::mpsc::Receiver<Value>) {
        let (client_reads, server_writes) = std::io::pipe().unwrap();
        let (server_reads, client_writes) = std::io::pipe().unwrap();
        let (seen, record) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut input = BufReader::new(server_reads);
            let mut out = server_writes;
            let range = |line: u64, from: u64, to: u64| serde_json::json!({ "start": { "line": line, "character": from }, "end": { "line": line, "character": to } });
            while let Ok(Some(message)) = read_frame(&mut input) {
                let _ = seen.send(message.clone());
                let id = message.get("id").cloned();
                let uri = message["params"]["textDocument"]["uri"].clone();
                let answer = |result: Value| serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result });
                match message.get("method").and_then(Value::as_str) {
                    Some("initialize") => {
                        write_frame(&mut out, &answer(serde_json::json!({ "capabilities": { "textDocumentSync": 2,
                            "codeActionProvider": { "resolveProvider": true } } }))).unwrap();
                    }
                    Some("textDocument/didOpen") => {
                        write_frame(&mut out, &serde_json::json!({ "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics",
                            "params": { "uri": uri, "diagnostics": [
                                { "range": range(0, 4, 7), "message": "use const", "code": "lint/useConst", "source": "fake" },
                                { "range": range(1, 0, 3), "message": "other", "code": "lint/other" }] } })).unwrap();
                    }
                    Some("textDocument/codeAction") => {
                        let edit = |text: &str| serde_json::json!({ "changes": { uri.as_str().unwrap(): [{ "range": range(0, 0, 3), "newText": text }] } });
                        let result = if message["params"]["context"]["only"][0] == "source.fixAll" {
                            serde_json::json!([{ "title": "Fix all", "kind": "source.fixAll.fake", "edit": edit("const") }])
                        } else {
                            serde_json::json!([
                                { "title": "Run a command", "command": "fake.do" },
                                { "title": "Later", "kind": "quickfix.fake", "data": 7 },
                                { "title": "Use const", "kind": "quickfix.fake", "isPreferred": true, "edit": edit("const") },
                                { "title": "Refactor", "kind": "refactor.fake", "edit": edit("x") }])
                        };
                        write_frame(&mut out, &answer(result)).unwrap();
                    }
                    Some("codeAction/resolve") => {
                        let mut action = message["params"].clone();
                        action["edit"] = serde_json::json!({ "changes": { "file:///elsewhere/x.rs": [{ "range": range(0, 0, 1), "newText": "y" }] } });
                        write_frame(&mut out, &answer(action)).unwrap();
                    }
                    Some("shutdown") => write_frame(&mut out, &answer(Value::Null)).unwrap(),
                    Some("exit") => return,
                    _ => {}
                }
            }
        });
        (client_reads, client_writes, record)
    }

    /// A problem's quick fixes come with their edits, preferred first, sent with the diagnostics they're for; Fix All
    /// is the server's own over the whole file. Commands, fixes reaching outside the project and other kinds are left
    /// out.
    #[tokio::test]
    async fn a_problems_fixes_and_fix_all_are_the_servers_own_with_their_edits() {
        let root = std::env::temp_dir().join("lsp-fixing-project");
        let (reads, writes, record) = fixing_server();
        let kept = SentDiagnostics::default();
        let keep = kept.clone();
        let connection = Connection::start(reads, writes, Value::Null, Value::Null, move |method, params| {
            if method == "textDocument/publishDiagnostics" {
                keep_diagnostics(&keep, &params);
            }
        }, || {});
        let mut server = Server::initialize(connection, &root, "fake", "Fake", None).await.unwrap();
        server.sent_diagnostics = kept.clone();
        assert!(server.status().features.contains(&String::from("codeActions")));
        server.open("src/a.ts", "typescript", "let a = 1;\nlet b = 2;").unwrap();
        let start = std::time::Instant::now();
        while kept.lock().unwrap().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(60), "no diagnostics");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let found = server.ask("src/a.ts", "codeActions", 0, 4, &serde_json::json!({ "endLine": 0, "endCh": 7 })).await.unwrap();
        assert_eq!(found["actions"].as_array().unwrap().len(), 1, "{found}");
        assert_eq!(found["actions"][0]["title"], "Use const");
        assert_eq!(found["actions"][0]["files"]["src/a.ts"][0]["text"], "const");
        // (Only the diagnostic it was asked about went with it)
        let asked = next(&record, "textDocument/codeAction");
        let sent = &asked["params"]["context"]["diagnostics"];
        assert_eq!(sent.as_array().unwrap().len(), 1);
        assert_eq!(sent[0]["code"], "lint/useConst");
        let all = server.ask("src/a.ts", "fixAll", 0, 0, &Value::Null).await.unwrap();
        assert_eq!(all["title"], "Fix all");
        assert_eq!(all["files"]["src/a.ts"][0]["text"], "const");
        let asked = next(&record, "textDocument/codeAction");
        assert_eq!(asked["params"]["range"]["end"], serde_json::json!({ "line": 1, "character": 10 }));
        assert_eq!(asked["params"]["context"]["diagnostics"].as_array().unwrap().len(), 2);
        server.stop().await;
    }

    #[tokio::test]
    async fn a_server_is_started_kept_in_step_and_asked() {
        let root = std::env::temp_dir().join("lsp-fake-project");
        let (reads, writes, record) = fake_server();
        let (notes, notified) = std::sync::mpsc::channel();
        let (ended, end) = std::sync::mpsc::channel();
        let connection = Connection::start(
            reads,
            writes,
            serde_json::json!({ "fake": { "check": { "on": true } } }),
            Value::Null,
            move |method, params| {
                let _ = notes.send((method.to_string(), params));
            },
            move || {
                let _ = ended.send(());
            },
        );
        let server = Server::initialize(
            connection,
            &root,
            "fake",
            "Fake",
            Some(serde_json::json!({ "x": 1 })),
        )
        .await
        .unwrap();
        let init = next(&record, "initialize");
        assert_eq!(
            init["params"]["initializationOptions"],
            serde_json::json!({ "x": 1 })
        );
        // The server asked for its settings, and was answered with the section it named.
        let answer = next(&record, "");
        assert_eq!(answer["id"], 99);
        assert_eq!(answer["result"], serde_json::json!([{ "on": true }]));
        next(&record, "initialized");
        assert_eq!(server.status().features, vec!["completion", "hover"]);
        assert_eq!(server.status().completion_triggers, vec!["."]);

        server
            .open("src/main.rs", "rust", "fn a() {}\nlet b;")
            .unwrap();
        let opened = next(&record, "textDocument/didOpen");
        assert_eq!(
            opened["params"]["textDocument"]["text"],
            "fn a() {}\nlet b;"
        );
        let (method, params) = notified.recv_timeout(Duration::from_secs(60)).unwrap();
        assert_eq!(method, "textDocument/publishDiagnostics");
        assert_eq!(
            diagnostics(&params, &root).unwrap()["diagnostics"][0]["message"],
            "bad"
        );

        assert!(
            server
                .change("src/main.rs", 1, 2, vec![String::from("let c;")])
                .unwrap()
        );
        let changed = next(&record, "textDocument/didChange");
        assert_eq!(changed["params"]["textDocument"]["version"], 2);
        assert_eq!(changed["params"]["contentChanges"][0]["text"], "\nlet c;");
        // An edit that doesn't fit what the server has forgets the file, so the window opens it again.
        assert!(!server.change("src/main.rs", 5, 9, vec![]).unwrap());
        assert!(!server.change("src/other.rs", 0, 1, vec![]).unwrap());

        server.open("src/main.rs", "rust", "fn a() {}").unwrap();
        assert_eq!(
            server
                .ask("src/main.rs", "hover", 0, 3, &Value::Null)
                .await
                .unwrap(),
            serde_json::json!({ "text": "a hover" })
        );
        assert_eq!(
            server
                .ask("src/main.rs", "completion", 0, 3, &Value::Null)
                .await,
            Err(String::from("busy"))
        );
        assert!(
            server
                .ask("src/other.rs", "hover", 0, 0, &Value::Null)
                .await
                .is_err()
        );
        assert!(
            server
                .ask("src/main.rs", "anything", 0, 0, &Value::Null)
                .await
                .is_err()
        );
        assert!(server.open("../outside.rs", "rust", "").is_err());

        server.stop().await;
        next(&record, "shutdown");
        next(&record, "exit");
        end.recv_timeout(Duration::from_secs(60)).unwrap();
        assert!(!server.connection.is_alive());
        assert_eq!(
            server.ask("src/main.rs", "hover", 0, 3, &Value::Null).await,
            Err(STOPPED.to_string())
        );
    }
}
