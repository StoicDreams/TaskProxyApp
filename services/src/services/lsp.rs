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
use std::sync::LazyLock;
use std::sync::atomic::AtomicI64;
use tokio::sync::oneshot;

/// How long a question may take. rust-analyzer can take a while on a large project's first questions.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// The most completion items, references or symbols sent to the window.
const MOST_ITEMS: usize = 500;
/// The largest message read from a server.
const FRAME_MAX: usize = 64 * 1024 * 1024;
const STOPPED: &str = "The language server stopped.";

/* ---- Framing ---- */

/// Writes one message with its header.
pub(crate) fn write_frame(out: &mut dyn Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message)?;
    write!(out, "Content-Length: {}\r\n\r\n", body.len())?;
    out.write_all(&body)?;
    out.flush()
}

/// Reads one message, or None at the end of the stream.
pub(crate) fn read_frame(input: &mut dyn BufRead) -> io::Result<Option<Value>> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line)? == 0 {
            return Ok(None);
        }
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
    writer: Mutex<Box<dyn Write + Send>>,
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
        let connection = Arc::new(Connection {
            writer: Mutex::new(Box::new(writer)),
            pending: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicI64::new(1),
            alive: Arc::new(AtomicBool::new(true)),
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
        let mut writer = self.writer.lock().map_err(|err| err.to_string())?;
        write_frame(&mut **writer, message).map_err(|_| STOPPED.to_string())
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
    child: Mutex<Option<Box<dyn crate::os::BlockingProcess>>>,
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

const FEATURES: [(&str, &str); 10] = [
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
            child: Mutex::new(None),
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
            _ => Err(format!(
                "{} is not something a language server is asked here.",
                kind
            )),
        }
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
                        out.push_str(&plain_snippet(&inner));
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
            String::from("The rename would change files outside the project, so it wasn't made.")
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
                    "The rename would create, rename or delete files, which Task Proxy doesn't do.",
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
static SERVERS: LazyLock<Mutex<Servers>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// Held while a server starts, so two files opening at once start one server.
static STARTING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(|| tokio::sync::Mutex::new(()));

fn key(root: &Path, pack: &str) -> (String, String) {
    (root.to_string_lossy().replace('\\', "/"), pack.to_string())
}

fn running(root: &Path, pack: &str) -> Option<Arc<Server>> {
    let servers = SERVERS.lock().ok()?;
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
    if let Some(server) = running(root, &pack.id) {
        return Ok(server);
    }
    let _starting = STARTING.lock().await;
    if let Some(server) = running(root, &pack.id) {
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
    let (blocking_pack, cwd) = (pack.clone(), root.to_path_buf());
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
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Ok(mut lines) = said.lock() {
                    if lines.len() >= 20 {
                        lines.pop_front();
                    }
                    lines.push_back(line);
                }
            }
        });
    }
    let root_text = root.to_string_lossy().replace('\\', "/");
    let notify_app = app.clone();
    let notify_root = root.to_path_buf();
    let end_app = app.clone();
    let end_key = key(root, &pack.id);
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
            if method == "textDocument/publishDiagnostics"
                && let Some(mut found) = diagnostics(&params, &notify_root)
            {
                found["root"] = Value::String(notify_root.to_string_lossy().replace('\\', "/"));
                crate::events::send(&notify_app, "lsp-diagnostics", found);
            }
        },
        move || {
            // Said once, and only for a server that was running, not one that was asked to stop.
            if forget_ended(&end_key) {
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
    let server = match Server::initialize(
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
    let server = Arc::new(server);
    if let Ok(mut servers) = SERVERS.lock() {
        servers.insert(key(root, &pack.id), server.clone());
    }
    Ok(server)
}

/// Forgets the server kept under `key` once its connection has ended, saying whether one was, and waits for its
/// process in the background (stopping it if it's still there), so none is left behind. A server started again under
/// the same key after the one ending was asked to stop is still running, so it's kept: forgetting it would leave its
/// process running with nothing to stop it.
fn forget_ended(key: &(String, String)) -> bool {
    let ended = {
        let Ok(mut servers) = SERVERS.lock() else {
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
pub(crate) fn stop_others(keep: &str) {
    let keep = keep.replace('\\', "/");
    let leaving: Vec<Arc<Server>> = SERVERS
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
pub(crate) fn stop_pack(pack: &str) {
    let leaving: Vec<Arc<Server>> = SERVERS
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

/// Stops every server, as the app quits.
pub(crate) async fn stop_all() {
    let all: Vec<Arc<Server>> = SERVERS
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
fn server_of(state: &&CurrentProject, path: &str) -> Result<Option<Arc<Server>>, String> {
    let root = project_root(state)?;
    let Some((pack, _)) = super::languages::pack_for(path) else {
        return Ok(None);
    };
    Ok(running(&root, &pack.id))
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
    state: &CurrentProject,
    path: String,
    from_line: usize,
    to_line: usize,
    lines: Vec<String>,
) -> Result<bool, String> {
    match server_of(&state, &path)? {
        Some(server) => server.change(&path, from_line, to_line, lines),
        None => Ok(false),
    }
}

pub(crate) async fn lsp_close(state: &CurrentProject, path: String) -> Result<(), String> {
    match server_of(&state, &path)? {
        Some(server) => server.close(&path),
        None => Ok(()),
    }
}

pub(crate) async fn lsp_saved(state: &CurrentProject, path: String) -> Result<(), String> {
    match server_of(&state, &path)? {
        Some(server) => server.saved(&path),
        None => Ok(()),
    }
}

/// Asks the file's server `kind` (completion, hover, signatureHelp, definition, typeDefinition, references, rename,
/// formatting, documentSymbol or foldingRange) at a place.
pub(crate) async fn lsp_request(
    state: &CurrentProject,
    path: String,
    kind: String,
    line: u32,
    ch: u32,
    extra: Option<Value>,
) -> Result<Value, String> {
    let server = server_of(&state, &path)?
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
    fn kept_server(key: &(String, String), reader: impl Read + Send + 'static) -> Arc<Server> {
        let connection = Connection::start(reader, std::io::sink(), Value::Null, Value::Null, |_, _| {}, || {});
        let server = Arc::new(Server {
            pack_id: key.1.clone(),
            name: key.1.clone(),
            root: PathBuf::from(&key.0),
            connection,
            capabilities: Value::Null,
            docs: Mutex::new(HashMap::new()),
            child: Mutex::new(None),
        });
        SERVERS.lock().unwrap().insert(key.clone(), server.clone());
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
        let key = (String::from("/reaped-project"), String::from("reaped"));
        let server = kept_server(&key, Cursor::new(Vec::new()));
        let waited = Arc::new(AtomicBool::new(false));
        *server.child.lock().unwrap() = Some(Box::new(Waited(waited.clone())));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while server.connection.is_alive() {
            assert!(std::time::Instant::now() < deadline, "the connection never ended");
            std::thread::yield_now();
        }
        assert!(forget_ended(&key));
        while !waited.load(Ordering::SeqCst) || server.child.lock().unwrap().is_some() {
            assert!(std::time::Instant::now() < deadline, "its process was never waited for");
            std::thread::yield_now();
        }
    }

    #[test]
    fn an_old_servers_end_never_forgets_the_server_started_again_in_its_place() {
        let key = (String::from("/forget-ended-project"), String::from("forget-ended"));
        // The server started again under the key still runs (its output stays open).
        let (reads, _still_open) = std::io::pipe().unwrap();
        kept_server(&key, reads);
        assert!(!forget_ended(&key));
        assert!(SERVERS.lock().unwrap().contains_key(&key));
        // One whose output has ended is forgotten.
        let ended = kept_server(&key, Cursor::new(Vec::new()));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while ended.connection.is_alive() {
            assert!(std::time::Instant::now() < deadline, "the connection never ended");
            std::thread::yield_now();
        }
        assert!(forget_ended(&key));
        assert!(!SERVERS.lock().unwrap().contains_key(&key));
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
