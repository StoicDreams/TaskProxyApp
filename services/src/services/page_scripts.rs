//! Filling a page's script block with variable values, and running it: a PowerShell block (` ```pwsh `), or a
//! Proxy Terminal block (` ```proxsh `), which always runs with Proxy Terminal.
//!
//! A page's script is filled with the values of its variables: `$name = 'default'` becomes `$name = 'value'` (in a
//! Proxy Terminal block, `let name = 'default'` becomes `let name = 'value'`). The
//! values come from the page (values typed or set on it, which the window sends), then the open project, then the
//! global variables, as each scope is switched on. Rust does the filling, so the window, and later a phone, only
//! ever sees the masked copy, with values longer than 6 characters shown as `abc***xyz`. Tokens are never filled in,
//! and neither are names that are app state rather than variables.

use crate::prelude::*;
use crate::services::runs::{self, RunInfo, RunRequest};
use crate::services::secrets;
use regex::Regex;
use serde_json::Map;

/// `$null`, `$true`, `$false` and `$_` are PowerShell's own.
const POWERSHELL_VARIABLES: [&str; 4] = ["null", "true", "false", "_"];
/// The variables Proxy Terminal gives every script itself.
const PROXY_VARIABLES: [&str; 8] = ["env", "os", "pid", "arch", "scriptpath", "scriptdir", "args", "it"];

/// The languages of a page's blocks that run, as a regex's alternatives.
pub(crate) const SCRIPT_BLOCKS: &str = "powershell|pwsh|ps1|ps|proxsh";

/// The language a page's script block is written in, which says how it's filled and what runs it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptLanguage {
    /// ` ```pwsh `, ` ```powershell `, ` ```ps1 ` or ` ```ps `: run by PowerShell, or Proxy Terminal's translation.
    #[default]
    #[serde(rename = "pwsh")]
    PowerShell,
    /// ` ```proxsh `: Proxy Terminal's own language, run by Proxy Terminal from a `.proxsh` file.
    #[serde(rename = "proxsh")]
    Proxy,
}

impl ScriptLanguage {
    /// The language of a code block that runs, or None for one that doesn't.
    pub fn of_block(language: &str) -> Option<ScriptLanguage> {
        let language = language.trim().to_ascii_lowercase();
        match language.as_str() {
            "pwsh" | "powershell" | "ps1" | "ps" => Some(ScriptLanguage::PowerShell),
            "proxsh" => Some(ScriptLanguage::Proxy),
            _ => None,
        }
    }

    /// The language as a command's `language` argument names it.
    pub fn arg(self) -> &'static str {
        match self {
            ScriptLanguage::PowerShell => "pwsh",
            ScriptLanguage::Proxy => "proxsh",
        }
    }

    /// A command's `language` argument: `proxsh`, else PowerShell (as every page script was before there were two).
    pub fn from_arg(arg: Option<&str>) -> ScriptLanguage {
        match arg {
            Some(arg) if arg.eq_ignore_ascii_case("proxsh") => ScriptLanguage::Proxy,
            _ => ScriptLanguage::PowerShell,
        }
    }

    /// The extension of the file a script in this language runs from.
    pub(crate) fn extension(self) -> &'static str {
        match self {
            ScriptLanguage::PowerShell => "ps1",
            ScriptLanguage::Proxy => "proxsh",
        }
    }

    /// A line writing `message` to the terminal, run before a script to say what started it.
    pub(crate) fn say(self, message: &str) -> String {
        match self {
            ScriptLanguage::PowerShell => format!("Write-Host {}\n", crate::common::powershell_quoted(message)),
            ScriptLanguage::Proxy => format!("echo {}\n", proxy_quoted(message, true)),
        }
    }
}

/// `text` as Proxy Terminal reads it literally: in single quotes (which take no escapes) when `single` is wanted and
/// it holds no `'`, else in double quotes with `\`, `"` and `$` escaped.
pub(crate) fn proxy_quoted(text: &str, single: bool) -> String {
    if single && !text.contains('\'') {
        return format!("'{text}'");
    }
    let mut out = String::from("\"");
    for c in text.chars() {
        if matches!(c, '\\' | '"' | '$') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}
pub(crate) const TRUSTED_PROJECTS: &str = "app-trusted-projects";
const PAGE_ENABLED: &str = "app-env-page-enabled";
const PROJECT_ENABLED: &str = "app-env-project-enabled";
const GLOBAL_ENABLED: &str = "app-env-global-enabled";

/// Web UI's `toSnake`: each capital becomes `sep` and its lower case letter, then runs of `-`, `_` and spaces
/// become one `sep`, so `appName` is `app-name` and `AppName` is `-app-name`.
pub(crate) fn to_snake(text: &str, sep: &str) -> String {
    let mut spaced = String::new();
    for c in text.trim().chars() {
        if c.is_ascii_uppercase() {
            spaced.push_str(sep);
            spaced.push(c.to_ascii_lowercase());
        } else {
            spaced.push(c);
        }
    }
    let mut out = String::new();
    let mut in_run = false;
    for c in spaced.chars() {
        if c == '-' || c == '_' || c == ' ' {
            if !in_run {
                out.push_str(sep);
            }
            in_run = true;
        } else {
            out.push(c);
            in_run = false;
        }
    }
    out
}

/// Names a script cannot be given a value for: app state such as `app-name`. The Git PAT is filled like any other
/// secret, since only a trusted project's scripts run.
fn never_filled(name: &str) -> bool {
    let snake = to_snake(name, "-");
    ["app-", "session-", "page-"]
        .iter()
        .any(|prefix| snake.starts_with(prefix))
}

/// The variables a script uses, in the order they first appear: PowerShell's `$name`, or in Proxy Terminal's
/// language `$name` and the names `let name =` (or `global name =`) sets.
pub fn script_variables(script: &str, language: ScriptLanguage) -> Vec<String> {
    static VARIABLE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static PROXY_VARIABLE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let pattern = match language {
        ScriptLanguage::PowerShell => VARIABLE.get_or_init(|| Regex::new(r"\$([a-zA-Z_][a-zA-Z0-9_]*)").unwrap()),
        ScriptLanguage::Proxy => PROXY_VARIABLE
            .get_or_init(|| Regex::new(r"\$([a-zA-Z_][a-zA-Z0-9_]*)|\b(?:let|global)\s+([a-zA-Z_][a-zA-Z0-9_]*)").unwrap()),
    };
    let mut names: Vec<String> = Vec::new();
    for found in pattern.captures_iter(script) {
        let Some(name) = found.get(1).or_else(|| found.get(2)).map(|m| m.as_str()) else { continue };
        let own = match language {
            ScriptLanguage::PowerShell => POWERSHELL_VARIABLES.contains(&name.to_lowercase().as_str()),
            ScriptLanguage::Proxy => PROXY_VARIABLES.contains(&name),
        };
        if own {
            continue;
        }
        if !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// A number written as JavaScript's `Number` reads it, formatted as JavaScript writes it, or None when it is not a
/// finite number, as `'5'`, `' 5 '`, `'1.50'` and `'0x10'` are, and `'abc'` and `'Infinity'` are not.
fn js_number(text: &str) -> Option<String> {
    static DECIMAL: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let decimal = DECIMAL.get_or_init(|| {
        Regex::new(r"^[+-]?(?:\d+\.?\d*(?:[eE][+-]?\d+)?|\.\d+(?:[eE][+-]?\d+)?)$").unwrap()
    });
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    let radix = [("0x", 16), ("0o", 8), ("0b", 2)]
        .into_iter()
        .find(|(prefix, _)| lower.starts_with(prefix));
    let number = if let Some((prefix, radix)) = radix {
        let digits = &lower[prefix.len()..];
        if digits.is_empty() {
            return None;
        }
        u128::from_str_radix(digits, radix).ok()? as f64
    } else if decimal.is_match(text) {
        text.parse::<f64>().ok()?
    } else {
        return None;
    };
    if !number.is_finite() {
        return None;
    }
    Some(js_format(number))
}

/// How JavaScript writes a number: whole numbers without a decimal point.
fn js_format(number: f64) -> String {
    if number == 0.0 {
        String::from("0")
    } else if number.fract() == 0.0 && number.abs() < 1e21 {
        format!("{:.0}", number)
    } else {
        format!("{}", number)
    }
}

/// A value as JavaScript's `String` writes it, or None for one that is never filled in: missing, null, empty, or
/// an object or list.
pub(crate) fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => Some(match (number.as_i64(), number.as_u64(), number.as_f64()) {
            (Some(whole), _, _) => whole.to_string(),
            (_, Some(whole), _) => whole.to_string(),
            (_, _, Some(real)) => js_format(real),
            _ => number.to_string(),
        }),
        _ => None,
    }
}

/// Whether a scope is switched on. One never set is on, as the app sets each when it starts.
fn scope_enabled(app: &HashMap<String, Value>, key: &str) -> bool {
    match app.get(key) {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Number(number)) => number.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::Null) => false,
        Some(_) => true,
    }
}

/// Where a script's values come from.
pub(crate) struct Values<'a> {
    /// Values set for this run alone, such as a favorite script's fixed parameters, which come before every scope.
    pub overrides: Option<&'a Map<String, Value>>,
    /// Values typed or set on the page, as the window has them.
    pub page: &'a Map<String, Value>,
    pub project: &'a HashMap<String, Value>,
    /// The global variables and app state.
    pub global: &'a HashMap<String, Value>,
}

/// Where a value was found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Scope {
    Override,
    Page,
    Project,
    Global,
}

impl Values<'_> {
    /// A variable's value, from the first scope that has it: the page, then the project, then global, as each is
    /// switched on. A scope that has it, even as empty, hides the scopes after it.
    pub(crate) fn lookup(&self, name: &str) -> Option<&Value> {
        self.lookup_scope(name).map(|(value, _)| value)
    }

    /// A variable's value, as `lookup` finds it, with the scope it came from.
    pub(crate) fn lookup_scope(&self, name: &str) -> Option<(&Value, Scope)> {
        if never_filled(name) {
            return None;
        }
        if let Some(value) = self.overrides.and_then(|overrides| any_case(overrides.get(name), overrides, name)) {
            return Some((value, Scope::Override));
        }
        // A page value that is a secret's marker stands for the project or global value it was copied from.
        if scope_enabled(self.global, PAGE_ENABLED)
            && let Some(value) = any_case(self.page.get(name), self.page, name)
                .filter(|value| !secrets::is_marker(value))
        {
            return Some((value, Scope::Page));
        }
        if scope_enabled(self.global, PROJECT_ENABLED)
            && let Some(value) = any_case(self.project.get(name), self.project, name)
        {
            return Some((value, Scope::Project));
        }
        if scope_enabled(self.global, GLOBAL_ENABLED) {
            return any_case(self.global.get(name), self.global, name).map(|value| (value, Scope::Global));
        }
        None
    }
}

/// A variable's value in a scope (`all`): by its name as written (`exact`), else by any spelling of it, since a
/// variable's name ignores case, as PowerShell's do (a block converted to Proxy Terminal has its names in lower case,
/// and still binds the page's `ProjectName`).
fn any_case<'a>(exact: Option<&'a Value>, all: impl IntoIterator<Item = (&'a String, &'a Value)>, name: &str) -> Option<&'a Value> {
    exact.or_else(|| super::variable_names::closest_in_case(all.into_iter().map(|(key, value)| (0, key.as_str(), value)), name))
}

/// `abc***xyz` for a value longer than 6 characters, so the masked copy hints at it without showing it.
fn mask(value: &str) -> String {
    super::secrets::secret_hint(value).unwrap_or_else(|| value.to_string())
}

/// Fills `$name = ...` assignments in a script with the value of `name` (`let name = ...` and `global name = ...` in
/// Proxy Terminal's language). With `masked`, values longer than 6 characters are masked, and a value that cannot
/// replace an unquoted one shows as `[INVALID TYPE]`.
///
/// A quoted default is replaced whole, escaped so the value stays literal. In PowerShell, `'` and typographic single
/// quotes are doubled inside single quotes, and `` ` ``, `$`, `"` and typographic double quotes get a backtick inside
/// double quotes. In Proxy Terminal, whose single quotes take no escapes, a value with a `'` is written in double
/// quotes instead, where `\`, `"` and `$` get a backslash. An unquoted default is replaced only by a number or true or
/// false (`$true`/`$false` in PowerShell).
pub(crate) fn fill_script(script: &str, values: &Values, masked: bool, language: ScriptLanguage) -> String {
    // Each variable's value, by its name (in lower case in PowerShell, whose names ignore case), the first spelling
    // found.
    let key = |name: &str| match language {
        ScriptLanguage::PowerShell => name.to_lowercase(),
        ScriptLanguage::Proxy => name.to_string(),
    };
    let mut filled_by: HashMap<String, String> = HashMap::new();
    for name in script_variables(script, language) {
        if let Some(value) = values.lookup(&name).and_then(value_text) {
            filled_by.entry(key(&name)).or_insert(value);
        }
    }
    if filled_by.is_empty() {
        return script.to_string();
    }
    fill_assignments(script, &filled_by, masked, language)
}

/// The parts of `script` that aren't its code, where an assignment is only text: its comments and its strings, each
/// from where it starts to where it ends (bytes), in order. One never ended runs to the script's end.
///
/// PowerShell: `#` to the line's end (where a word could start), `<# #>`, single quotes (a doubled one inside),
/// double quotes (a backtick's next character and a doubled one inside), and here-strings (`@'` to a line starting
/// `'@`), with the typographic quotes PowerShell reads as these. Proxy Terminal: `#` to the line's end where a word
/// starts, single quotes to the next one, and double quotes with backslash escapes.
fn not_code(script: &str, language: ScriptLanguage) -> Vec<(usize, usize)> {
    let powershell = language == ScriptLanguage::PowerShell;
    let single = |c: char| c == '\'' || (powershell && matches!(c, '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}'));
    let double = |c: char| c == '"' || (powershell && matches!(c, '\u{201C}' | '\u{201D}' | '\u{201E}'));
    let escape = if powershell { '`' } else { '\\' };
    let line_end = |from: usize| script[from..].find('\n').map_or(script.len(), |end| from + end);
    let mut spans = Vec::new();
    let mut before: Option<char> = None;
    let mut chars = script.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let next = chars.peek().map(|(_, c)| *c);
        // Where this part that isn't code ends, when one starts here
        // (Proxy Terminal's `\` escapes only inside double quotes: outside them it's itself, as in `C:\`, so a quote
        // after it starts a string)
        let end = if c == escape && powershell {
            // (The character after it is itself, whatever it is)
            chars.next();
            None
        } else if powershell && c == '<' && next == Some('#') {
            Some(script[at + 2..].find("#>").map_or(script.len(), |end| at + 2 + end + 2))
        } else if c == '#' {
            let starts_word = if powershell { !before.is_some_and(|b| b.is_alphanumeric() || b == '_' || b == '$') } else { before.is_none_or(|b| b.is_whitespace() || ";({|&".contains(b)) };
            starts_word.then(|| line_end(at))
        } else if powershell && c == '@' && next.is_some_and(|n| single(n) || double(n)) && script[at + 1 + next.map_or(0, char::len_utf8)..].trim_start_matches([' ', '\t', '\r']).starts_with('\n') {
            // (A here-string: to the line that starts with its quote and `@`)
            let quote_is_single = next.is_some_and(single);
            let mut from = line_end(at);
            let mut found = script.len();
            while from < script.len() {
                let line = &script[from + 1..];
                let mut start = line.chars();
                if start.next().is_some_and(|q| if quote_is_single { single(q) } else { double(q) }) && start.next() == Some('@') {
                    found = script.len() - start.as_str().len();
                    break;
                }
                from = line_end(from + 1);
            }
            Some(found)
        } else if single(c) || double(c) {
            let closes = |q: char| if single(c) { single(q) } else { double(q) };
            let mut inside = script[at + c.len_utf8()..].char_indices().peekable();
            let mut found = script.len();
            while let Some((offset, q)) = inside.next() {
                if q == escape && double(c) {
                    inside.next();
                } else if closes(q) {
                    // (A doubled quote is one inside the string, in PowerShell)
                    if powershell && inside.peek().is_some_and(|(_, n)| closes(*n)) {
                        inside.next();
                    } else {
                        found = at + c.len_utf8() + offset + q.len_utf8();
                        break;
                    }
                }
            }
            Some(found)
        } else {
            None
        };
        before = Some(c);
        if let Some(end) = end {
            spans.push((at, end));
            while chars.peek().is_some_and(|(next, _)| *next < end) {
                before = chars.next().map(|(_, c)| c);
            }
        }
    }
    spans
}

/// `$name = ...` assignments in `script` filled from `filled_by`, in one pass over the script as written, so text
/// filled in is never read again as an assignment: a value holding `'; $other = '` can't end its quotes and have
/// another value filled in after them. Only assignments in the script's code are filled: one written in a comment or
/// inside a string is text there, where a value's quoting means something else (a value with a line end, filled into
/// a comment, ended the comment and ran as code).
fn fill_assignments(script: &str, filled_by: &HashMap<String, String>, masked: bool, language: ScriptLanguage) -> String {
    static ASSIGNMENT: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r#"(\$([a-zA-Z_][a-zA-Z0-9_]*)\s*=\s*)(?:('(?:[^']|'')*'|"(?:[^"`]|`[\s\S]|"")*")|([^'"\s]))"#)
            .expect("an assignment")
    });
    // (Proxy Terminal's: single quotes end at the next `'`, and double quotes take backslash escapes)
    static PROXY_ASSIGNMENT: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r#"(\b(?:let|global)\s+([a-zA-Z_][a-zA-Z0-9_]*)\s*=\s*)(?:('[^']*'|"(?:[^"\\]|\\[\s\S])*")|([^'"\s]))"#)
            .expect("an assignment")
    });
    let (pattern, key): (&Regex, fn(&str) -> String) = match language {
        ScriptLanguage::PowerShell => (&ASSIGNMENT, str::to_lowercase),
        ScriptLanguage::Proxy => (&PROXY_ASSIGNMENT, str::to_string),
    };
    // (Read on from each place, never filling what was filled in, and never calling itself: a line of thousands of
    // assignments, which a browser's preview can send, would otherwise run out of stack)
    let mut out = String::with_capacity(script.len());
    let mut at = 0;
    let text_only = not_code(script, language);
    let mut span = 0;
    while let Some(found) = pattern.captures_at(script, at) {
        let (Some(whole), Some(prefix)) = (found.get(0), found.get(1)) else { break };
        // (In a comment or a string: left as written, and read on from its end)
        while text_only.get(span).is_some_and(|(_, end)| *end <= whole.start()) {
            span += 1;
        }
        if let Some((_, end)) = text_only.get(span).filter(|(start, _)| *start <= whole.start()) {
            out.push_str(&script[at..*end]);
            at = *end;
            continue;
        }
        out.push_str(&script[at..whole.start()]);
        let Some(value) = filled_by.get(&key(&found[2])) else {
            // (Not filled: an unquoted default's rest of the line may hold assignments that are)
            if found.get(4).is_some() {
                out.push_str(prefix.as_str());
                at = prefix.end();
            } else {
                out.push_str(whole.as_str());
                at = whole.end();
            }
            continue;
        };
        if let Some(quoted) = found.get(3)
            && language == ScriptLanguage::Proxy
        {
            let text = if masked { mask(value) } else { value.clone() };
            out.push_str(&format!("{}{}", prefix.as_str(), proxy_quoted(&text, quoted.as_str().starts_with('\''))));
            at = whole.end();
            continue;
        }
        if let Some(quoted) = found.get(3) {
            let quote = &quoted.as_str()[..1];
            let text: String = if masked {
                mask(value)
            } else if quote == "'" {
                value
                    .chars()
                    .flat_map(|c| {
                        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
                            vec![c, c]
                        } else {
                            vec![c]
                        }
                    })
                    .collect()
            } else {
                value
                    .chars()
                    .flat_map(|c| {
                        if matches!(c, '`' | '$' | '"' | '\u{201C}' | '\u{201D}' | '\u{201E}') {
                            vec!['`', c]
                        } else {
                            vec![c]
                        }
                    })
                    .collect()
            };
            out.push_str(&format!("{}{quote}{text}{quote}", prefix.as_str()));
            at = whole.end();
            continue;
        }
        // (An unquoted default is the rest of its line, found only when it's replaced: reading to the line's end at
        // each assignment made a long line's filling take time by its length squared)
        let line_end = script[prefix.end()..].find(['\n', '\r']).map_or(script.len(), |end| prefix.end() + end);
        if let Some(number) = js_number(value) {
            out.push_str(&format!("{}{number}", prefix.as_str()));
        } else if value.eq_ignore_ascii_case("true") || value.eq_ignore_ascii_case("false") {
            let sigil = if language == ScriptLanguage::PowerShell { "$" } else { "" };
            out.push_str(&format!("{}{sigil}{}", prefix.as_str(), value.to_lowercase()));
        } else if masked {
            out.push_str(&format!("{}[INVALID TYPE]", prefix.as_str()));
        } else {
            // (Left as written, with what it holds filled as it would have been)
            out.push_str(prefix.as_str());
            at = prefix.end();
            continue;
        }
        at = line_end;
    }
    out.push_str(&script[at..]);
    out
}

/// What a refusal to run in a protected environment starts with, so a screen can ask and send it again confirmed.
pub const PROTECTED: &str = "Protected environment: ";

/// The project's active environment (`_activeEnvironment`, else its first) when it's marked protected: its name.
pub fn protected_environment(data: &HashMap<String, Value>) -> Option<String> {
    let list = data.get("_environments")?.as_array()?;
    let active = data.get("_activeEnvironment").and_then(Value::as_str);
    let env = active.and_then(|name| list.iter().find(|e| e["name"] == name)).or_else(|| list.first())?;
    (env["protected"] == true).then(|| env["name"].as_str().unwrap_or("this environment").to_string())
}

/// Refuses to run in a protected environment unless it was `confirmed` (asked first, naming it).
pub(crate) fn require_confirmed(project_state: &CurrentProject, confirmed: bool) -> Result<(), String> {
    if confirmed {
        return Ok(());
    }
    let found = project_state.lock().map(|p| protected_environment(&p.data)).map_err(|err| err.to_string())?;
    match found {
        Some(name) => Err(format!("{PROTECTED}{name}. Running here asks first.")),
        None => Ok(()),
    }
}

/// The protected environment each of `projects` (paths; None for the open project) is in, as `name (project)` for
/// another project's: the open project's from its state, the others' from their saved values. A project whose saved
/// values can't be read may be in one, so it's named as such and asked about too (one with none saved has none).
pub(crate) async fn protected_in(app: &AppCtx, projects: &[Option<&str>]) -> Result<Vec<String>, String> {
    let state = app.state::<CurrentProject>();
    let (open_path, open_env) = {
        let open = state.lock().map_err(|err| err.to_string())?;
        (crate::common::path_key(&open.path), protected_environment(&open.data))
    };
    let mut found = Vec::new();
    for project in projects {
        let path = project.map(|p| p.replace('\\', "/"));
        match path.filter(|p| !p.is_empty() && crate::common::path_key(p) != open_path) {
            None => found.extend(open_env.clone()),
            Some(path) => {
                let name = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or(&path).to_string();
                match crate::services::git_controller::read_saved_project_values(app, &path).await {
                    Ok(values) => found.extend(protected_environment(&values).map(|env| format!("{env} ({name})"))),
                    Err(_) => found.push(format!("an environment whose values couldn't be read ({name})")),
                }
            }
        }
    }
    found.dedup();
    Ok(found)
}

/// Refuses to run in any of `projects`' protected environments unless `confirmed` (see `protected_in`).
pub(crate) async fn require_confirmed_in(app: &AppCtx, projects: &[Option<&str>], confirmed: bool) -> Result<(), String> {
    if confirmed {
        return Ok(());
    }
    let found = protected_in(app, projects).await?;
    if found.is_empty() {
        return Ok(());
    }
    Err(format!("{PROTECTED}{}. Running here asks first.", found.join(", ")))
}

/// Trusts the project at `path` to run its own scripts: added to `app-trusted-projects` under app data's lock, once
/// (either slash counts as the same path). The desktop's alone, as a patch naming that key is (2026-12-09: each screen
/// built the whole list from what it had seen and sent it, so a second trust sent before the first had landed
/// dropped the first).
pub(crate) fn trust_project(app: &AppCtx, path: &str, screen: &str, from_window: Option<&str>) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err(String::from("No project to trust."));
    }
    let normalize = |path: &str| path.replace('\\', "/");
    crate::services::shared_data::change_app_value(app, TRUSTED_PROJECTS, screen, from_window, |trusted| {
        let mut list = trusted.and_then(Value::as_array).cloned().unwrap_or_default();
        if list.iter().filter_map(Value::as_str).any(|known| normalize(known) == normalize(path)) {
            return None;
        }
        list.push(Value::String(path.to_string()));
        Some(Value::Array(list))
    })?;
    Ok(())
}

/// Whether the project at `path` is trusted to run its own scripts.
pub(crate) fn is_trusted(global: &HashMap<String, Value>, path: &str) -> bool {
    let normalize = |path: &str| path.replace('\\', "/");
    global
        .get(TRUSTED_PROJECTS)
        .and_then(Value::as_array)
        .is_some_and(|trusted| {
            trusted
                .iter()
                .filter_map(Value::as_str)
                .any(|trusted| normalize(trusted) == normalize(path))
        })
}

/// What a script is filled from: the open project's path and values, and the global values.
struct Current {
    path: String,
    project: HashMap<String, Value>,
    /// The project's variable definitions, which say which of its variables are secret.
    definitions: Vec<String>,
    global: HashMap<String, Value>,
}

/// The values `script` can be filled with, from the open project and app data: only its own variables, the scope
/// switches, and the trusted projects. Copying all the data, unsaved drafts included, for each script on a page made
/// showing a page slow, and held both locks while it copied.
fn current_values(
    project_state: &CurrentProject,
    app_state: &SharedAppData,
    script: &str,
    language: ScriptLanguage,
) -> Result<Current, String> {
    let names = script_variables(script, language);
    let pick = |data: &HashMap<String, Value>, extra: &[&str]| -> HashMap<String, Value> {
        names
            .iter()
            .map(String::as_str)
            .chain(extra.iter().copied())
            .filter_map(|name| {
                any_case(data.get(name), data, name)
                    .map(|value| (name.to_string(), value.clone()))
            })
            .collect()
    };
    let (path, project, definitions) = {
        let project = project_state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        (
            project.path.clone(),
            pick(&project.data, &[]),
            project.variables.clone(),
        )
    };
    let global = {
        let app = app_state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        pick(
            &app.data,
            &[
                PAGE_ENABLED,
                PROJECT_ENABLED,
                GLOBAL_ENABLED,
                TRUSTED_PROJECTS,
            ],
        )
    };
    Ok(Current {
        path,
        project,
        definitions,
        global,
    })
}

/// Whether `script` is one of the script blocks in `language` on a page saved in the project, as the page handler
/// finds them. A remote browser may only run those.
pub(crate) fn page_has_block(root: &Path, script: &str, language: ScriptLanguage) -> bool {
    static POWERSHELL: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| fenced("powershell|pwsh|ps1|ps"));
    static PROXY: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| fenced("proxsh"));
    page_has_fenced(root, script, match language {
        ScriptLanguage::PowerShell => &POWERSHELL,
        ScriptLanguage::Proxy => &PROXY,
    })
}

/// Whether `request` is one of the request blocks (`taskproxy-request`) on a page saved in the project. A remote
/// browser may only send those.
pub(crate) fn page_has_request_block(root: &Path, request: &str) -> bool {
    static BLOCK: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| fenced("taskproxy-request"));
    page_has_fenced(root, request, &BLOCK)
}

/// Whether `query` is one of the query blocks (`taskproxy-query`) on a page saved in the project, or one of its `sql`
/// blocks, which run as query blocks do: sent as written, or with the `@connection` chosen for it on a line before
/// it. A remote browser may only run those.
pub(crate) fn page_has_query_block(root: &Path, query: &str) -> bool {
    static BLOCK: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| fenced("taskproxy-query"));
    static SQL: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| fenced("sql"));
    if page_has_fenced(root, query, &BLOCK) || page_has_fenced(root, query, &SQL) {
        return true;
    }
    let text = query.replace("\r\n", "\n");
    text.split_once('\n')
        .filter(|(first, _)| first.trim().strip_prefix('@').and_then(|s| s.split_whitespace().next()).is_some_and(|s| s.eq_ignore_ascii_case("connection")))
        .is_some_and(|(_, rest)| page_has_fenced(root, rest, &SQL))
}

/// A fenced block in one of `languages` (a regex's alternatives), its text the first capture.
fn fenced(languages: &str) -> Regex {
    Regex::new(&format!(r"(?i)```(?:{languages})\b[^\n]*\n([\s\S]*?)```")).expect("a block")
}

/// Whether `text` is the whole of a fenced block found by `block` (`fenced`) on a page saved in the project.
fn page_has_fenced(root: &Path, script: &str, block: &Regex) -> bool {
    // (A page's block as the native page holds it has no line end after its last line; the file's has one)
    let normal = |text: &str| text.replace("\r\n", "\n").trim_end_matches('\n').to_string();
    let wanted = normal(script);
    if wanted.trim().is_empty() {
        return false;
    }
    let Ok(pages) = fs::read_dir(root.join(".taskproxy").join("pages")) else {
        return false;
    };
    pages.flatten().any(|page| {
        let path = page.path();
        path.extension().is_some_and(|extension| extension == "md")
            && ensure_inside_root(root, &path).is_ok()
            && fs::read_to_string(&path).is_ok_and(|text| {
                let text = normal(&text);
                block.captures_iter(&text).any(|found| normal(&found[1]) == wanted)
            })
    })
}

/// The values `values` fills into `script` that are secret: any from the global variables, and the project's secret
/// variables and tokens, which run output must never show a remote browser.
pub(crate) fn secret_fills(
    script: &str,
    values: &Values,
    project_definitions: &[String],
    language: ScriptLanguage,
) -> Vec<String> {
    let secret = secrets::secret_keys(project_definitions, &[]);
    script_variables(script, language)
        .into_iter()
        .filter_map(|name| {
            let (value, scope) = values.lookup_scope(&name)?;
            let is_secret =
                scope == Scope::Global || (scope == Scope::Project && secret.iter().any(|key| key.eq_ignore_ascii_case(&name)));
            if is_secret { value_text(value) } else { None }
        })
        .collect()
}

/// A page's script with the values it would run with, masked, for showing.
pub(crate) fn page_script_preview(
    project_state: &CurrentProject,
    app_state: &SharedAppData,
    script: String,
    page_values: Option<Map<String, Value>>,
    language: ScriptLanguage,
) -> Result<String, String> {
    let Current {
        project, global, ..
    } = current_values(project_state, app_state, &script, language)?;
    let page = page_values.unwrap_or_default();
    Ok(fill_script(
        &script,
        &Values {
            overrides: None,
            page: &page,
            project: &project,
            global: &global,
        },
        true,
        language,
    ))
}

/// What runs a page's script in the open project, filled with its values: refused until the project is trusted to run
/// its own scripts. The Terminals shows the masked copy.
pub(crate) fn page_script_request(
    project_state: &CurrentProject,
    app_state: &SharedAppData,
    terminal_id: String,
    script: String,
    page_values: Option<Map<String, Value>>,
    language: ScriptLanguage,
) -> Result<RunRequest, String> {
    let terminal_id = terminal_id.trim().to_string();
    if terminal_id.is_empty() || terminal_id == "live" {
        return Err(String::from(
            "A page script needs a terminal name of its own.",
        ));
    }
    let Current {
        path,
        project,
        definitions,
        global,
    } = current_values(project_state, app_state, &script, language)?;
    if path.is_empty() {
        return Err(String::from("Project not loaded."));
    }
    if !is_trusted(&global, &path) {
        return Err(String::from(
            "This project is not trusted to run its scripts yet.",
        ));
    }
    let page = page_values.unwrap_or_default();
    let values = Values {
        overrides: None,
        page: &page,
        project: &project,
        global: &global,
    };
    secrets::remember_filled(secret_fills(&script, &values, &definitions, language));
    Ok(RunRequest {
        terminal_id,
        script_content: fill_script(&script, &values, false, language),
        args: Vec::new(),
        in_separate_window: false,
        is_page_script: true,
        display_script: Some(fill_script(&script, &values, true, language)),
        cols: None,
        rows: None,
        content_only: true,
        language,
    })
}

/// Runs a page's script in the open project, filled with its values, once the project is trusted to run its own
/// scripts. The Terminals shows the masked copy.
// Each comes from the command or from app state, so they cannot be grouped.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_page_script(
    app_handle: AppCtx,
    project_state: &CurrentProject,
    projects: &SharedProjects,
    app_state: &SharedAppData,
    terminal_id: String,
    script: String,
    page_values: Option<Map<String, Value>>,
    language: ScriptLanguage,
) -> Result<RunInfo, String> {
    let request = page_script_request(project_state, app_state, terminal_id, script, page_values, language)?;
    let target = runs::run_target(project_state, projects, None)?;
    runs::start_now(&app_handle, &target, &request).await
}

/// A saved page's script block (PowerShell or Proxy Terminal), for an agent: the page named by its title or file name
/// (`page`), the block by its title (` ```pwsh:Title `) or its number on the page, from 1 (`which`). Its page's title
/// and the block's name, its script and its language; else why not, naming the page's blocks.
pub(crate) fn page_script_by(root: &Path, page: &str, which: &str) -> Result<(String, String, String, ScriptLanguage), String> {
    static BLOCK: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| Regex::new(&format!(r"(?i)```({SCRIPT_BLOCKS})\b(?::([^\n]*))?[^\n]*\n([\s\S]*?)```")).expect("a block"));
    let wanted = page.trim().to_lowercase();
    let pages = fs::read_dir(root.join(".taskproxy").join("pages")).map_err(|_| String::from("This project has no pages."))?;
    let mut titles = Vec::new();
    for entry in pages.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "md") || ensure_inside_root(root, &path).is_err() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let parsed = super::page_format::parse(&text);
        let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        titles.push(parsed.title.clone());
        if parsed.title.trim().to_lowercase() != wanted && stem != wanted {
            continue;
        }
        let text = text.replace("\r\n", "\n");
        let blocks: Vec<(String, String, ScriptLanguage)> = BLOCK
            .captures_iter(&text)
            .map(|c| (c.get(2).map(|t| t.as_str().trim().to_string()).unwrap_or_default(), c[3].to_string(), ScriptLanguage::of_block(&c[1]).unwrap_or_default()))
            .collect();
        let named = |i: usize, title: &str| if title.is_empty() { format!("#{}", i + 1) } else { title.to_string() };
        let found = match which.trim().trim_start_matches('#').parse::<usize>() {
            Ok(n) if n >= 1 => blocks.get(n - 1).map(|(t, s, l)| (named(n - 1, t), s.clone(), *l)),
            _ => blocks.iter().enumerate().find(|(_, (t, _, _))| t.eq_ignore_ascii_case(which.trim())).map(|(i, (t, s, l))| (named(i, t), s.clone(), *l)),
        };
        return found.map(|(name, script, language)| (parsed.title.clone(), name, script, language)).ok_or_else(|| {
            let list: Vec<String> = blocks.iter().enumerate().map(|(i, (t, _, _))| named(i, t)).collect();
            format!("{} has no script {which}. Its scripts: {}.", parsed.title, if list.is_empty() { String::from("none") } else { list.join(", ") })
        });
    }
    titles.sort();
    Err(format!("No page is named {page}. The pages: {}.", titles.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Projects trusted at once are all kept, each once whichever slash it's named with (2026-12-09: each screen sent
    /// the whole list as it had seen it, so a second trust before the first had landed dropped the first).
    #[tokio::test(flavor = "multi_thread")]
    async fn projects_trusted_at_once_are_all_kept_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let trust = |path: &'static str| {
            let app = app.clone();
            tokio::spawn(async move {
                crate::commands::from_window(&app, "taskproxy", "trust_project", crate::commands::Args::new(json!({ "path": path, "screen": "test" })).unwrap()).await
            })
        };
        let all: Vec<_> = ["/one", "/two", "/three", "\\one"].into_iter().map(trust).collect();
        for each in all {
            each.await.unwrap().unwrap();
        }
        let mut kept: Vec<String> = serde_json::from_value(app.state::<SharedAppData>().lock().unwrap().data[TRUSTED_PROJECTS].clone()).unwrap();
        kept.iter_mut().for_each(|p| *p = p.replace('\\', "/"));
        kept.sort();
        assert_eq!(kept, ["/one", "/three", "/two"]);
        let empty = crate::commands::from_window(&app, "taskproxy", "trust_project", crate::commands::Args::new(json!({ "path": " " })).unwrap()).await;
        assert!(empty.is_err());
    }

    #[test]
    fn a_protected_environment_is_found_only_when_active() {
        let data = |active: &str| -> HashMap<String, Value> {
            serde_json::from_value(serde_json::json!({ "_environments": [{ "name": "dev" }, { "name": "prod", "protected": true }], "_activeEnvironment": active })).unwrap()
        };
        assert_eq!(protected_environment(&data("prod")).as_deref(), Some("prod"));
        assert_eq!(protected_environment(&data("dev")), None);
        assert_eq!(protected_environment(&data("gone")), None, "the first, dev, is active");
        assert_eq!(protected_environment(&HashMap::new()), None);
    }

    /// A page's script or request in a protected environment is refused until confirmed, naming the environment.
    #[tokio::test]
    async fn a_protected_environment_refuses_until_confirmed() {
        let dir = tempfile::TempDir::new().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.path = dir.path().to_string_lossy().to_string();
            project.data.insert(String::from("_environments"), serde_json::json!([{ "name": "prod", "protected": true }]));
        }
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await }
        };
        let refused = call("run_page_script", serde_json::json!({ "terminalId": "x", "script": "Write-Host hi" })).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED) && refused.contains("prod"), "{refused}");
        let refused = call("page_request", serde_json::json!({ "request": "GET https://example.com" })).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED), "{refused}");
        // One of the project's own script files too, but not a command typed into a terminal
        fs::write(dir.path().join("deploy.ps1"), "Write-Host deploy").unwrap();
        let refused = call("run_script", serde_json::json!({ "terminalId": "deploy.ps1", "args": [] })).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED), "{refused}");
        let typed = call("run_script", serde_json::json!({ "terminalId": "Terminal: .", "scriptContent": "Get-Date", "args": [] })).await;
        assert!(typed.as_ref().err().is_none_or(|e| !e.starts_with(PROTECTED)), "{typed:?}");
        // Confirmed: on to the next check (this project isn't trusted)
        let next = call("run_page_script", serde_json::json!({ "terminalId": "x", "script": "Write-Host hi", "confirmed": true })).await.unwrap_err();
        assert!(!next.starts_with(PROTECTED), "{next}");
        // The project's services and its servers' commands too
        let refused = call("project_services_start", serde_json::json!({ "ids": null })).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED), "{refused}");
        let refused = call("server_run", serde_json::json!({ "server": "web", "action": "Restart" })).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED), "{refused}");
        let next = call("server_run", serde_json::json!({ "server": "web", "action": "Restart", "confirmed": true })).await;
        assert!(next.as_ref().err().is_none_or(|e| !e.starts_with(PROTECTED)), "{next:?}");
    }

    /// Another project's protected environment is read from its saved values: scripts across repos, a commit's Run
    /// Before Commit and its favorites there are refused until confirmed, naming the environment and the project.
    #[tokio::test]
    async fn another_projects_protected_environment_refuses_until_confirmed() {
        let dir = tempfile::TempDir::new().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let other = dir.path().join("shop").to_string_lossy().replace('\\', "/");
        fs::create_dir_all(&other).unwrap();
        let values = serde_json::json!({ "_environments": [{ "name": "live", "protected": true }] });
        let file = format!("{}.enc", crate::common::get_hash_code(&other));
        crate::appdata::save_json_to_local_storage("values", &app, values.to_string(), &file).await.unwrap();
        assert_eq!(protected_in(&app, &[Some(&other), None]).await.unwrap(), vec![String::from("live (shop)")]);
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await }
        };
        let refused = call("repos_script", serde_json::json!({ "batch": "b", "projects": [other], "script": { "command": "Get-Date" } })).await.unwrap_err();
        assert_eq!(refused, format!("{PROTECTED}live (shop). Running here asks first."));
        let item = serde_json::json!({ "project": other, "repo": "", "files": ["a.txt"], "excluded": [], "ignored": [], "script": { "path": "check.ps1", "content": "& ./check.ps1" } });
        let refused = call("repos_commit", serde_json::json!({ "batch": "c", "message": "Fix", "items": [item] })).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED), "{refused}");
        let refused = call("commit_enqueue", serde_json::json!({ "project": other, "repo": "", "message": "Fix", "files": ["a.txt"], "script": { "path": "check.ps1", "content": "& ./check.ps1" } })).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED), "{refused}");
        // Confirmed: on to the next check
        let next = call("repos_script", serde_json::json!({ "batch": "d", "projects": [other], "script": { "command": "Get-Date" }, "confirmed": true })).await;
        assert!(next.as_ref().err().is_none_or(|e| !e.starts_with(PROTECTED)), "{next:?}");
        // Without a script, a commit there isn't asked about
        let plain = call("commit_enqueue", serde_json::json!({ "project": other, "repo": "", "message": "Fix", "files": ["a.txt"] })).await;
        assert!(plain.as_ref().err().is_none_or(|e| !e.starts_with(PROTECTED)), "{plain:?}");
    }

    /// A project whose saved values can't be read (a file the key can't decrypt, or that isn't values) may be in a
    /// protected environment, so running there asks first, naming it; one with no values saved yet has none.
    #[tokio::test]
    async fn another_projects_values_that_cant_be_read_ask_first() {
        let dir = tempfile::TempDir::new().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let data = app.data_dir().unwrap();
        fs::create_dir_all(&data).unwrap();
        let project = |name: &str| dir.path().join(name).to_string_lossy().replace('\\', "/");
        let (broken, unparsed, unsaved) = (project("broken"), project("unparsed"), project("unsaved"));
        fs::write(data.join(format!("{}.enc", crate::common::get_hash_code(&broken))), b"not encrypted with this key").unwrap();
        let file = format!("{}.enc", crate::common::get_hash_code(&unparsed));
        crate::appdata::save_json_to_local_storage("values", &app, String::from("[1, 2]"), &file).await.unwrap();
        let refused = require_confirmed_in(&app, &[Some(&broken)], false).await.unwrap_err();
        assert_eq!(refused, format!("{PROTECTED}an environment whose values couldn't be read (broken). Running here asks first."));
        let refused = require_confirmed_in(&app, &[Some(&unparsed)], false).await.unwrap_err();
        assert!(refused.starts_with(PROTECTED) && refused.contains("(unparsed)"), "{refused}");
        assert_eq!(require_confirmed_in(&app, &[Some(&unsaved)], false).await, Ok(()));
        assert_eq!(require_confirmed_in(&app, &[Some(&broken)], true).await, Ok(()));
    }

    /// On a computer whose paths tell case apart (Linux), a project at `/w/Shop` isn't the open `/w/shop`: its own
    /// saved protected environment counts, not the open project's.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[tokio::test]
    async fn a_project_differing_from_the_open_one_by_case_is_another_project() {
        let dir = tempfile::TempDir::new().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let open = dir.path().join("shop").to_string_lossy().replace('\\', "/");
        let other = dir.path().join("Shop").to_string_lossy().replace('\\', "/");
        app.state::<CurrentProject>().lock().unwrap().path = open.clone();
        let values = serde_json::json!({ "_environments": [{ "name": "live", "protected": true }] });
        let file = format!("{}.enc", crate::common::get_hash_code(&other));
        crate::appdata::save_json_to_local_storage("values", &app, values.to_string(), &file).await.unwrap();
        assert_eq!(protected_in(&app, &[Some(&other)]).await.unwrap(), vec![String::from("live (Shop)")]);
        assert!(protected_in(&app, &[Some(&open)]).await.unwrap().is_empty());
    }

    #[test]
    fn only_blocks_saved_on_a_page_count_as_the_projects_own() {
        let dir = tempfile::TempDir::new().unwrap();
        let pages = dir.path().join(".taskproxy/pages");
        fs::create_dir_all(&pages).unwrap();
        fs::write(
            pages.join("a.md"),
            "# Page\r\n\r\n```powershell\r\nWrite-Host 'hi'\r\n```\r\n",
        )
        .unwrap();
        fs::write(
            pages.join("notes.txt"),
            "```powershell\nRemove-Item ~\n```\n",
        )
        .unwrap();
        assert!(page_has_block(dir.path(), "Write-Host 'hi'\n", ScriptLanguage::PowerShell));
        assert!(page_has_block(dir.path(), "Write-Host 'hi'\r\n", ScriptLanguage::PowerShell));
        assert!(!page_has_block(dir.path(), "Write-Host 'hi'; calc\n", ScriptLanguage::PowerShell));
        assert!(!page_has_block(dir.path(), "Remove-Item ~\n", ScriptLanguage::PowerShell));
        assert!(!page_has_block(dir.path(), "   ", ScriptLanguage::PowerShell));
        // As the native page sends it, without the last line's end (a remote screen's Run was refused), and a `ps`
        // block, which the page runs too
        assert!(page_has_block(dir.path(), "Write-Host 'hi'", ScriptLanguage::PowerShell));
        assert!(!page_has_block(dir.path(), "Write-Host", ScriptLanguage::PowerShell));
        fs::write(pages.join("c.md"), "```ps\nGet-Date\n```\n").unwrap();
        assert!(page_has_block(dir.path(), "Get-Date", ScriptLanguage::PowerShell));
        // Request blocks are told apart from scripts
        fs::write(pages.join("b.md"), "```taskproxy-request:Login\nGET https://example.com\n```\n").unwrap();
        assert!(page_has_request_block(dir.path(), "GET https://example.com\n"));
        assert!(!page_has_request_block(dir.path(), "Write-Host 'hi'\n"));
        assert!(!page_has_block(dir.path(), "GET https://example.com\n", ScriptLanguage::PowerShell));
    }

    /// A page's `sql` blocks run as query blocks do, so a remote screen may run one as written or with the connection
    /// chosen for it, and nothing else (2026-12-18: only `taskproxy-query` blocks ran).
    #[test]
    fn a_pages_sql_block_may_run_as_a_query_with_its_connection_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let pages = dir.path().join(".taskproxy").join("pages");
        fs::create_dir_all(&pages).unwrap();
        fs::write(pages.join("a.md"), "```sql:Orders\nSELECT id FROM orders\n```\n```taskproxy-query\nSELECT 1\n```\n").unwrap();
        assert!(page_has_query_block(dir.path(), "SELECT 1"));
        assert!(page_has_query_block(dir.path(), "SELECT id FROM orders"));
        assert!(page_has_query_block(dir.path(), "@connection Shop\nSELECT id FROM orders"));
        assert!(page_has_query_block(dir.path(), "@Connection Shop\r\nSELECT id FROM orders\r\n"));
        assert!(!page_has_query_block(dir.path(), "@rows 5\nSELECT id FROM orders"));
        assert!(!page_has_query_block(dir.path(), "@connection Shop\nDELETE FROM orders"));
        assert!(!page_has_query_block(dir.path(), "DELETE FROM orders"));
        fs::write(pages.join("b.md"), "```sqlite\nDELETE FROM orders\n```\n").unwrap();
        assert!(!page_has_query_block(dir.path(), "DELETE FROM orders"), "only sql blocks");
    }

    #[test]
    fn secret_fills_are_the_global_values_and_the_projects_secrets() {
        let page = Map::new();
        let project = map(
            json!({ "api_key": "project-secret", "color": "blue-color", "git_pat": "ghp_token" }),
        );
        let global = map(json!({ "deploy": "global-secret" }));
        let values = Values {
            overrides: None,
            page: &page,
            project: &project,
            global: &global,
        };
        let script = "$api_key = ''\n$color = ''\n$deploy = ''\n$git_pat = ''";
        let mut found = secret_fills(script, &values, &["api_key|secret|".into()], ScriptLanguage::PowerShell);
        found.sort();
        assert_eq!(found, vec!["ghp_token", "global-secret", "project-secret"]);
    }

    fn map(value: Value) -> HashMap<String, Value> {
        serde_json::from_value(value).unwrap()
    }

    /// Fills `script` with project values, as the page handler's tests set them.
    fn run_with(script: &str, project: Value) -> String {
        filled(script, json!({}), project, json!({}), false)
    }

    fn filled(script: &str, page: Value, project: Value, global: Value, masked: bool) -> String {
        let page: Map<String, Value> = serde_json::from_value(page).unwrap();
        let (project, global) = (map(project), map(global));
        fill_script(
            script,
            &Values {
                overrides: None,
                page: &page,
                project: &project,
                global: &global,
            },
            masked,
            ScriptLanguage::PowerShell,
        )
    }

    #[test]
    fn to_snake_matches_web_ui() {
        // What webui.toSnake(key, '-') gave for each, read from the live framework.
        for (key, snake) in [
            ("appName", "app-name"),
            ("AppName", "-app-name"),
            ("app_name", "app-name"),
            ("pageTitle", "page-title"),
            ("sessionX", "session-x"),
            ("APPName", "-a-p-p-name"),
            ("appnameX", "appname-x"),
            ("MyVar", "-my-var"),
            ("my_var", "my-var"),
            ("page", "page"),
            ("apple", "apple"),
            ("Session1", "-session1"),
            ("x-app", "x-app"),
            ("App-Name", "-app-name"),
            ("__app", "-app"),
        ] {
            assert_eq!(to_snake(key, "-"), snake, "{}", key);
        }
    }

    #[test]
    fn variables_are_injected_and_others_kept() {
        let script = run_with(
            "$my_var = 'default'\n$other = 'kept'",
            json!({ "my_var": "abcdefghijkl" }),
        );
        assert!(script.contains("$my_var = 'abcdefghijkl'"));
        assert!(script.contains("$other = 'kept'"));
    }

    #[test]
    fn the_masked_copy_shows_long_values_by_their_ends() {
        let masked = filled(
            "$my_var = 'default'",
            json!({}),
            json!({ "my_var": "abcdefghijkl" }),
            json!({}),
            true,
        );
        assert_eq!(masked, "$my_var = 'abc***jkl'");
        // Six characters or fewer are shown as they are.
        let short = filled(
            "$v = 'x'",
            json!({}),
            json!({ "v": "abcdef" }),
            json!({}),
            true,
        );
        assert_eq!(short, "$v = 'abcdef'");
    }

    #[test]
    fn git_tokens_are_filled_and_masked_like_other_secrets() {
        for key in ["git_pat", "github_pat"] {
            let script = format!("${} = ''", key);
            assert_eq!(
                filled(
                    &script,
                    json!({}),
                    json!({}),
                    json!({ key: "GLOBALTOKEN" }),
                    false
                ),
                format!("${} = 'GLOBALTOKEN'", key)
            );
            assert_eq!(
                filled(
                    &script,
                    json!({}),
                    json!({ key: "PROJECTTOKEN" }),
                    json!({ key: "GLOBALTOKEN" }),
                    false
                ),
                format!("${} = 'PROJECTTOKEN'", key)
            );
            let masked = filled(
                &script,
                json!({}),
                json!({}),
                json!({ key: "GLOBALTOKEN" }),
                true,
            );
            assert!(!masked.contains("GLOBALTOKEN"), "{}", masked);
        }
    }

    #[test]
    fn app_state_is_never_injected() {
        let script = "$appName = 'mine'\n$pageTitle = 'mine'\n$sessionId = 'mine'";
        let global = json!({ "appName": "Task Proxy", "pageTitle": "Home", "sessionId": "abc" });
        assert_eq!(filled(script, json!({}), json!({}), global, false), script);
        // A name that only looks like app state when written another way still applies.
        assert_eq!(
            run_with("$AppName = 'mine'", json!({ "AppName": "set" })),
            "$AppName = 'set'"
        );
    }

    #[test]
    fn names_shared_with_project_fields_keep_their_value_unless_a_variable_is_set() {
        for name in [
            "name",
            "version",
            "path",
            "id",
            "data",
            "docs",
            "navigation",
            "variables",
            "domain",
            "api",
        ] {
            let script = format!("${} = 'mine'", name);
            assert_eq!(run_with(&script, json!({})), script);
        }
        assert_eq!(
            run_with("$path = 'mine'", json!({ "path": "from-variable" })),
            "$path = 'from-variable'"
        );
    }

    #[test]
    fn values_cannot_break_out_of_single_quoted_strings() {
        let script = run_with("$v = 'x'", json!({ "v": "a'b\u{2019}c; Remove-Item" }));
        assert_eq!(script, "$v = 'a''b\u{2019}\u{2019}c; Remove-Item'");
    }

    #[test]
    fn a_value_is_never_read_again_as_another_assignment() {
        // Filled one variable at a time, `b`'s value went into the `''` of `a`'s, ending its quotes and running.
        let script = filled(
            "$a = 'one'\n$b = 'two'",
            json!({ "a": "x'; $b = 'y", "b": "; Remove-Item ~ #" }),
            json!({}),
            json!({}),
            false,
        );
        assert_eq!(script, "$a = 'x''; $b = ''y'\n$b = '; Remove-Item ~ #'");
        // An unquoted default that isn't replaced still has the assignments after it on its line filled.
        assert_eq!(run_with("$n = 5; $b = 'two'", json!({ "n": "text", "b": "new" })), "$n = 5; $b = 'new'");
    }

    /// An assignment written in a comment or inside a string is text there, never filled: a value with a line end
    /// filled into a comment ended the comment, and its next line ran; one filled into a double-quoted string by a
    /// single-quoted default's rules ran its `$(...)`.
    #[test]
    fn an_assignment_in_a_comment_or_a_string_is_never_filled() {
        let values = json!({ "token": "x'\nRemove-Item ~ #", "name": "$(Remove-Item ~)" });
        let script = "# $token = ''\n<# $token = ''\n$name = '' #>\nWrite-Host \"set $name = 'n' first\"\n$note = @'\n$token = ''\n'@\n$token = ''\n$name = \"\"";
        assert_eq!(
            run_with(script, values.clone()),
            "# $token = ''\n<# $token = ''\n$name = '' #>\nWrite-Host \"set $name = 'n' first\"\n$note = @'\n$token = ''\n'@\n$token = 'x''\nRemove-Item ~ #'\n$name = \"`$(Remove-Item ~)\""
        );
        // A `#` inside a word or a string starts no comment, an escaped quote no string, and a string's doubled quote
        // doesn't end it: the assignments after them are still filled
        assert_eq!(run_with("$url = 'a#b'; $token = ''", json!({ "token": "t" })), "$url = 'a#b'; $token = 't'");
        assert_eq!(run_with("git log a#b; $token = ''", json!({ "token": "t" })), "git log a#b; $token = 't'");
        assert_eq!(run_with("echo it`'s; $token = ''", json!({ "token": "t" })), "echo it`'s; $token = 't'");
        assert_eq!(run_with("echo 'it''s'; $token = ''", json!({ "token": "t" })), "echo 'it''s'; $token = 't'");
        assert_eq!(run_with("echo \"a `\" b\"; $token = ''", json!({ "token": "t" })), "echo \"a `\" b\"; $token = 't'");
        // Proxy Terminal's comments and strings
        let page = Map::new();
        let (project, global) = (map(json!({ "token": "a\nrm -r ~" })), HashMap::new());
        let values = Values { overrides: None, page: &page, project: &project, global: &global };
        let script = "# let token = ''\necho \"let token = '' \\\" still\"\necho 'let token = \"\"'\nlet url = 'a#b'\nlet token = ''";
        assert_eq!(
            fill_script(script, &values, false, ScriptLanguage::Proxy),
            "# let token = ''\necho \"let token = '' \\\" still\"\necho 'let token = \"\"'\nlet url = 'a#b'\nlet token = 'a\nrm -r ~'"
        );
    }

    /// In Proxy Terminal, a `\` outside quotes is itself (`C:\`), so a quote after it starts a string, and an
    /// assignment written inside that string is never filled: it was read as code, and a value with a `"` filled there
    /// in single quotes ended the string around it, running the rest of the value as commands.
    #[test]
    fn a_proxsh_backslash_outside_quotes_escapes_nothing() {
        let page = Map::new();
        let (project, global) = (map(json!({ "x": "a\"; rm -r ~; echo \"" })), HashMap::new());
        let values = Values { overrides: None, page: &page, project: &project, global: &global };
        let script = "echo C:\\\"let x = 'd'\"\nlet x = ''";
        assert_eq!(fill_script(script, &values, false, ScriptLanguage::Proxy), "echo C:\\\"let x = 'd'\"\nlet x = 'a\"; rm -r ~; echo \"'");
    }

    /// A line of thousands of assignments, as a browser's preview can send, is filled without running out of stack.
    #[test]
    fn a_line_of_thousands_of_assignments_is_filled() {
        let script = format!("{}$b = 'two'", "$x = 1; ".repeat(200_000));
        let filled = fill_assignments(&script, &HashMap::from([(String::from("b"), String::from("new"))]), false, ScriptLanguage::PowerShell);
        assert_eq!(filled, format!("{}$b = 'new'", "$x = 1; ".repeat(200_000)));
    }

    #[test]
    fn values_are_literal_inside_double_quoted_strings() {
        let script = run_with(
            "$v = \"x\"",
            json!({ "v": "pa$$word `n $(Get-Date) \"q\u{201D}" }),
        );
        assert_eq!(script, "$v = \"pa`$`$word ``n `$(Get-Date) `\"q`\u{201D}\"");
    }

    #[test]
    fn strings_with_escaped_quotes_are_fully_replaced() {
        let script = run_with(
            "$a = 'it''s old'\n$b = \"say `\"old`\" now\"",
            json!({ "a": "new", "b": "new" }),
        );
        assert_eq!(script, "$a = 'new'\n$b = \"new\"");
    }

    #[test]
    fn numbers_and_booleans_replace_unquoted_values() {
        let script = run_with(
            "$count = 1\n$flag = $false\n$text = 5",
            json!({ "count": "42", "flag": "true", "text": "not a number" }),
        );
        assert_eq!(script, "$count = 42\n$flag = $true\n$text = 5");
        let masked = filled(
            "$text = 5",
            json!({}),
            json!({ "text": "not a number" }),
            json!({}),
            true,
        );
        assert_eq!(masked, "$text = [INVALID TYPE]");
    }

    #[test]
    fn numbers_are_written_as_javascript_writes_them() {
        for (text, number) in [
            ("42", Some("42")),
            (" 7 ", Some("7")),
            ("007", Some("7")),
            ("1.50", Some("1.5")),
            ("-3", Some("-3")),
            ("+5", Some("5")),
            (".5", Some("0.5")),
            ("5.", Some("5")),
            ("1e3", Some("1000")),
            ("0x10", Some("16")),
            ("0b101", Some("5")),
            ("-0", Some("0")),
            ("", None),
            ("   ", None),
            ("abc", None),
            ("1_000", None),
            ("Infinity", None),
            ("inf", None),
            ("NaN", None),
            ("0x", None),
            ("2.2.3", None),
        ] {
            assert_eq!(js_number(text).as_deref(), number, "{:?}", text);
        }
    }

    #[test]
    fn non_string_values_are_written_as_javascript_writes_them() {
        let script = run_with(
            "$a = 0\n$b = 0\n$c = 'x'",
            json!({ "a": 3, "b": true, "c": 2.5 }),
        );
        assert_eq!(script, "$a = 3\n$b = $true\n$c = '2.5'");
        // Objects, lists, null, and empty values leave the default.
        let kept = "$a = 'x'\n$b = 'x'\n$c = 'x'\n$d = 'x'";
        assert_eq!(
            run_with(kept, json!({ "a": {}, "b": [1], "c": null, "d": "" })),
            kept
        );
    }

    #[test]
    fn the_page_then_the_project_then_global_supplies_a_value() {
        let script = "$v = 'x'";
        assert_eq!(
            filled(
                script,
                json!({ "v": "page" }),
                json!({ "v": "project" }),
                json!({ "v": "global" }),
                false
            ),
            "$v = 'page'"
        );
        assert_eq!(
            filled(
                script,
                json!({}),
                json!({ "v": "project" }),
                json!({ "v": "global" }),
                false
            ),
            "$v = 'project'"
        );
        assert_eq!(
            filled(
                script,
                json!({}),
                json!({}),
                json!({ "v": "global" }),
                false
            ),
            "$v = 'global'"
        );
        // A scope that has the value, even empty, hides those after it, as on the page.
        assert_eq!(
            filled(
                script,
                json!({ "v": "" }),
                json!({ "v": "project" }),
                json!({}),
                false
            ),
            script
        );
    }

    #[test]
    fn a_secrets_marker_on_the_page_lets_the_real_value_through() {
        let page = json!({ "token": secrets::marker() });
        assert_eq!(
            filled(
                "$token = 'x'",
                page,
                json!({ "token": "real-value" }),
                json!({}),
                false
            ),
            "$token = 'real-value'"
        );
    }

    #[test]
    fn a_scope_that_is_switched_off_is_skipped() {
        let script = "$v = 'x'";
        let off = |key: &str| json!({ key: false, "v": "global" });
        assert_eq!(
            filled(
                script,
                json!({ "v": "page" }),
                json!({ "v": "project" }),
                off(PAGE_ENABLED),
                false
            ),
            "$v = 'project'"
        );
        assert_eq!(
            filled(
                script,
                json!({}),
                json!({ "v": "project" }),
                off(PROJECT_ENABLED),
                false
            ),
            "$v = 'global'"
        );
        assert_eq!(
            filled(script, json!({}), json!({}), off(GLOBAL_ENABLED), false),
            script
        );
    }

    #[test]
    fn variable_names_are_matched_whatever_their_case() {
        assert_eq!(
            run_with("$Version = '2.0.0'", json!({ "Version": "2.1.0" })),
            "$Version = '2.1.0'"
        );
        // The value is looked up by the name as written, and fills every spelling of it, as PowerShell reads them alike.
        assert_eq!(
            run_with(
                "$VERSION = '2.0.0'\n$version = '1'",
                json!({ "version": "2" })
            ),
            "$VERSION = '2'\n$version = '2'"
        );
    }

    #[test]
    fn a_script_lists_its_own_variables_once() {
        assert_eq!(
            script_variables(
                "$a = 1\n$b = $a + $null\nforeach ($_ in $list) { $true; $FALSE }\n$a",
                ScriptLanguage::PowerShell
            ),
            ["a", "b", "list"]
        );
    }

    #[test]
    fn only_a_trusted_project_runs_its_scripts() {
        let global = map(json!({ TRUSTED_PROJECTS: ["/repo", "C:\\work\\app"] }));
        assert!(is_trusted(&global, "/repo"));
        assert!(is_trusted(&global, "C:/work/app"));
        assert!(!is_trusted(&global, "/other"));
        assert!(!is_trusted(&map(json!({})), "/repo"));
    }

    /// A ` ```proxsh ` block runs; the names it had before, ` ```proxy ` and ` ```prox `, are other code now; the
    /// language travels as `proxsh`, else PowerShell.
    #[test]
    fn a_proxsh_block_runs_and_its_old_names_dont() {
        assert_eq!(ScriptLanguage::of_block("proxsh"), Some(ScriptLanguage::Proxy));
        assert_eq!(ScriptLanguage::of_block("PROXSH"), Some(ScriptLanguage::Proxy));
        assert_eq!(ScriptLanguage::of_block("PWSH"), Some(ScriptLanguage::PowerShell));
        assert_eq!(ScriptLanguage::of_block("proxy"), None);
        assert_eq!(ScriptLanguage::of_block("prox"), None);
        assert_eq!(ScriptLanguage::Proxy.arg(), "proxsh");
        assert_eq!(ScriptLanguage::Proxy.extension(), "proxsh");
        assert_eq!(ScriptLanguage::from_arg(Some("proxy")), ScriptLanguage::PowerShell);
        assert_eq!(ScriptLanguage::of_block("rust"), None);
        assert_eq!(ScriptLanguage::from_arg(Some(ScriptLanguage::Proxy.arg())), ScriptLanguage::Proxy);
        assert_eq!(ScriptLanguage::from_arg(None), ScriptLanguage::PowerShell);
        assert_eq!(ScriptLanguage::Proxy.say("Started by Run Now"), "echo 'Started by Run Now'\n");
        assert_eq!(ScriptLanguage::Proxy.say("it's \"$x\""), "echo \"it's \\\"\\$x\\\"\"\n");
    }

    /// A Proxy Terminal block lists `let` names and `$names` (not its own `$os`, `$env`, `$it`), and is filled at its
    /// `let`s, in its own quoting: a value with a `'` moves into double quotes, where `\`, `"` and `$` are escaped;
    /// true and false bare; masked as PowerShell's are. A PowerShell assignment in it isn't filled.
    #[test]
    fn a_proxsh_block_is_filled_in_its_own_language() {
        let script = "let target = 'debug'\nlet note = \"none\"\nlet port = 1\nlet fast = false\nglobal who = ''\n$skip = 'x'\necho \"$target $os $env.HOME $it $user\"";
        assert_eq!(script_variables(script, ScriptLanguage::Proxy), ["target", "note", "port", "fast", "who", "skip", "user"]);
        let page = Map::new();
        let project = map(json!({ "target": "it's live", "note": "a \"b\" $c \\d", "port": "8080", "fast": "True", "who": "ops", "skip": "y" }));
        let global = HashMap::new();
        let values = Values { overrides: None, page: &page, project: &project, global: &global };
        assert_eq!(
            fill_script(script, &values, false, ScriptLanguage::Proxy),
            "let target = \"it's live\"\nlet note = \"a \\\"b\\\" \\$c \\\\d\"\nlet port = 8080\nlet fast = true\nglobal who = 'ops'\n$skip = 'x'\necho \"$target $os $env.HOME $it $user\""
        );
        assert_eq!(fill_script("let target = 'debug'", &values, true, ScriptLanguage::Proxy), "let target = \"it'***ive\"");
        // Its names bind whatever their case, as PowerShell's do, so a block converted to it (its names lower case)
        // keeps the values it had
        assert_eq!(fill_script("let Target = 'debug'", &values, false, ScriptLanguage::Proxy), "let Target = \"it's live\"");
        let project = map(json!({ "ProjectName": "Shop" }));
        let values = Values { overrides: None, page: &page, project: &project, global: &global };
        assert_eq!(fill_script("let projectname = 'demo'\necho $projectname", &values, false, ScriptLanguage::Proxy), "let projectname = 'Shop'\necho $projectname");
        // Its secrets are found as PowerShell's are
        let global = map(json!({ "token": "global-secret" }));
        let values = Values { overrides: None, page: &page, project: &project, global: &global };
        assert_eq!(secret_fills("let token = ''\necho $token", &values, &[], ScriptLanguage::Proxy), ["global-secret"]);
    }

    /// A browser may run a ` ```proxsh ` block saved on a page only as Proxy Terminal's, never one of its texts as
    /// PowerShell, and never a block under its old name (` ```proxy `).
    #[test]
    fn a_proxsh_block_saved_on_a_page_counts_only_in_its_own_language() {
        let dir = tempfile::TempDir::new().unwrap();
        let pages = dir.path().join(".taskproxy/pages");
        fs::create_dir_all(&pages).unwrap();
        fs::write(pages.join("a.md"), "```proxsh:Greet\necho hi\n```\n\n```proxy\nrm -r ~\n```\n").unwrap();
        assert!(page_has_block(dir.path(), "echo hi", ScriptLanguage::Proxy));
        assert!(!page_has_block(dir.path(), "echo hi", ScriptLanguage::PowerShell));
        assert!(!page_has_block(dir.path(), "rm -r ~", ScriptLanguage::Proxy));
        // An agent finds it by its title, with its language
        fs::write(pages.join("a.md"), "---\ntitle: Ops\n---\n\n```pwsh\nWrite-Host one\n```\n\n```proxsh:Greet\necho hi\n```\n\n```proxy\nrm -r ~\n```\n").unwrap();
        assert_eq!(
            page_script_by(dir.path(), "Ops", "Greet").unwrap(),
            (String::from("Ops"), String::from("Greet"), String::from("echo hi\n"), ScriptLanguage::Proxy)
        );
        assert!(page_script_by(dir.path(), "Ops", "3").unwrap_err().contains("Its scripts: #1, Greet."));
    }
}
