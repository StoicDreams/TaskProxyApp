//! Which variable a name means. A name may be written another way than the variable's own (`API_URL` finds `apiUrl`),
//! but two variables may differ only in that way (`admin_pw` and `adminPW`), so the closest spelling is the one meant.

use serde_json::Value;
use std::collections::HashMap;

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
pub(crate) fn closest<'a, T>(all: impl IntoIterator<Item = (usize, &'a str, T)>, name: &str) -> Option<T> {
    all.into_iter()
        .filter_map(|(scope, key, value)| distance(key, name).map(|far| ((far, scope, key), value)))
        .min_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, value)| value)
}

/// `closest`, of names that may differ only in their case.
pub(crate) fn closest_in_case<'a, T>(all: impl IntoIterator<Item = (usize, &'a str, T)>, name: &str) -> Option<T> {
    closest(all.into_iter().filter(|(_, key, _)| key.eq_ignore_ascii_case(name)), name)
}

/// The text of the open project's or global variable `name` means, the project's first; never the app's own keys.
pub(crate) fn value_named(name: &str, project: &HashMap<String, Value>, global: &HashMap<String, Value>) -> Option<String> {
    let all = [project, global].into_iter().enumerate().flat_map(|(scope, values)| values.iter().map(move |(key, value)| (scope, key.as_str(), value)));
    closest(all.filter(|(_, key, _)| !key.starts_with('_') && !super::secrets::is_app_key(key)), name).and_then(Value::as_str).map(String::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn values(all: &[(&str, &str)]) -> HashMap<String, Value> {
        all.iter().map(|(k, v)| (k.to_string(), json!(v))).collect()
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
