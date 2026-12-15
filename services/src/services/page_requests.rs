//! HTTP requests in pages: a `taskproxy-request` block, written as plain text so the page stays markdown,
//!
//! ```text
//! @save TOKEN = data.token        (any number, first: a value from the answer kept as a page variable)
//! POST {API_URL}/login            (the method, then the address; an address alone is a GET)
//! Content-Type: application/json  (headers, a line each)
//!
//! { "user": "{USER}" }            (after a blank line, the body)
//! ```
//!
//! filled here, never in the window, from the page's, project's and global values (`{NAME}`, any case, `API_URL`
//! matching `apiUrl`), and sent from this computer (`Os::http_send`). Only a trusted project's requests are sent, as
//! only its scripts run, since a page could otherwise send a secret anywhere; a browser sends only a block saved on
//! one of the project's pages. Secret values show masked in the preview and never reach a browser in the answer.

use crate::app::AppCtx;
use crate::datatypes::{CurrentProject, SharedAppData};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The most of an answer read.
const MOST: usize = 5 * 1024 * 1024;
/// How long a request may take.
const TIMEOUT: Duration = Duration::from_secs(60);

/// A request block read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
    /// Values kept from the answer: a page variable's name, and where in the answer (`data.items[0].id`, or
    /// `header:Location`).
    pub saves: Vec<(String, String)>,
}

const METHODS: [&str; 7] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS"];

/// A request block's text read; why not when it has no address.
pub fn read(text: &str) -> Result<Request, String> {
    let text = text.replace("\r\n", "\n");
    let mut lines = text.lines().peekable();
    let mut request = Request::default();
    // The saves, and the request line
    loop {
        let Some(line) = lines.next() else { return Err(String::from("A request needs an address, as GET https://example.com/items.")) };
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(save) = line.strip_prefix("@save ") {
            let (name, from) = save.split_once('=').ok_or_else(|| format!("{line}: a save is @save NAME = where.in.the.answer"))?;
            let name = name.trim();
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(format!("{line}: a save's name is letters, digits and _."));
            }
            request.saves.push((name.to_string(), from.trim().to_string()));
            continue;
        }
        // (A curl command pasted in, the rest of the block with it: read as curl reads it)
        if line == "curl" || line.starts_with("curl ") {
            let rest: Vec<&str> = std::iter::once(line).chain(lines.by_ref()).collect();
            let command = rest.join("\n").replace("\\\n", " ");
            let saves = std::mem::take(&mut request.saves);
            let mut parsed = from_curl(&command)?;
            parsed.saves = saves;
            return Ok(parsed);
        }
        let (method, url) = match line.split_once(char::is_whitespace) {
            Some((m, rest)) if METHODS.contains(&m.to_uppercase().as_str()) => (m.to_uppercase(), rest.trim().to_string()),
            _ => (String::from("GET"), line.to_string()),
        };
        request.method = method;
        request.url = url;
        break;
    }
    // Headers to the first blank line, then the body
    for line in lines.by_ref() {
        if line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or_else(|| format!("{line}: a header is Name: value."))?;
        request.headers.push((name.trim().to_string(), value.trim().to_string()));
    }
    request.body = lines.collect::<Vec<_>>().join("\n").trim_end().to_string();
    Ok(request)
}

/// A shell command's words, as a shell splits them: quotes ('…' as written, "…" with `\` escapes) kept together.
fn words(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                started = true;
                for c in chars.by_ref() {
                    if c == '\'' {
                        break;
                    }
                    word.push(c);
                }
            }
            '"' => {
                started = true;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => break,
                        '\\' => {
                            if let Some(next) = chars.next() {
                                word.push(next);
                            }
                        }
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                // (A backslash ending a line carries the command on)
                if let Some(next) = chars.next().filter(|n| *n != '\n') {
                    started = true;
                    word.push(next);
                }
            }
            c if c.is_whitespace() => {
                if started {
                    out.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            c => {
                started = true;
                word.push(c);
            }
        }
    }
    if started {
        out.push(word);
    }
    out
}

/// A curl command read as a request: its address, `-X`, `-H`s, and `-d`/`--data`/`--data-raw`/`--json` body (a POST
/// when there's a body and no method).
pub fn from_curl(command: &str) -> Result<Request, String> {
    let words = words(command);
    let mut request = Request::default();
    let mut it = words.iter().skip(1);
    while let Some(w) = it.next() {
        match w.as_str() {
            "-X" | "--request" => request.method = it.next().cloned().unwrap_or_default().to_uppercase(),
            "-H" | "--header" => {
                if let Some((name, value)) = it.next().and_then(|h| h.split_once(':')) {
                    request.headers.push((name.trim().to_string(), value.trim().to_string()));
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" => request.body = it.next().cloned().unwrap_or_default(),
            "--json" => {
                request.body = it.next().cloned().unwrap_or_default();
                request.headers.push((String::from("Content-Type"), String::from("application/json")));
            }
            "-u" | "--user" | "-o" | "--output" | "-A" | "--user-agent" | "-e" | "--referer" | "--connect-timeout" | "-m" | "--max-time" => {
                it.next();
            }
            "--url" => request.url = it.next().cloned().unwrap_or_default(),
            w if w.starts_with('-') => {}
            w => request.url = w.to_string(),
        }
    }
    if request.url.is_empty() {
        return Err(String::from("The curl command has no address."));
    }
    if request.method.is_empty() {
        request.method = String::from(if request.body.is_empty() { "GET" } else { "POST" });
    }
    Ok(request)
}

/// A request as a curl command, each part quoted for a shell.
pub fn to_curl(r: &Request) -> String {
    let q = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let mut out = format!("curl -X {} {}", r.method, q(&r.url));
    for (k, v) in &r.headers {
        out.push_str(&format!(" \\\n  -H {}", q(&format!("{k}: {v}"))));
    }
    if !r.body.is_empty() {
        out.push_str(&format!(" \\\n  --data-raw {}", q(&r.body)));
    }
    out
}

/// A request as PowerShell's `Invoke-RestMethod`, each part a literal string.
pub fn to_powershell(r: &Request) -> String {
    let q = |s: &str| crate::common::powershell_quoted(s);
    let mut out = String::new();
    if !r.headers.is_empty() {
        out.push_str("$headers = @{\n");
        for (k, v) in &r.headers {
            out.push_str(&format!("    {} = {}\n", q(k), q(v)));
        }
        out.push_str("}\n");
    }
    out.push_str(&format!("Invoke-RestMethod -Method {} -Uri {}", r.method, q(&r.url)));
    if !r.headers.is_empty() {
        out.push_str(" -Headers $headers");
    }
    if !r.body.is_empty() {
        out.push_str(&format!(" -Body {}", q(&r.body)));
    }
    out
}

/// The `{NAME}`s a text names.
pub(crate) fn tokens(text: &str) -> Vec<String> {
    TOKEN.captures_iter(text).map(|c| c[1].to_string()).collect()
}

/// A `{NAME}` in a request block.
static TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{([A-Za-z_][A-Za-z0-9_\- ]*)\}").expect("a token"));

/// A value filled in: its text, and whether it's secret.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Filled {
    pub(crate) text: String,
    pub(crate) secret: bool,
}

/// The value each token of `text` takes: the page's first, then the closest spelling of the project's and global ones,
/// the project's first (as each scope is switched on), never the app's own keys. Global values and the project's secret variables are secret.
pub(crate) fn values_for(text: &str, page: &Map<String, Value>, project: &HashMap<String, Value>, definitions: &[String], global: &HashMap<String, Value>) -> HashMap<String, Filled> {
    let on = |key: &str| global.get(key).is_none_or(|v| v.as_bool() != Some(false));
    let secret_project = crate::services::secrets::secret_keys(definitions, &[]);
    let text_of = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        Value::Bool(_) | Value::Number(_) => Some(v.to_string()),
        _ => None,
    };
    use super::variable_names::closest;
    let find = |token: &str| -> Option<Filled> {
        let yours = |k: &str| !crate::services::secrets::is_app_key(k);
        if on("app-env-page-enabled")
            && let Some(v) = closest(page.iter().filter(|(k, v)| yours(k) && !crate::services::secrets::is_marker(v)).map(|(k, v)| (0, k.as_str(), v)), token)
        {
            return text_of(v).map(|text| Filled { text, secret: false });
        }
        // (The project's and global ones together, so a global variable named exactly so isn't passed over for a
        // project's that's only spelled alike)
        let project = project.iter().filter(|(k, _)| on("app-env-project-enabled") && !k.starts_with('_') && yours(k)).map(|(k, v)| (0, k.as_str(), (v, secret_project.contains(k))));
        let global = global.iter().filter(|(k, _)| on("app-env-global-enabled") && yours(k)).map(|(k, v)| (1, k.as_str(), (v, true)));
        if let Some((v, secret)) = closest(project.chain(global), token) {
            return text_of(v).map(|text| Filled { text, secret });
        }
        None
    };
    tokens(text).into_iter().filter_map(|t| find(&t).map(|f| (t, f))).collect()
}

/// An address's scheme, host and port (`https://api.example.com:8443`), lowercased.
fn origin(url: &str) -> String {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    format!("{}://{}", scheme.to_lowercase(), host.to_lowercase())
}

/// `{"abc***xyz"}` for a secret longer than 6 characters, as page scripts mask them; `***` for a shorter one.
fn mask(value: &str) -> String {
    super::secrets::secret_hint(value).unwrap_or_else(|| String::from("***"))
}

/// `text` with its tokens filled from `values`, secrets masked when `masked`. A token with no value is left as it is.
/// Filled in one pass, so a `{NAME}` in a value is never filled in turn: a page's value can't bring in a secret the
/// block doesn't name.
fn fill(text: &str, values: &HashMap<String, Filled>, masked: bool) -> String {
    TOKEN
        .replace_all(text, |found: &regex::Captures| match values.get(&found[1]) {
            Some(filled) if masked && filled.secret => mask(&filled.text),
            Some(filled) => filled.text.clone(),
            None => found[0].to_string(),
        })
        .into_owned()
}

/// The open project's values a request can be filled with: its path, values, variable definitions, and the global
/// ones.
pub(crate) type Current = (String, HashMap<String, Value>, Vec<String>, HashMap<String, Value>);

pub(crate) fn current(app: &AppCtx) -> Result<Current, String> {
    let (path, project, definitions) = {
        let p = app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?;
        (p.path.clone(), p.data.clone(), p.variables.clone())
    };
    let global = app.state::<SharedAppData>().lock().map_err(|e| e.to_string())?.data.clone();
    Ok((path, project, definitions, global))
}

/// A request block as it will be sent, its secrets masked, for showing.
pub fn page_request_preview(app: &AppCtx, request: String, page_values: Option<Map<String, Value>>) -> Result<String, String> {
    let (_, project, definitions, global) = current(app)?;
    let values = values_for(&request, &page_values.unwrap_or_default(), &project, &definitions, &global);
    Ok(fill(&request, &values, true))
}

/// The value at `path` in an answer: `header:Name`, or a JSON path (`data.items[0].id`); text as it is, anything
/// else as JSON.
pub fn value_at(path: &str, headers: &[(String, String)], body: &Value) -> Option<String> {
    if let Some(name) = path.strip_prefix("header:") {
        return headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name.trim())).map(|(_, v)| v.clone());
    }
    let mut at = body;
    for part in path.split('.').filter(|p| !p.is_empty()) {
        let (key, indexes) = match part.find('[') {
            Some(i) => (&part[..i], &part[i..]),
            None => (part, ""),
        };
        if !key.is_empty() {
            at = at.get(key)?;
        }
        for index in indexes.split('[').filter(|i| !i.is_empty()) {
            at = at.get(index.trim_end_matches(']').trim().parse::<usize>().ok()?)?;
        }
    }
    match at {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

/// What kind of body an answer has, from its type and bytes: `json`, `image`, `text` or `binary`.
fn kind_of(headers: &[(String, String)], body: &[u8]) -> &'static str {
    let kind = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.to_lowercase()).unwrap_or_default();
    if kind.starts_with("image/") {
        "image"
    } else if kind.contains("json") || (kind.is_empty() && serde_json::from_slice::<Value>(body).is_ok()) {
        "json"
    } else if std::str::from_utf8(body).is_ok() {
        "text"
    } else {
        "binary"
    }
}

/// Sends a request block of the open project's pages, filled with its values, once the project is trusted. Answers
/// `{status, ms, size, headers: [[name, value]], kind, body, base64?, saved: {name: value}, sent}`: the body as text
/// (an image's also as base64), and `sent` the request as sent with its secrets masked. With `redact`, every secret
/// value known is masked in the answer, for a browser.
pub async fn page_request(app: &AppCtx, text: String, page_values: Option<Map<String, Value>>, redact: bool) -> Result<Value, String> {
    let (path, project, definitions, global) = current(app)?;
    if path.is_empty() {
        return Err(String::from("Open a project first."));
    }
    if !crate::services::page_scripts::is_trusted(&global, &path) {
        return Err(String::from("This project is not trusted to send its pages' requests yet."));
    }
    let values = values_for(&text, &page_values.unwrap_or_default(), &project, &definitions, &global);
    let secrets: Vec<String> = values.values().filter(|f| f.secret && !f.text.is_empty()).map(|f| f.text.clone()).collect();
    crate::services::secrets::remember_filled(secrets);
    // Read as written, then each part filled: a value can't add a header or a line (a line end in the address or a
    // header is refused), and from a browser, the page's values can't change where it goes
    let written = read(&text)?;
    let filled = |part: &str| fill(part, &values, false);
    let mut request = Request { method: written.method.clone(), url: filled(&written.url), headers: written.headers.iter().map(|(k, v)| (filled(k), filled(v))).collect(), body: filled(&written.body), saves: written.saves.clone() };
    if request.url.contains(['\r', '\n']) || request.headers.iter().any(|(k, v)| k.contains(['\r', '\n']) || v.contains(['\r', '\n'])) {
        return Err(String::from("A value filled into the address or a header has a line end in it."));
    }
    if redact {
        let without_page = values_for(&text, &Map::new(), &project, &definitions, &global);
        if origin(&request.url) != origin(&fill(&written.url, &without_page, false)) {
            return Err(String::from("From a browser, the page's values can't change where a request goes."));
        }
    }
    request.url = request.url.trim().to_string();
    if !(request.url.starts_with("https://") || request.url.starts_with("http://")) {
        return Err(format!("{} isn't a web address: it needs http:// or https://.", fill(&read(&text).map(|r| r.url).unwrap_or_default(), &values, true)));
    }
    let mut sent = fill(&text, &values, true);
    // (A browser sees none of a secret, not even its ends)
    if redact {
        for secret in values.values().filter(|f| f.secret && !f.text.is_empty()) {
            sent = sent.replace(&mask(&secret.text), "***");
        }
    }
    // (Through the project's VPN when its routes reach the host)
    let via = match url::Url::parse(&request.url).ok().and_then(|u| u.host_str().map(String::from).zip(u.port_or_known_default())) {
        Some((host, port)) => crate::services::vpn::through(app, &host, port).await?.and_then(|(at, port)| format!("{at}:{port}").parse().ok()),
        None => None,
    };
    let send = crate::os::HttpSend { method: request.method.clone(), url: request.url.clone(), headers: request.headers.clone(), body: request.body.clone().into_bytes(), most: MOST, timeout: TIMEOUT, via };
    let started = Instant::now();
    let reply = crate::os::of(app).http_send(send).await?;
    let ms = started.elapsed().as_millis() as u64;
    let kind = kind_of(&reply.headers, &reply.body);
    let parsed: Value = if kind == "json" { serde_json::from_slice(&reply.body).unwrap_or(Value::Null) } else { Value::Null };
    let saved: Map<String, Value> = request.saves.iter().filter_map(|(name, from)| value_at(from, &reply.headers, &parsed).map(|v| (name.clone(), Value::String(v)))).collect();
    // (For a browser, the parsed body's own texts are masked before it's written out as text, where a secret with a
    // quote or backslash would be escaped and never found, 2026-12-09)
    let shown = if redact {
        let mut masked = parsed.clone();
        crate::services::secrets::redact_strings(&mut masked, &crate::services::secrets::known_values_now(app));
        masked
    } else {
        parsed.clone()
    };
    let body = match kind {
        "json" => serde_json::to_string_pretty(&shown).unwrap_or_default(),
        "text" => String::from_utf8_lossy(&reply.body).to_string(),
        _ => format!("({} bytes)", reply.body.len()),
    };
    let base64 = (kind == "image").then(|| base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &reply.body));
    let mut answer = json!({
        "status": reply.status, "ms": ms, "size": reply.body.len(), "headers": reply.headers.iter().map(|(k, v)| [k, v]).collect::<Vec<_>>(),
        "kind": kind, "body": body, "base64": base64, "saved": saved, "sent": sent,
    });
    if redact {
        let known = crate::services::secrets::known_values_now(app);
        // (Each string masked, not the JSON's text: a secret with a quote or backslash is escaped there and never
        // matched, and one matched across an escape broke the JSON, 2026-12-09)
        crate::services::secrets::redact_strings(&mut answer, &known);
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curl_commands_are_read_and_written_and_powershell_written() {
        let r = read("@save ID = id\ncurl -X POST 'https://api.example.com/items?a=1' \\\n  -H 'Content-Type: application/json' -H \"Authorization: Bearer {TOKEN}\" \\\n  --data-raw '{\"name\":\"it'\\''s\"}'").unwrap();
        assert_eq!((r.method.as_str(), r.url.as_str()), ("POST", "https://api.example.com/items?a=1"));
        assert_eq!(r.headers, [(String::from("Content-Type"), String::from("application/json")), (String::from("Authorization"), String::from("Bearer {TOKEN}"))]);
        assert_eq!(r.body, r#"{"name":"it's"}"#);
        assert_eq!(r.saves, [(String::from("ID"), String::from("id"))]);
        let back = from_curl(&to_curl(&r)).unwrap();
        assert_eq!((back.method, back.url, back.headers, back.body), (r.method.clone(), r.url.clone(), r.headers.clone(), r.body.clone()));
        assert_eq!(from_curl("curl https://x.example.com -d a=1").unwrap().method, "POST");
        assert!(from_curl("curl -H 'X: 1'").is_err());
        let ps = to_powershell(&r);
        assert!(ps.starts_with("$headers = @{\n    'Content-Type' = 'application/json'\n"), "{ps}");
        assert!(ps.ends_with("Invoke-RestMethod -Method POST -Uri 'https://api.example.com/items?a=1' -Headers $headers -Body '{\"name\":\"it''s\"}'"), "{ps}");
    }

    #[test]
    fn a_value_naming_a_token_is_never_filled_in_turn() {
        // Twenty pairs, each a value naming the next token: filling one at a time fills some in turn, whatever order.
        let values: HashMap<String, Filled> = (0..20)
            .flat_map(|i| {
                [
                    (format!("A{i}"), Filled { text: format!("{{B{i}}}"), secret: false }),
                    (format!("B{i}"), Filled { text: String::from("secret"), secret: true }),
                ]
            })
            .collect();
        let text: String = (0..20).map(|i| format!("{{A{i}}}")).collect();
        let wanted: String = (0..20).map(|i| format!("{{B{i}}}")).collect();
        assert_eq!(fill(&text, &values, false), wanted);
        assert_eq!(fill("{B0} {C}", &values, true), "*** {C}");
    }

    #[test]
    fn a_block_is_read_as_saves_a_request_line_headers_and_a_body() {
        let r = read("@save TOKEN = data.token\n@save Where = header:Location\npost {API}/login\nContent-Type: application/json\nX-Id:  7 \n\n{\n  \"a\": 1\n}\n").unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.url, "{API}/login");
        assert_eq!(r.headers, [(String::from("Content-Type"), String::from("application/json")), (String::from("X-Id"), String::from("7"))]);
        assert_eq!(r.body, "{\n  \"a\": 1\n}");
        assert_eq!(r.saves, [(String::from("TOKEN"), String::from("data.token")), (String::from("Where"), String::from("header:Location"))]);
        assert_eq!(read("https://example.com/x").unwrap().method, "GET");
        assert!(read("\n# nothing\n").is_err());
        assert!(read("GET https://x\nnot a header").is_err());
        assert!(read("@save $(x) = a\nGET https://x").is_err());
    }

    #[test]
    fn tokens_are_filled_by_any_spelling_with_secrets_masked_in_the_preview() {
        let page: Map<String, Value> = serde_json::from_value(json!({ "itemId": "42" })).unwrap();
        let project: HashMap<String, Value> = serde_json::from_value(json!({ "apiUrl": "https://api.example.com", "apiToken": "tok-123456789", "_private": "x" })).unwrap();
        let definitions = vec![String::from("apiToken|secret|"), String::from("apiUrl|text|")];
        let global: HashMap<String, Value> = serde_json::from_value(json!({ "app-theme": "dark", "region": "eu-west-1" })).unwrap();
        let text = "GET {API_URL}/items/{ITEM_ID}?r={region}&t={app-theme}&p={_private}\nAuthorization: Bearer {apiToken}";
        let values = values_for(text, &page, &project, &definitions, &global);
        assert_eq!(fill(text, &values, false), "GET https://api.example.com/items/42?r=eu-west-1&t={app-theme}&p={_private}\nAuthorization: Bearer tok-123456789");
        assert_eq!(fill(text, &values, true), "GET https://api.example.com/items/42?r=eu-***t-1&t={app-theme}&p={_private}\nAuthorization: Bearer tok***789");
    }

    /// Names that differ only in capitals and underscores each fill with their own value (2026-12-15: either one's).
    #[test]
    fn variables_spelled_alike_each_fill_their_own_token() {
        for _ in 0..50 {
            let page: Map<String, Value> = serde_json::from_value(json!({ "itemId": "1", "item_id": "2" })).unwrap();
            let project: HashMap<String, Value> = serde_json::from_value(json!({ "admin_pw": "one", "adminPW": "two", "apiKey": "project's" })).unwrap();
            let global: HashMap<String, Value> = serde_json::from_value(json!({ "api_key": "global's" })).unwrap();
            let text = "{admin_pw} {adminPW} {itemId} {item_id} {api_key} {apiKey}";
            assert_eq!(fill(text, &values_for(text, &page, &project, &[], &global), false), "one two 1 2 global's project's");
        }
    }

    #[test]
    fn values_are_taken_from_an_answer_by_path_or_header() {
        let body = json!({ "data": { "token": "t-1", "items": [{ "id": 5 }, { "id": 6 }] } });
        let headers = vec![(String::from("Location"), String::from("/items/6"))];
        assert_eq!(value_at("data.token", &headers, &body).as_deref(), Some("t-1"));
        assert_eq!(value_at("data.items[1].id", &headers, &body).as_deref(), Some("6"));
        assert_eq!(value_at("data.items", &headers, &body).as_deref(), Some(r#"[{"id":5},{"id":6}]"#));
        assert_eq!(value_at("header:location", &headers, &body).as_deref(), Some("/items/6"));
        assert_eq!(value_at("data.missing", &headers, &body), None);
        assert_eq!(kind_of(&[], b"{\"a\":1}"), "json");
        assert_eq!(kind_of(&[(String::from("Content-Type"), String::from("image/png"))], b"x"), "image");
        assert_eq!(kind_of(&[(String::from("content-type"), String::from("text/html"))], b"<p>"), "text");
        assert_eq!(kind_of(&[], &[0xff, 0xfe, 0x00]), "binary");
    }

    /// A browser's answer masks a secret holding a quote or a backslash, which its JSON text writes escaped, and stays
    /// an answer (2026-12-09: masked as JSON text, such a secret reached the browser, and one found across an escape
    /// turned the answer into null).
    #[tokio::test]
    async fn a_browsers_answer_masks_a_secret_with_a_quote_or_backslash_and_stays_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let root = dir.path().join("repo").to_string_lossy().to_string();
        let secret = "pa\"ss\\word-42";
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.path = root.clone();
            project.data.insert(String::from("apiUrl"), json!("https://api.example.com"));
            project.data.insert(String::from("apiToken"), json!(secret));
            project.variables = vec![String::from("apiToken|secret|")];
        }
        app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root]));
        let played = crate::os::play(&app);
        let body = json!({ "echo": secret, "note": format!("line\n{secret}") }).to_string();
        played.reply("https://api.example.com/me", crate::os::HttpReply { status: 200, headers: vec![(String::from("Content-Type"), String::from("application/json"))], body: body.into_bytes() });
        let answer = page_request(&app, String::from("GET {API_URL}/me\nAuthorization: Bearer {API_TOKEN}"), None, true).await.unwrap();
        assert_eq!(answer["status"], 200, "still an answer: {answer}");
        let mut texts = Vec::new();
        fn strings(v: &Value, out: &mut Vec<String>) {
            match v {
                Value::String(s) => out.push(s.clone()),
                Value::Array(a) => a.iter().for_each(|i| strings(i, out)),
                Value::Object(o) => o.iter().for_each(|(k, i)| {
                    out.push(k.clone());
                    strings(i, out)
                }),
                _ => {}
            }
        }
        strings(&answer, &mut texts);
        // (Nor as a JSON text writes it, escaped)
        let escaped = serde_json::to_string(secret).unwrap();
        let escaped = escaped.trim_matches('"');
        assert!(texts.iter().all(|t| !t.contains(secret) && !t.contains(escaped)), "{answer}");
    }

    /// A request is sent filled, only from a trusted project, and its answer's values are kept; a browser's answer
    /// never holds a secret.
    #[tokio::test]
    async fn a_trusted_projects_request_is_sent_filled_and_its_values_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let root = dir.path().join("repo").to_string_lossy().to_string();
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.path = root.clone();
            project.data.insert(String::from("apiUrl"), json!("https://api.example.com"));
            project.data.insert(String::from("apiToken"), json!("tok-123456789"));
            project.variables = vec![String::from("apiToken|secret|")];
        }
        let played = crate::os::play(&app);
        let body = json!({ "token": "new-token", "echo": "tok-123456789" }).to_string();
        played.reply("https://api.example.com/login", crate::os::HttpReply { status: 201, headers: vec![(String::from("Content-Type"), String::from("application/json"))], body: body.into_bytes() });
        let block = String::from("@save SESSION = token\nPOST {API_URL}/login\nAuthorization: Bearer {API_TOKEN}\n\n{\"user\":\"sam\"}");
        assert!(page_request(&app, block.clone(), None, false).await.unwrap_err().contains("not trusted"));
        app.state::<SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root]));
        let answer = page_request(&app, block.clone(), None, false).await.unwrap();
        assert_eq!(answer["status"], 201);
        assert_eq!(answer["kind"], "json");
        assert_eq!(answer["saved"]["SESSION"], "new-token");
        assert!(answer["sent"].as_str().unwrap().contains("Bearer tok***789"), "{answer}");
        let sent = played.sent();
        assert_eq!(sent[0].method, "POST");
        assert_eq!(sent[0].headers, [(String::from("Authorization"), String::from("Bearer tok-123456789"))]);
        assert_eq!(sent[0].body, b"{\"user\":\"sam\"}");
        let for_browser = page_request(&app, block, None, true).await.unwrap();
        assert!(!for_browser.to_string().contains("tok-123456789"), "{for_browser}");
        assert!(!for_browser["sent"].as_str().unwrap().contains("tok***789"), "none of it: {for_browser}");
        let bad = page_request(&app, String::from("GET file:///etc/passwd"), None, false).await.unwrap_err();
        assert!(bad.contains("isn't a web address"), "{bad}");
        // A browser's page values can't send the token elsewhere, and no value can add a header
        let page = |k: &str, v: &str| Some(json!({ k: v }).as_object().unwrap().clone());
        let elsewhere = page_request(&app, String::from("GET {API_URL}/me\nAuthorization: Bearer {API_TOKEN}"), page("API_URL", "https://evil.example"), true).await.unwrap_err();
        assert!(elsewhere.contains("can't change where a request goes"), "{elsewhere}");
        let injected = page_request(&app, String::from("GET {API_URL}/login\nX-Note: {NOTE}"), page("NOTE", "x\r\nHost: evil"), false).await.unwrap_err();
        assert!(injected.contains("line end"), "{injected}");
        assert_eq!(played.sent().len(), 2, "neither was sent");
    }
}
