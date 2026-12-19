//! Which variable a name means. A name may be written another way than the variable's own (`API_URL` finds `apiUrl`),
//! but two variables may differ only in that way (`admin_pw` and `adminPW`), so the closest spelling is the one meant.

use serde_json::{Map, Value};
use std::collections::HashMap;

/// The app data keys switching each scope of variables on or off: the page's, the project's and the global ones.
pub const PAGE_ON: &str = "app-env-page-enabled";
pub const PROJECT_ON: &str = "app-env-project-enabled";
pub const GLOBAL_ON: &str = "app-env-global-enabled";
pub const SCOPE_SWITCHES: [&str; 3] = [PAGE_ON, PROJECT_ON, GLOBAL_ON];

/// Whether a scope's switch (`key`, in the app's data, `global`) is on. One never set is on, as the app sets each
/// when it starts.
pub fn scope_on(global: &HashMap<String, Value>, key: &str) -> bool {
    match global.get(key) {
        None => true,
        Some(Value::Bool(on)) => *on,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Number(number)) => number.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::Null) => false,
        Some(_) => true,
    }
}

/// A name's letters and digits, lower case (`API_URL`, `apiUrl` and `api-url` are one).
fn plain(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// How far `key` is spelled from `name`: 0 the same, 1 in another case, 2 with other separators. None: another name.
fn distance(key: &str, name: &str) -> Option<u8> {
    if key == name {
        Some(0)
    } else if key.eq_ignore_ascii_case(name) {
        Some(1)
    } else {
        let want = plain(name);
        (!want.is_empty() && plain(key) == want).then_some(2)
    }
}

/// The one of `all` (each with its scope, the lowest first) that `name` means: the closest spelling, then the first
/// scope, then by name, so it's the same one every time.
pub fn closest<'a, T>(all: impl IntoIterator<Item = (usize, &'a str, T)>, name: &str) -> Option<T> {
    all.into_iter()
        .filter_map(|(scope, key, value)| distance(key, name).map(|far| ((far, scope, key), value)))
        .min_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, value)| value)
}

/// How JavaScript writes a number: whole numbers without a decimal point.
pub(crate) fn js_format(number: f64) -> String {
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

/// Web UI's `toSnake`: each capital becomes `sep` and its lower case letter, then runs of `-`, `_` and spaces
/// become one `sep`, so `appName` is `app-name` and `AppName` is `-app-name`.
pub fn to_snake(text: &str, sep: &str) -> String {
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

/// Which variables a value was found in, in the order they're looked in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    Page,
    Project,
    Global,
}

/// The variables a name is looked up in: the page's, the open project's, and the global ones (the app's data, which
/// also holds each scope's switch).
pub struct Scopes<'a> {
    pub page: &'a Map<String, Value>,
    pub project: &'a HashMap<String, Value>,
    pub global: &'a HashMap<String, Value>,
}

/// A variable found by `find`: its value, the scope it's in, and its name as written there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found<'a> {
    pub value: &'a Value,
    pub scope: Scope,
    pub key: &'a str,
}

impl Found<'_> {
    /// Its value as text (`value_text`), which `find` only gives for one that has a value.
    pub fn text(&self) -> String {
        value_text(self.value).unwrap_or_default()
    }

    /// Whether it's secret: every global variable is, and a project's as its definition (`definitions`) says.
    pub fn secret(&self, definitions: &[String]) -> bool {
        match self.scope {
            Scope::Page => false,
            Scope::Project => super::secrets::secret_keys(definitions, &[]).contains(self.key),
            Scope::Global => true,
        }
    }
}

/// The variable `name` means, as every page block, script, message and setting looks one up: the page's if it has
/// one with a value, else the project's, else the global one, each scope only while it's switched on. A name written
/// another way (`API_URL` for `apiUrl`) is found too, but the closest spelling comes first, whatever its scope
/// (`closest`: a global `admin_pw` is what `{admin_pw}` means, not the project's `adminPW`), then the page, project and
/// global ones in that order. A variable with no value (empty, null, or a list or object) is passed over, and so are
/// the app's own keys, the project's `_` settings, and a page value that's a secret's marker (it stands for the
/// project's or global value it was copied from).
pub fn find<'a>(name: &str, scopes: &Scopes<'a>) -> Option<Found<'a>> {
    find_with(name, scopes, true)
}

/// `find`, each scope looked in whether it's switched on or not (`switches` false) for a setting naming the variable
/// it takes, such as a connection's password variable.
fn find_with<'a>(name: &str, scopes: &Scopes<'a>, switches: bool) -> Option<Found<'a>> {
    let on = |key: &str| !switches || scope_on(scopes.global, key);
    let page = scopes.page.iter().filter(|_| on(PAGE_ON)).filter(|(_, v)| !super::secrets::is_marker(v)).map(|(k, v)| (Scope::Page, k, v));
    let project = scopes.project.iter().filter(|_| on(PROJECT_ON)).filter(|(k, _)| !k.starts_with('_')).map(|(k, v)| (Scope::Project, k, v));
    let global = scopes.global.iter().filter(|_| on(GLOBAL_ON)).map(|(k, v)| (Scope::Global, k, v));
    let all = page.chain(project).chain(global).filter(|(_, k, v)| !super::secrets::is_app_key(k) && value_text(v).is_some());
    closest(all.map(|(scope, k, v)| (scope as usize, k.as_str(), Found { value: v, scope, key: k.as_str() })), name)
}

/// Whether `key` may be the variable `name` means, spelled another way (`closest` picks among them).
pub(crate) fn spelled_alike(key: &str, name: &str) -> bool {
    distance(key, name).is_some()
}

/// The text of the open project's or global variable `name` means, for a setting that names it (a password variable):
/// `find`, with no page, whether the scopes are switched on or not.
pub(crate) fn value_named(name: &str, project: &HashMap<String, Value>, global: &HashMap<String, Value>) -> Option<String> {
    find_with(name, &Scopes { page: &Map::new(), project, global }, false).map(|f| f.text())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, json};

    fn values(all: &[(&str, &str)]) -> HashMap<String, Value> {
        all.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
    }

    fn object(all: &[(&str, Value)]) -> Map<String, Value> {
        all.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    /// One lookup for every page block, script, message and setting: the page's variable with a value, else the
    /// project's, else the global one; one set empty, null or a list is passed over, as are the app's own keys, the
    /// project's `_` settings and a page's secret marker; a scope switched off is skipped, but not for a setting naming
    /// its variable (2026-12-19: scripts, requests, SQL fields, messages and settings each looked variables up their own
    /// way).
    #[test]
    fn a_variable_is_the_pages_then_the_projects_then_the_global_one_with_a_value() {
        let page = object(&[("who", json!("")), ("token", super::super::secrets::marker()), ("list", json!([1]))]);
        let project: HashMap<String, Value> = [("who", json!("project")), ("_who", json!("setting")), ("token", json!("t0k3n_value")), ("list", json!(null))].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let global: HashMap<String, Value> = [("Who", json!("global")), ("list", json!(7)), ("app-theme", json!("dark"))].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let scopes = Scopes { page: &page, project: &project, global: &global };
        let found = find("who", &scopes).unwrap();
        assert_eq!((found.text(), found.scope, found.key), (String::from("project"), Scope::Project, "who"));
        assert_eq!(find("token", &scopes).map(|f| (f.scope, f.secret(&[String::from("token|secret|")]))), Some((Scope::Project, true)));
        let list = find("list", &scopes).unwrap();
        assert_eq!((list.text(), list.scope, list.secret(&[])), (String::from("7"), Scope::Global, true));
        assert_eq!(find("app-theme", &scopes), None);
        assert_eq!(find("_who", &scopes).map(|f| f.key), Some("who"), "never the project's _ setting");
        let page = object(&[("who", json!("page"))]);
        assert_eq!(find("who", &Scopes { page: &page, project: &project, global: &global }).map(|f| f.text()).as_deref(), Some("page"));
        // (Switched off)
        let mut off = global.clone();
        off.insert(String::from(PROJECT_ON), json!(false));
        assert_eq!(find("who", &Scopes { page: &Map::new(), project: &project, global: &off }).map(|f| f.scope), Some(Scope::Global));
        off.insert(String::from(GLOBAL_ON), json!(false));
        assert_eq!(find("who", &Scopes { page: &Map::new(), project: &project, global: &off }), None);
        assert_eq!(value_named("who", &project, &off).as_deref(), Some("project"), "a setting's variable, whatever the switches");
    }

    /// Two variables whose names differ only in capitals and underscores are each found by their own name, whichever
    /// scope they're in (2026-12-15: a login set to `admin_pw` was filled with `adminPW`'s password). Each is asked of
    /// many maps, since a map's order differs from one to the next.
    #[test]
    fn variables_spelled_alike_are_each_found_by_their_own_name() {
        let none = HashMap::new();
        for _ in 0..50 {
            let both = values(&[("admin_pw", "one"), ("adminPW", "two"), ("ADMIN-PW", "three")]);
            for (name, value) in [("admin_pw", "one"), ("adminPW", "two"), ("ADMIN-PW", "three"), ("ADMIN_PW", "one"), ("adminpw", "two")] {
                assert_eq!(value_named(name, &both, &none).as_deref(), Some(value), "{name} in the project");
                assert_eq!(value_named(name, &none, &both).as_deref(), Some(value), "{name} in global");
            }
        }
        let (project, global) = (values(&[("adminPW", "project's")]), values(&[("admin_pw", "global's")]));
        assert_eq!(value_named("admin_pw", &project, &global).as_deref(), Some("global's"));
        assert_eq!(value_named("adminPW", &project, &global).as_deref(), Some("project's"));
    }

    #[test]
    fn another_spelling_finds_the_only_one_and_the_projects_first() {
        let (project, global) = (values(&[("dbPassword", "project's"), ("_private", "no")]), values(&[("dbPassword", "global's"), ("app-theme", "no")]));
        assert_eq!(value_named("DB_PASSWORD", &project, &global).as_deref(), Some("project's"));
        assert_eq!(value_named("DB_PASSWORD", &HashMap::new(), &global).as_deref(), Some("global's"));
        for not in ["private", "_private", "app-theme", "other", "", "__"] {
            assert_eq!(value_named(not, &project, &global), None, "{not:?}");
        }
    }
}
