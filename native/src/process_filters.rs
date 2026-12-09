//! Processes' filters, as the web app's Task Manager had them (`wc/task-manager.js`): rules on a process's fields,
//! the ready-made presets, filters saved by name, and the search. Its settings are `app-processes` in app data (read
//! from the Task Manager's `app-task-manager` until saved), in the web one's shape.

use crate::processes::Process;
use serde_json::{Value, json};

const MB: f64 = 1024.0 * 1024.0;

/// What a field holds, which chooses the tests a rule can make on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldKind {
    Text,
    Number,
    Ports,
    Kind,
}

/// The fields a rule can test: its id, label and kind.
pub const FIELDS: &[(&str, &str, FieldKind)] = &[
    ("name", "Name", FieldKind::Text),
    ("command", "Command", FieldKind::Text),
    ("folder", "Folder", FieldKind::Text),
    ("project", "Project", FieldKind::Text),
    ("status", "Status", FieldKind::Text),
    ("pid", "PID", FieldKind::Number),
    ("parent", "Parent PID", FieldKind::Number),
    ("port", "Port", FieldKind::Ports),
    ("cpu", "CPU %", FieldKind::Number),
    ("memory", "Memory (MB)", FieldKind::Number),
    ("age", "Running for (minutes)", FieldKind::Number),
    ("kind", "Kind", FieldKind::Kind),
];

/// The tests each kind of field offers: id and label.
pub fn operators(kind: FieldKind) -> &'static [(&'static str, &'static str)] {
    match kind {
        FieldKind::Text => &[
            ("contains", "contains"),
            ("missing", "does not contain"),
            ("is", "is"),
            ("isnt", "is not"),
            ("starts", "starts with"),
            ("ends", "ends with"),
            ("regex", "matches pattern"),
            ("set", "is set"),
            ("unset", "is not set"),
        ],
        FieldKind::Number => &[
            (">", ">"),
            (">=", "≥"),
            ("<", "<"),
            ("<=", "≤"),
            ("=", "="),
            ("!=", "≠"),
        ],
        FieldKind::Ports => &[
            ("=", "includes"),
            ("!=", "does not include"),
            ("set", "is set"),
            ("unset", "is not set"),
        ],
        FieldKind::Kind => &[("is", "is"), ("isnt", "is not")],
    }
}

/// What a process can be, beyond its numbers: id and label.
pub const KINDS: &[(&str, &str)] = &[
    ("terminal", "Terminal"),
    ("orphan", "Orphaned"),
    ("listening", "Listening"),
    ("taskproxy", "Task Proxy"),
    ("project", "Project"),
];

pub fn field_kind(field: &str) -> Option<FieldKind> {
    FIELDS
        .iter()
        .find(|(id, _, _)| *id == field)
        .map(|(_, _, kind)| *kind)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub field: String,
    pub op: String,
    pub value: String,
}

impl Rule {
    pub fn new(field: &str, op: &str, value: &str) -> Rule {
        Rule {
            field: field.into(),
            op: op.into(),
            value: value.into(),
        }
    }
}

/// Rules, and whether a process must pass all of them or any.
#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub name: String,
    pub any: bool,
    pub rules: Vec<Rule>,
}

/// A ready-made filter: its id, name, what it shows, its rules and its sort (column, largest first).
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub title: &'static str,
    pub rules: &'static [(&'static str, &'static str, &'static str)],
    pub sort: Option<(&'static str, bool)>,
}

/// The web Task Manager's presets, in its order.
pub const PRESETS: &[Preset] = &[
    Preset {
        id: "terminal",
        name: "Terminal",
        title: "Started from a terminal or an editor's terminal, the shells themselves left out",
        rules: &[("kind", "is", "terminal")],
        sort: None,
    },
    Preset {
        id: "orphan",
        name: "Orphaned",
        title: "Kept running after what started it ended",
        rules: &[("kind", "is", "orphan")],
        sort: None,
    },
    Preset {
        id: "listening",
        name: "Listening on a port",
        title: "Servers and anything else waiting for connections",
        rules: &[("kind", "is", "listening")],
        sort: Some(("ports", false)),
    },
    Preset {
        id: "projects",
        name: "In my projects",
        title: "Running in one of your projects' folders",
        rules: &[("kind", "is", "project")],
        sort: Some(("project", false)),
    },
    Preset {
        id: "taskproxy",
        name: "Started by Task Proxy",
        title: "Task Proxy and the scripts it runs",
        rules: &[("kind", "is", "taskproxy")],
        sort: None,
    },
    Preset {
        id: "cpu",
        name: "Busy",
        title: "Using more than 5% of the CPU",
        rules: &[("cpu", ">", "5")],
        sort: Some(("cpu", true)),
    },
    Preset {
        id: "memory",
        name: "Large",
        title: "Using more than 500 MB of memory",
        rules: &[("memory", ">", "500")],
        sort: Some(("memory", true)),
    },
    Preset {
        id: "recent",
        name: "Started recently",
        title: "Started in the last hour",
        rules: &[("age", "<", "60")],
        sort: Some(("age", false)),
    },
    Preset {
        id: "all",
        name: "All my processes",
        title: "Every process you run",
        rules: &[],
        sort: None,
    },
];

impl Preset {
    pub fn filter(&self) -> Filter {
        Filter {
            name: self.name.into(),
            any: false,
            rules: self
                .rules
                .iter()
                .map(|(field, op, value)| Rule::new(field, op, value))
                .collect(),
        }
    }
}

fn has_kind(kind: &str, p: &Process) -> Option<bool> {
    Some(match kind {
        "terminal" => p.terminal,
        "orphan" => p.orphan,
        "listening" => !p.ports.is_empty(),
        "taskproxy" => p.task_proxy,
        "project" => p.project.is_some(),
        _ => return None,
    })
}

#[cfg(test)]
thread_local! {
    /// How many rules' patterns were compiled on this thread, for tests that check it's once a filter, not once a
    /// process.
    pub static PATTERNS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A "matches pattern" rule's pattern, compiled: None for another rule, or a pattern that can't be read.
fn pattern_of(rule: &Rule) -> Option<regex::Regex> {
    if rule.op != "regex" || field_kind(&rule.field) != Some(FieldKind::Text) {
        return None;
    }
    #[cfg(test)]
    PATTERNS_BUILT.with(|n| n.set(n.get() + 1));
    regex::RegexBuilder::new(rule.value.trim()).case_insensitive(true).build().ok()
}

/// Whether a process passes one rule. A rule that can't be read, such as a broken pattern, passes everything.
#[cfg(test)]
pub fn rule_matches(rule: &Rule, p: &Process, now: u64) -> bool {
    rule_matches_with(rule, pattern_of(rule).as_ref(), p, now)
}

/// `rule_matches` with the rule's pattern compiled already (`pattern_of`).
fn rule_matches_with(rule: &Rule, pattern: Option<&regex::Regex>, p: &Process, now: u64) -> bool {
    let Some(kind) = field_kind(&rule.field) else {
        return true;
    };
    let wanted = rule.value.trim();
    match kind {
        FieldKind::Kind => {
            let has = has_kind(wanted, p).unwrap_or(true);
            if rule.op == "isnt" { !has } else { has }
        }
        FieldKind::Ports => match rule.op.as_str() {
            "set" => !p.ports.is_empty(),
            "unset" => p.ports.is_empty(),
            op => match wanted.parse::<u16>() {
                Ok(port) if op == "!=" => !p.ports.contains(&port),
                Ok(port) => p.ports.contains(&port),
                Err(_) => true,
            },
        },
        FieldKind::Number => {
            let value = match rule.field.as_str() {
                "pid" => Some(p.pid as f64),
                "parent" => p.parent.map(|pid| pid as f64),
                "cpu" => Some(p.cpu),
                "memory" => Some(p.memory as f64 / MB),
                _ => Some(now.saturating_sub(p.started) as f64 / 60.0),
            };
            let Ok(number) = wanted.parse::<f64>() else {
                return true;
            };
            let Some(value) = value else {
                return rule.op == "!=";
            };
            match rule.op.as_str() {
                ">" => value > number,
                ">=" => value >= number,
                "<" => value < number,
                "<=" => value <= number,
                "!=" => (value - number).abs() > 1e-9,
                _ => (value - number).abs() < 1e-9,
            }
        }
        FieldKind::Text => {
            let value = match rule.field.as_str() {
                "name" => p.name.as_str(),
                "command" => p.command.as_str(),
                "folder" => p.folder.as_str(),
                "project" => p.project.as_deref().unwrap_or(""),
                _ => p.status.as_str(),
            };
            let text = value.to_lowercase();
            let needle = wanted.to_lowercase();
            match rule.op.as_str() {
                "set" => !text.is_empty(),
                "unset" => text.is_empty(),
                "regex" => pattern.is_none_or(|pattern| pattern.is_match(value)),
                "is" => text == needle,
                "isnt" => text != needle,
                "starts" => text.starts_with(&needle),
                "ends" => text.ends_with(&needle),
                "missing" => needle.is_empty() || !text.contains(&needle),
                _ => text.contains(&needle),
            }
        }
    }
}

#[cfg(test)]
pub fn filter_matches(filter: &Filter, p: &Process, now: u64) -> bool {
    Matcher::new(filter).matches(p, now)
}

/// A filter ready to test many processes: its patterns compiled once, not once for each process.
pub struct Matcher<'a> {
    filter: &'a Filter,
    patterns: Vec<Option<regex::Regex>>,
}

impl<'a> Matcher<'a> {
    pub fn new(filter: &'a Filter) -> Matcher<'a> {
        Matcher { filter, patterns: filter.rules.iter().map(pattern_of).collect() }
    }

    pub fn matches(&self, p: &Process, now: u64) -> bool {
        if self.filter.rules.is_empty() {
            return true;
        }
        let mut each = self.filter.rules.iter().zip(&self.patterns).map(|(rule, pattern)| rule_matches_with(rule, pattern.as_ref(), p, now));
        if self.filter.any { each.any(|yes| yes) } else { each.all(|yes| yes) }
    }
}

/// Every word of the search is in the name, command, folder, project, pid, or a port.
pub fn search_matches(search: &str, p: &Process) -> bool {
    let ports: Vec<String> = p.ports.iter().map(u16::to_string).collect();
    let text = format!(
        "{} {} {} {} {} {}",
        p.name,
        p.command,
        p.folder,
        p.project.as_deref().unwrap_or(""),
        p.pid,
        ports.join(" ")
    )
    .to_lowercase();
    search
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

/// Processes' choices, as `app-processes` keeps them.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// A preset's id, `saved:<name>`, or `custom`.
    pub filter: String,
    pub pace: u64,
    /// The column sorted by and whether largest first, when chosen over the filter's own.
    pub sort: Option<(String, bool)>,
    pub tree: bool,
    pub guide: bool,
    pub custom: Filter,
    pub saved: Vec<Filter>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings::read(&Value::Null)
    }
}

fn read_filter(value: &Value) -> Option<Filter> {
    let rules = value["rules"]
        .as_array()
        .map(|rules| {
            rules
                .iter()
                .filter(|rule| field_kind(rule["field"].as_str().unwrap_or_default()).is_some())
                .map(|rule| Rule {
                    field: rule["field"].as_str().unwrap_or_default().into(),
                    op: rule["op"].as_str().unwrap_or_default().into(),
                    value: match &rule["value"] {
                        Value::String(text) => text.clone(),
                        Value::Null => String::new(),
                        other => other.to_string(),
                    },
                })
                .collect()
        })
        .unwrap_or_default();
    value.is_object().then(|| Filter {
        name: value["name"].as_str().unwrap_or_default().into(),
        any: value["match"].as_str() == Some("any"),
        rules,
    })
}

fn write_filter(filter: &Filter, named: bool) -> Value {
    let mut value = json!({
        "match": if filter.any { "any" } else { "all" },
        "rules": filter.rules.iter().map(|rule| json!({ "field": rule.field, "op": rule.op, "value": rule.value })).collect::<Vec<_>>(),
    });
    if named {
        value["name"] = json!(filter.name);
    }
    value
}

impl Settings {
    /// The settings `app-processes` holds, with defaults for what it doesn't, as the web one reads them.
    pub fn read(value: &Value) -> Settings {
        let paces = crate::processes::PACES;
        Settings {
            filter: value["filter"].as_str().unwrap_or("terminal").into(),
            pace: value["pace"]
                .as_u64()
                .filter(|pace| paces.iter().any(|(ms, _)| ms == pace))
                .unwrap_or(2000),
            sort: value["sort"]["key"].as_str().map(|key| {
                (
                    key.to_string(),
                    value["sort"]["desc"].as_bool().unwrap_or(false),
                )
            }),
            tree: value["tree"].as_bool() != Some(false),
            guide: value["guide"].as_bool() != Some(false),
            custom: read_filter(&value["custom"]).unwrap_or(Filter {
                name: String::new(),
                any: false,
                rules: Vec::new(),
            }),
            saved: value["saved"]
                .as_array()
                .map(|saved| {
                    saved
                        .iter()
                        .filter_map(read_filter)
                        .filter(|filter| !filter.name.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    pub fn write(&self) -> Value {
        json!({
            "filter": self.filter,
            "pace": self.pace,
            "sort": self.sort.as_ref().map(|(key, desc)| json!({ "key": key, "desc": desc })),
            "tree": self.tree,
            "guide": self.guide,
            "custom": write_filter(&self.custom, false),
            "saved": self.saved.iter().map(|filter| write_filter(filter, true)).collect::<Vec<_>>(),
        })
    }

    /// The preset chosen, if the filter is one.
    pub fn preset(&self) -> Option<&'static Preset> {
        PRESETS.iter().find(|preset| preset.id == self.filter)
    }

    /// The filter in use: a preset's, a saved one, or the custom one being edited.
    pub fn current(&self) -> Filter {
        if let Some(preset) = self.preset() {
            return preset.filter();
        }
        if let Some(name) = self.filter.strip_prefix("saved:")
            && let Some(saved) = self.saved.iter().find(|filter| filter.name == name)
        {
            return saved.clone();
        }
        Filter {
            name: String::from("Custom"),
            ..self.custom.clone()
        }
    }

    /// The filter rules are edited in: a saved one chosen, or the custom one. None for a preset.
    pub fn edited(&mut self) -> Option<&mut Filter> {
        if self.preset().is_some() {
            return None;
        }
        if let Some(name) = self.filter.strip_prefix("saved:").map(String::from)
            && let Some(at) = self.saved.iter().position(|filter| filter.name == name)
        {
            return Some(&mut self.saved[at]);
        }
        Some(&mut self.custom)
    }

    /// The sort in use: the one chosen, or the filter's own, or by name.
    pub fn sort(&self) -> (String, bool) {
        self.sort
            .clone()
            .or_else(|| {
                self.preset()
                    .and_then(|preset| preset.sort)
                    .map(|(key, desc)| (key.to_string(), desc))
            })
            .unwrap_or((String::from("name"), false))
    }

    /// Saves the filter being edited by `name`, replacing one saved by that name, and chooses it.
    pub fn save_as(&mut self, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err(String::from("Give the filter a name to save it."));
        }
        let mut copy = self.current();
        copy.name = name.into();
        match self.saved.iter().position(|filter| filter.name == name) {
            Some(at) => self.saved[at] = copy,
            None => self.saved.push(copy),
        }
        self.filter = format!("saved:{name}");
        Ok(())
    }

    /// Starts a custom filter from the one in use, as Copy does with a preset.
    pub fn copy_to_custom(&mut self) {
        let current = self.current();
        self.custom = Filter {
            name: String::new(),
            ..current
        };
        self.filter = String::from("custom");
    }

    /// Deletes the saved filter chosen, and goes back to the custom one.
    pub fn delete_saved(&mut self) {
        if let Some(name) = self.filter.strip_prefix("saved:").map(String::from) {
            self.saved.retain(|filter| filter.name != name);
            self.filter = String::from("custom");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(more: impl FnOnce(&mut Process)) -> Process {
        let mut process = Process {
            pid: 42,
            parent: Some(1),
            name: "Vite".into(),
            command: "node vite --port 5173".into(),
            folder: "/home/me/web".into(),
            status: "Run".into(),
            started: 0,
            cpu: 12.5,
            memory: 300 * 1024 * 1024,
            ports: vec![5173],
            ..Process::default()
        };
        more(&mut process);
        process
    }

    /// A pattern rule was compiled again for every process, each time the rows were worked out.
    #[test]
    fn a_filters_pattern_is_compiled_once_for_every_process() {
        let settings = Settings::read(&json!({ "filter": "custom", "tree": false, "custom": { "match": "all", "rules": [{ "field": "command", "op": "regex", "value": r"--port \d+" }, { "field": "name", "op": "contains", "value": "v" }] } }));
        let processes: Vec<Process> = (0..5).map(|pid| p(|p| p.pid = pid)).collect();
        let before = PATTERNS_BUILT.with(std::cell::Cell::get);
        assert_eq!(crate::processes::rows(&processes, &settings, "", 0).len(), 5);
        assert_eq!(PATTERNS_BUILT.with(std::cell::Cell::get) - before, 1);
    }

    #[test]
    fn text_rules_test_as_the_web_ones_do_whatever_the_case() {
        let vite = p(|_| {});
        let yes = |field: &str, op: &str, value: &str| {
            rule_matches(&Rule::new(field, op, value), &vite, 0)
        };
        assert!(yes("name", "contains", "vit"));
        assert!(!yes("name", "missing", "vit"));
        assert!(yes("name", "is", "vite"));
        assert!(yes("command", "starts", "NODE"));
        assert!(yes("folder", "ends", "/web"));
        assert!(yes("command", "regex", r"--port \d+"));
        // A pattern that can't be read passes, rather than hiding everything.
        assert!(yes("command", "regex", "("));
        assert!(yes("project", "unset", ""));
        assert!(!yes("project", "set", ""));
    }

    #[test]
    fn number_port_and_kind_rules_test_as_the_web_ones_do() {
        let vite = p(|p| p.terminal = true);
        let yes = |field: &str, op: &str, value: &str, now: u64| {
            rule_matches(&Rule::new(field, op, value), &vite, now)
        };
        assert!(yes("cpu", ">", "5", 0));
        assert!(yes("memory", "<", "500", 0));
        assert!(yes("age", ">=", "2", 120));
        assert!(yes("pid", "=", "42", 0));
        assert!(yes("pid", "!=", "7", 0));
        // A number that can't be read passes.
        assert!(yes("cpu", ">", "lots", 0));
        assert!(yes("port", "=", "5173", 0));
        assert!(!yes("port", "!=", "5173", 0));
        assert!(yes("port", "set", "", 0));
        assert!(yes("kind", "is", "terminal", 0));
        assert!(yes("kind", "isnt", "orphan", 0));
        assert!(yes("kind", "is", "listening", 0));
        // A process with no parent: only "is not" passes.
        let root = p(|p| p.parent = None);
        assert!(rule_matches(&Rule::new("parent", "!=", "1"), &root, 0));
        assert!(!rule_matches(&Rule::new("parent", "=", "1"), &root, 0));
    }

    #[test]
    fn a_filter_needs_all_its_rules_or_any_and_the_search_every_word() {
        let vite = p(|_| {});
        let filter = |any| Filter {
            name: String::new(),
            any,
            rules: vec![Rule::new("name", "is", "vite"), Rule::new("cpu", ">", "50")],
        };
        assert!(!filter_matches(&filter(false), &vite, 0));
        assert!(filter_matches(&filter(true), &vite, 0));
        assert!(filter_matches(
            &Filter {
                name: String::new(),
                any: false,
                rules: vec![]
            },
            &vite,
            0
        ));
        assert!(search_matches("vite 5173", &vite));
        assert!(search_matches("WEB 42", &vite));
        assert!(!search_matches("vite cargo", &vite));
    }

    #[test]
    fn settings_read_and_write_the_web_ones_shape_with_its_defaults() {
        let settings = Settings::read(&Value::Null);
        assert_eq!(
            (
                settings.filter.as_str(),
                settings.pace,
                settings.tree,
                settings.guide
            ),
            ("terminal", 2000, true, true)
        );
        let saved = json!({
            "filter": "saved:Dev servers", "pace": 5000, "sort": { "key": "cpu", "desc": true }, "tree": false, "guide": false,
            "custom": { "match": "any", "rules": [{ "field": "name", "op": "contains", "value": "x" }, { "field": "nonsense", "op": "is", "value": "" }] },
            "saved": [{ "name": "Dev servers", "match": "all", "rules": [{ "field": "port", "op": "=", "value": "5173" }] }, { "match": "all", "rules": [] }],
        });
        let settings = Settings::read(&saved);
        assert_eq!(settings.pace, 5000);
        assert_eq!(settings.sort, Some((String::from("cpu"), true)));
        assert!(!settings.tree && !settings.guide && settings.custom.any);
        // A rule on a field the app doesn't know, and a saved filter with no name, are left out.
        assert_eq!(settings.custom.rules.len(), 1);
        assert_eq!(settings.saved.len(), 1);
        assert_eq!(
            settings.current().rules,
            vec![Rule::new("port", "=", "5173")]
        );
        assert_eq!(Settings::read(&settings.write()), settings);
        // A pace the web one doesn't offer is its default.
        assert_eq!(Settings::read(&json!({ "pace": 1234 })).pace, 2000);
    }

    #[test]
    fn filters_are_copied_from_presets_saved_by_name_and_deleted() {
        let mut settings = Settings::default();
        assert!(
            settings.edited().is_none(),
            "a preset's rules aren't edited"
        );
        assert_eq!(settings.sort(), (String::from("name"), false));
        settings.filter = String::from("cpu");
        assert_eq!(settings.sort(), (String::from("cpu"), true));
        settings.copy_to_custom();
        assert_eq!(settings.filter, "custom");
        assert_eq!(settings.current().rules, vec![Rule::new("cpu", ">", "5")]);
        settings
            .edited()
            .unwrap()
            .rules
            .push(Rule::new("name", "contains", "node"));
        assert!(settings.save_as("  ").is_err());
        settings.save_as("Busy node").unwrap();
        assert_eq!(settings.filter, "saved:Busy node");
        assert_eq!(settings.current().rules.len(), 2);
        settings.edited().unwrap().any = true;
        assert!(
            settings.saved[0].any,
            "a saved filter chosen is edited in place"
        );
        settings.delete_saved();
        assert!(settings.saved.is_empty());
        assert_eq!(settings.filter, "custom");
    }
}
