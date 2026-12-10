//! A page's request blocks (`taskproxy-request`, see `taskproxy::services::page_requests`): the request as it will be
//! sent, its secrets masked, with Send; and the answer under it, kept with the project here (`ANSWERS_KEY`, across
//! restarts) until it's sent again: its status, time and size, its headers, and its body (JSON as a tree that folds,
//! or laid out and highlighted; a picture shown). Values it keeps (`@save`) become the page's variables, for the next
//! request or script.

use super::{Incoming, Pages};
use fabric_ui::{TextureId, Ui, vec2};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// Where the project keeps, on this computer, each request block's last answer: `{page#block: answer}`.
pub const ANSWERS_KEY: &str = "_pageAnswers";
/// The most answers kept for a project, the newest kept when there are more.
const MOST_KEPT: usize = 40;
/// The most of an answer's body kept (a picture's isn't kept past this).
const MOST_KEPT_BODY: usize = 256 * 1024;
/// The most of a JSON answer's values drawn as a tree, the rest said to be in Raw.
const MOST_TREE_NODES: usize = 2_000;

/// A picture answered: being decoded, decoded, shown, or why not.
#[derive(Clone, Debug)]
pub enum Picture {
    Reading,
    Decoded(std::sync::Arc<fabric_ui::images::DecodedImage>),
    Shown(TextureId, f32, f32),
    Failed(String),
}

/// A request block's answer, as last sent: busy while it's out, then the answer or why not.
#[derive(Clone, Debug, Default)]
pub struct Sent {
    pub busy: bool,
    /// (Shared, so drawing it each frame copies nothing)
    pub answer: Option<Result<std::rc::Rc<Value>, String>>,
    pub picture: Option<Picture>,
}

/// Each request block's answer, by the page and the block's place on it.
#[derive(Default)]
pub struct Answers {
    pub sent: HashMap<String, Sent>,
    /// The blocks whose kept answer was looked for.
    pub looked: HashSet<String>,
    /// The bodies shown raw rather than as a tree.
    pub raw: HashSet<String>,
    /// Pictures no longer shown, freed at the next frame.
    pub to_free: Vec<TextureId>,
    /// Each JSON body read for its tree, by block, until its answer changes.
    pub parsed: HashMap<String, std::rc::Rc<Value>>,
}

/// An answer as kept with the project: its body cut to `MOST_KEPT_BODY` (a picture's dropped past it).
pub fn kept_answer(answer: &Value) -> Value {
    let mut kept = answer.clone();
    if let Some(body) = kept["body"].as_str().filter(|b| b.len() > MOST_KEPT_BODY) {
        let mut end = MOST_KEPT_BODY;
        while !body.is_char_boundary(end) {
            end -= 1;
        }
        kept["body"] = json!(format!("{}…", &body[..end]));
        kept["cut"] = json!(true);
    }
    if kept["base64"].as_str().is_some_and(|b| b.len() > MOST_KEPT_BODY) {
        kept["base64"] = Value::Null;
    }
    kept
}

/// `kept` (the project's kept answers) with `answer` for `key`, the oldest let go past `MOST_KEPT`.
pub fn with_answer(kept: &Value, key: &str, answer: &Value) -> Value {
    let mut list: Vec<(String, Value)> = kept.as_object().map(|m| m.iter().filter(|(k, _)| *k != key).map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    list.push((key.to_string(), kept_answer(answer)));
    list.sort_by_key(|(_, v)| v["at"].as_i64().unwrap_or(0));
    let extra = list.len().saturating_sub(MOST_KEPT);
    Value::Object(list.into_iter().skip(extra).collect())
}

/// A JSON value as a tree that folds: objects and arrays open at the top two levels, each value on its line.
/// `budget` is how many more values may be drawn.
pub fn json_tree_ui(ui: &mut Ui, name: &str, value: &Value, depth: usize, budget: &mut usize) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    let label = |name: &str, said: String| if name.is_empty() { said } else { format!("{name}: {said}") };
    match value {
        Value::Object(map) => {
            ui.collapsing(&label(name, format!("{{{}}}", map.len())), depth < 2, |ui| {
                for (k, v) in map {
                    json_tree_ui(ui, k, v, depth + 1, budget);
                }
            });
        }
        Value::Array(list) => {
            ui.collapsing(&label(name, format!("[{}]", list.len())), depth < 2, |ui| {
                for (i, v) in list.iter().enumerate() {
                    json_tree_ui(ui, &i.to_string(), v, depth + 1, budget);
                }
            });
        }
        leaf => {
            ui.wrapped_label(&label(name, leaf.to_string()));
        }
    }
    if *budget == 0 && depth == 0 {
        ui.weak("More than can be shown here: see Raw.");
    }
}

/// What a status says: `200 OK`, `404 Not Found`.
pub fn status_text(status: u64) -> String {
    let name = match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    };
    if name.is_empty() { status.to_string() } else { format!("{status} {name}") }
}

/// A size as people read it.
fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{b} bytes"),
    }
}

impl Pages {
    /// The page values a request is sent with: every one the page has (the services fill the `{NAME}`s it names).
    fn request_values(&self) -> Value {
        let mut out = serde_json::Map::new();
        if let Some(loaded) = &self.loaded {
            for (k, v) in &loaded.now.fields {
                out.insert(k.clone(), Value::String(v.clone()));
            }
        }
        for (k, v) in &self.values {
            out.insert(k.clone(), Value::String(v.clone()));
        }
        Value::Object(out)
    }

    /// A request block: a bar with its title, Copy and Send, the request as it'll be sent (secrets masked), and its
    /// last answer.
    pub(super) fn request_ui(&mut self, ui: &mut Ui, code: &str, title: &str, index: usize) {
        for old in std::mem::take(&mut self.requests.to_free) {
            ui.ctx().free_image(old);
        }
        let key = format!("{}#{index}", self.loaded.as_ref().map(|l| l.id.as_str()).unwrap_or_default());
        let preview_key = format!("\u{1}request\u{1}{code}");
        let shown = match self.previews.get(&preview_key) {
            Some(masked) => masked.clone(),
            None => {
                if self.asked_previews.insert(preview_key.clone()) {
                    let request = code.to_string();
                    self.call("page_request_preview", json!({ "request": request, "pageValues": self.request_values() }), move |result| {
                        result.ok().and_then(|v| v.as_str().map(String::from)).map(|masked| Incoming::Preview { script: preview_key, masked })
                    });
                }
                code.to_string()
            }
        };
        let theme = ui.theme().clone();
        let busy = self.requests.sent.get(&key).is_some_and(|s| s.busy);
        let mut send = false;
        let name = if title.is_empty() { format!("#{index}") } else { title.to_string() };
        let copy = crate::code_block::bar(ui, title, "http", "Copy request", |row| {
            let r = row.add_enabled(!busy, |row| crate::icons::button_tip(row, "send", theme.row_height, &format!("Send request: {name}"), "Send Request"));
            send = r.clicked();
        });
        if copy {
            ui.copy_text(&shown);
        }
        // As curl or PowerShell, for sharing (its secrets as hidden as shown)
        if let Ok(request) = taskproxy::services::page_requests::read(&shown) {
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Copy as curl").clicked() {
                    ui.copy_text(taskproxy::services::page_requests::to_curl(&request));
                }
                if ui.small_button("Copy as PowerShell").clicked() {
                    ui.copy_text(taskproxy::services::page_requests::to_powershell(&request));
                }
            });
        }
        crate::code_block::lines(ui, &shown, self.highlights.tokens(&crate::code_block::block_path("http"), &shown), false);
        if send {
            self.send_request(code, &key, false);
        }
        // (The answer kept from before, once)
        if !self.requests.sent.contains_key(&key) && self.requests.looked.insert(key.clone())
            && let Some((_, kept)) = taskproxy::shell_view::project_value(&self.app, ANSWERS_KEY)
            && let Some(answer) = kept.get(&key).filter(|a| a.is_object())
        {
            let answer = answer.clone();
            self.requests.parsed.remove(&key);
            self.requests.sent.insert(key.clone(), Sent { busy: false, answer: Some(Ok(std::rc::Rc::new(answer.clone()))), picture: None });
            self.decode_picture(&key, &answer);
        }
        let Some(sent) = self.requests.sent.get(&key).cloned() else { return };
        if sent.busy {
            ui.weak("Sending…");
            return;
        }
        match sent.answer {
            Some(Err(err)) => {
                crate::widgets::alert(ui, &err, "danger", false);
            }
            Some(Ok(answer)) => self.answer_ui(ui, &key, &answer),
            None => {}
        }
    }

    /// Sends a request block, asking first in a protected environment unless `confirmed`.
    pub(super) fn send_request(&mut self, code: &str, key: &str, confirmed: bool) {
        if !confirmed && let Some(env) = self.protected_now() {
            let deletes = crate::protect::deletes_data(code);
            self.confirm_env.ask(super::EnvAsk::Request { code: code.to_string(), key: key.to_string() }, env, deletes);
            return;
        }
        self.requests.parsed.remove(key);
        if let Some(Sent { picture: Some(Picture::Shown(old, _, _)), .. }) = self.requests.sent.insert(key.to_string(), Sent { busy: true, answer: None, picture: None }) {
            self.requests.to_free.push(old);
        }
        let (request, answer_key, project) = (code.to_string(), key.to_string(), self.open_project_id());
        self.call("page_request", json!({ "request": request, "pageValues": self.request_values(), "confirmed": confirmed }), move |result| Some(Incoming::Answered { key: answer_key, project, result }));
    }

    /// An answer: its status, time and size; its headers, folded; and its body, with Copy.
    fn answer_ui(&mut self, ui: &mut Ui, key: &str, answer: &Value) {
        let status = answer["status"].as_u64().unwrap_or(0);
        let variant = match status {
            200..=299 => "success",
            300..=399 => "info",
            _ => "danger",
        };
        let said = format!("{} · {} ms · {}", status_text(status), answer["ms"].as_u64().unwrap_or(0), size(answer["size"].as_u64().unwrap_or(0)));
        crate::widgets::alert(ui, &said, variant, false);
        let saved: Vec<String> = answer["saved"].as_object().map(|s| s.keys().cloned().collect()).unwrap_or_default();
        if !saved.is_empty() {
            ui.weak(&format!("Kept for the page's next requests and scripts: {}", saved.join(", ")));
        }
        let headers: Vec<(String, String)> = answer["headers"].as_array().into_iter().flatten().filter_map(|h| Some((h[0].as_str()?.to_string(), h[1].as_str()?.to_string()))).collect();
        ui.push_id(("answer", key), |ui| {
            ui.collapsing(&format!("Headers ({})", headers.len()), false, |ui| {
                for (k, v) in &headers {
                    ui.wrapped_label(&format!("{k}: {v}"));
                }
            });
            // (Read from the answer kept, never a copy of it each frame: a body can be 5 MB)
            let body = answer["body"].as_str().unwrap_or_default();
            let kind = answer["kind"].as_str().unwrap_or("text");
            if kind == "image" {
                self.answer_picture_ui(ui, key, answer);
                return;
            }
            if kind == "binary" {
                ui.weak(&format!("The answer is binary ({}).", size(answer["size"].as_u64().unwrap_or(0))));
                return;
            }
            if body.is_empty() {
                ui.weak("No body.");
                return;
            }
            let raw = self.requests.raw.contains(key);
            let mut as_raw = usize::from(raw);
            ui.horizontal_wrapped(|ui| {
                ui.label("Body");
                if kind == "json" && ui.segmented(&mut as_raw, &["Tree", "Raw"]).changed() {
                    if as_raw == 1 {
                        self.requests.raw.insert(key.to_string());
                    } else {
                        self.requests.raw.remove(key);
                    }
                }
                if ui.small_button("Copy Body").clicked() {
                    ui.copy_text(body);
                }
            });
            if answer["cut"] == true {
                ui.weak("Only the start of this answer was kept: send it again for all of it.");
            }
            if kind == "json" && !raw
                && let Some(parsed) = self.requests.parsed.get(key).cloned().or_else(|| {
                    let parsed = std::rc::Rc::new(serde_json::from_str::<Value>(body).ok()?);
                    self.requests.parsed.insert(key.to_string(), parsed.clone());
                    Some(parsed)
                })
            {
                let mut budget = MOST_TREE_NODES;
                json_tree_ui(ui, "", &parsed, 0, &mut budget);
                return;
            }
            let language = if kind == "json" { "json" } else { "" };
            let tokens = self.highlights.tokens(&crate::code_block::block_path(language), body);
            crate::code_block::lines(ui, body, tokens, true);
        });
    }

    /// An answered picture, fitted to the page and never drawn larger than it is; or why it can't show.
    fn answer_picture_ui(&mut self, ui: &mut Ui, key: &str, answer: &Value) {
        let Some(sent) = self.requests.sent.get_mut(key) else { return };
        if let Some(Picture::Decoded(image)) = &sent.picture {
            let (width, height) = (image.width, image.height);
            sent.picture = Some(match ui.ctx().load_image(width, height, image.rgba.clone()) {
                Some(texture) => Picture::Shown(texture, width as f32, height as f32),
                None => Picture::Failed(String::from("This picture has no pixels to show.")),
            });
        }
        match &sent.picture {
            Some(Picture::Shown(texture, width, height)) => {
                let scale = (ui.available_width() / width).min(1.0);
                ui.image_labeled(*texture, vec2(width * scale, height * scale), "The answer's picture");
            }
            Some(Picture::Failed(why)) => {
                ui.weak(why);
            }
            Some(Picture::Reading) => {
                ui.weak("Reading the picture…");
            }
            _ => {
                ui.weak(&format!("The answer is a picture ({}).", size(answer["size"].as_u64().unwrap_or(0))));
            }
        }
    }

    /// Decodes an answer's picture off the window's thread, when it is one.
    fn decode_picture(&mut self, key: &str, answer: &Value) {
        let Some(b64) = answer["base64"].as_str().filter(|_| answer["kind"] == "image") else { return };
        if let Some(sent) = self.requests.sent.get_mut(key) {
            sent.picture = Some(Picture::Reading);
        }
        let (inbox, wake, key, b64) = (self.inbox.clone(), self.wake.clone(), key.to_string(), b64.to_string());
        taskproxy::app::spawn_blocking(move || {
            let result = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b64.as_bytes()).map_err(|err| err.to_string()).and_then(|bytes| crate::files::preview::decode_image(&bytes));
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::AnswerPicture { key, result });
            }
            wake();
        });
    }

    /// A picture decoded: shown next frame.
    pub(super) fn answer_picture(&mut self, key: String, result: Result<fabric_ui::images::DecodedImage, String>) {
        if let Some(sent) = self.requests.sent.get_mut(&key) {
            if let Some(Picture::Shown(old, _, _)) = sent.picture.take() {
                self.requests.to_free.push(old);
            }
            sent.picture = Some(match result {
                Ok(image) => Picture::Decoded(std::sync::Arc::new(image)),
                Err(err) => Picture::Failed(err),
            });
        }
    }

    /// Keeps `answer` as `key`'s with the project (by id) it was sent in. Read and changed in its turn, once the
    /// changes sent before it have landed (2026-12-09: built on the answers as the frame saw them, a second answer
    /// before the first's save had landed dropped the first). Why it couldn't be kept is said in the page's bar.
    fn keep_answer(&self, project: String, key: String, answer: Value) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let Some((id, kept)) = taskproxy::shell_view::project_value(&app, ANSWERS_KEY).filter(|(id, _)| *id == project) else { return };
            let all = with_answer(&kept, &key, &answer);
            let saved = match taskproxy::commands::Args::new(json!({ "id": id, "patch": { "set": { ANSWERS_KEY: all } }, "screen": "native-pages" })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let (Err(err), Ok(mut inbox)) = (saved, inbox.lock()) {
                inbox.push(Incoming::Note(format!("The request's answer couldn't be kept with the project: {err}"), "warning"));
                wake();
            }
        });
    }

    /// An answer arrived: kept for its block (and with the project, for after a restart), and the values it keeps
    /// set as the page's variables.
    pub(super) fn answered(&mut self, key: String, project: Option<String>, result: Result<Value, String>) {
        // (Another project opened since it was sent: its answer, values and all, belongs to none shown here)
        if project != self.open_project_id() {
            return;
        }
        let page_shown = self.loaded.as_ref().is_some_and(|l| key.starts_with(&format!("{}#", l.id)));
        if let Ok(answer) = &result {
            // (The values it keeps go to its own page, only while it's the page shown)
            if page_shown && let Some(saved) = answer["saved"].as_object() {
                for (name, value) in saved.clone() {
                    if let Some(value) = value.as_str() {
                        self.set_value(&name, value);
                    }
                }
            }
            if let Some(project) = project.clone() {
                let mut stamped = answer.clone();
                stamped["at"] = json!(crate::clock::now().timestamp_millis());
                self.keep_answer(project, key.clone(), stamped);
            }
        }
        let answer = result.clone();
        self.requests.parsed.remove(&key);
        if let Some(Sent { picture: Some(Picture::Shown(old, _, _)), .. }) = self.requests.sent.insert(key.clone(), Sent { busy: false, answer: Some(result.map(std::rc::Rc::new)), picture: None }) {
            self.requests.to_free.push(old);
        }
        if let Ok(answer) = answer {
            self.decode_picture(&key, &answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_kept_cut_and_the_newest_forty() {
        let big = "x".repeat(MOST_KEPT_BODY + 10);
        let kept = kept_answer(&json!({ "body": big, "base64": big }));
        assert_eq!((kept["body"].as_str().unwrap().len(), kept["cut"].clone(), kept["base64"].clone()), (MOST_KEPT_BODY + "…".len(), json!(true), Value::Null));
        let mut all = json!({});
        for i in 0..45 {
            all = with_answer(&all, &format!("p#{i}"), &json!({ "at": i, "status": 200 }));
        }
        let keys: Vec<&String> = all.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), MOST_KEPT);
        assert!(!all.as_object().unwrap().contains_key("p#0") && all.as_object().unwrap().contains_key("p#44"));
        // Sent again: replaced, not kept twice
        all = with_answer(&all, "p#44", &json!({ "at": 100, "status": 500 }));
        assert_eq!(all["p#44"]["status"], 500);
        assert_eq!(all.as_object().unwrap().len(), MOST_KEPT);
    }

    /// A JSON answer draws as a tree: the top levels open, a value on each line, past the budget nothing more.
    #[test]
    fn a_json_answer_folds_as_a_tree() {
        let value = json!({ "user": { "name": "Ada", "roles": ["admin", "dev"] }, "count": 2 });
        let mut h = fabric_ui::Harness::new(move |ui| {
            let mut budget = MOST_TREE_NODES;
            json_tree_ui(ui, "", &value, 0, &mut budget);
        });
        h.set_size(fabric_ui::vec2(600.0, 400.0)).steps(2);
        h.get_label("count: 2");
        h.get_label("name: \"Ada\"");
        // Three levels down, folded until opened
        assert!(h.query(fabric_ui::Role::Label, "0: \"admin\"").is_none());
        h.click(fabric_ui::Role::Button, "roles: [2]").steps(2);
        h.get_label("0: \"admin\"");
    }

    /// Two answers arriving one after the other are both kept with the project (2026-12-09: each was built on the
    /// answers as the frame saw them, so the second, sent before the first's save landed, dropped the first).
    #[tokio::test(flavor = "multi_thread")]
    async fn two_answers_one_after_the_other_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let args = taskproxy::commands::Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        let mut pages = Pages::new(app.clone(), std::sync::Arc::new(|| {}));
        let project = pages.open_project_id();
        // (The saves wait behind this until it's let go, so neither lands before both answers arrive)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        pages.answered(String::from("p#0"), project.clone(), Ok(json!({ "status": 200 })));
        pages.answered(String::from("p#1"), project, Ok(json!({ "status": 404 })));
        release.send(()).unwrap();
        let kept = || taskproxy::shell_view::project_value(&app, ANSWERS_KEY).map(|(_, v)| v).unwrap_or_default();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while kept()["p#0"]["status"] != 200 || kept()["p#1"]["status"] != 404 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("both kept: {}", kept()));
    }

    #[test]
    fn a_status_says_its_name() {
        assert_eq!(status_text(201), "201 Created");
        assert_eq!(status_text(404), "404 Not Found");
        assert_eq!(status_text(299), "299");
        assert_eq!(size(2048), "2.0 KB");
    }
}
