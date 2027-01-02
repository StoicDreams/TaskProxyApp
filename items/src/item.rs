//! An item and its file: front matter, then a `## Field` section per field that has content.
//!
//! ```text
//! ---
//! id: "k3j9x2abqe"
//! type: "problem"
//! name: "Remote Connections account"
//! tags:
//!   - "status:concept"
//!   - "bug"
//! order: "V"
//! created: "2026-12-08T10:00:00Z"
//! updated: "2026-12-08T10:00:00Z"
//! ---
//!
//! ## Summary
//!
//! Markdown, as is.
//!
//! ## Who
//!
//! ...
//! ```
//!
//! Strings are written as JSON strings, which YAML reads too; a plain or single-quoted YAML string is read as well.
//! Front matter keys this crate doesn't know are kept as written, after the known ones. A section ends only at the next
//! `## ` line naming one of the kind's fields, so a field's own `##` headings stay in it; a line inside a field that
//! would read as such a heading is written with a `\` before it (and read back without), so round trips are exact.

use crate::Kind;
use crate::tags::{Status, is_quick_tag, normalize_tag, own_tag};

/// One Problem, Solution, Task or Story.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// Normalized tags (see [`crate::normalize_tag`]), without the item's own tag, which comes from its kind and name.
    pub tags: Vec<String>,
    /// Its sort key among the others (see [`crate::key_between`]); lower comes first.
    pub order: String,
    /// RFC 3339 times, given by whoever makes or changes the item.
    pub created: String,
    pub updated: String,
    /// Field name (as the kind spells it) and its markdown, only fields with content, in the kind's order.
    pub fields: Vec<(String, String)>,
    /// Front matter keys this crate doesn't know: the key and everything after its `:`, kept as written.
    pub extra: Vec<(String, String)>,
    /// Text before the first field's section, kept as written (an agent's note, or anything not under a field).
    pub preamble: String,
}

/// Why a file couldn't be read as an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

impl Item {
    /// A new item with no tags, fields or times, ordered in the middle.
    pub fn new(id: impl Into<String>, kind: Kind, name: impl Into<String>) -> Item {
        Item {
            id: id.into(),
            kind,
            name: name.into(),
            tags: Vec::new(),
            order: crate::key_between(None, None),
            created: String::new(),
            updated: String::new(),
            fields: Vec::new(),
            extra: Vec::new(),
            preamble: String::new(),
        }
    }

    /// The tag this item is known by, from its kind and name: `problem:remote-connections-account`.
    pub fn own_tag(&self) -> String {
        own_tag(self.kind, &self.name)
    }

    /// The file this item is kept in: `problem-k3j9x2abqe.md`.
    pub fn file_name(&self) -> String {
        file_name(self.kind, &self.id)
    }

    /// Whether the item carries `tag` (normalized first), or it's the item's own tag.
    pub fn has_tag(&self, tag: &str) -> bool {
        let tag = normalize_tag(tag);
        !tag.is_empty() && (self.tags.contains(&tag) || self.own_tag() == tag)
    }

    /// Adds a tag (normalized). A status tag replaces any other status tag. Returns whether anything changed.
    pub fn add_tag(&mut self, tag: &str) -> bool {
        let tag = normalize_tag(tag);
        if tag.is_empty() || tag == self.own_tag() || self.tags.contains(&tag) {
            return false;
        }
        if Status::from_tag(&tag).is_some() {
            self.tags.retain(|t| Status::from_tag(t).is_none());
        }
        self.tags.push(tag);
        true
    }

    /// Removes a tag (normalized). Returns whether it was there.
    pub fn remove_tag(&mut self, tag: &str) -> bool {
        let tag = normalize_tag(tag);
        let before = self.tags.len();
        self.tags.retain(|t| *t != tag);
        self.tags.len() != before
    }

    /// Adds the tag when missing, else removes it, as a chip's click does.
    pub fn toggle_tag(&mut self, tag: &str) {
        if !self.remove_tag(tag) {
            self.add_tag(tag);
        }
    }

    /// The item's status, from its status tag.
    pub fn status(&self) -> Option<Status> {
        self.tags.iter().find_map(|t| Status::from_tag(t))
    }

    /// Sets the status, removing any other status tag; `None` removes it.
    pub fn set_status(&mut self, status: Option<Status>) {
        self.tags.retain(|t| Status::from_tag(t).is_none());
        if let Some(s) = status {
            self.tags.push(s.tag());
        }
    }

    /// The quick tags (plain words) the item carries.
    pub fn quick_tags(&self) -> impl Iterator<Item = &str> {
        self.tags.iter().map(String::as_str).filter(|t| is_quick_tag(t))
    }

    /// A field's markdown, if it has content.
    pub fn field(&self, name: &str) -> Option<&str> {
        let name = self.kind.field_named(name).unwrap_or(name);
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// The id of the problem a story tells of, which publishing keeps with it.
    pub fn story_problem(&self) -> Option<String> {
        let (_, raw) = self.extra.iter().find(|(key, _)| self.kind == Kind::Story && key == "problem")?;
        serde_json::from_str(raw.trim()).ok()
    }

    /// Keeps the id of the problem a story tells of with it.
    pub fn set_story_problem(&mut self, id: &str) {
        self.extra.retain(|(key, _)| key != "problem");
        self.extra.push((String::from("problem"), format!(" {}", serde_json::to_string(id).expect("a string"))));
    }

    /// Sets a field's markdown. Blank lines at its start and space at its end are dropped, and a field left empty is
    /// removed. Fields are kept in the kind's order. Returns false (changing nothing) for a name the kind doesn't have.
    pub fn set_field(&mut self, name: &str, markdown: &str) -> bool {
        let Some(name) = self.kind.field_named(name) else {
            return false;
        };
        let value = tidy(markdown);
        self.fields.retain(|(n, _)| n != name);
        if !value.is_empty() {
            self.fields.push((name.to_string(), value));
            let kind = self.kind;
            let rank = |n: &str| kind.fields().iter().position(|f| f.name == n).unwrap_or(usize::MAX);
            self.fields.sort_by_key(|(n, _)| rank(n));
        }
        true
    }

    /// The item's file.
    pub fn to_markdown(&self) -> String {
        let mut out = String::from("---\n");
        line(&mut out, "id", &self.id);
        line(&mut out, "type", self.kind.name());
        line(&mut out, "name", &self.name);
        if self.tags.is_empty() {
            out.push_str("tags: []\n");
        } else {
            out.push_str("tags:\n");
            for tag in &self.tags {
                out.push_str("  - ");
                out.push_str(&quote(tag));
                out.push('\n');
            }
        }
        line(&mut out, "order", &self.order);
        line(&mut out, "created", &self.created);
        line(&mut out, "updated", &self.updated);
        for (key, raw) in &self.extra {
            out.push_str(key);
            out.push(':');
            out.push_str(raw);
            out.push('\n');
        }
        out.push_str("---\n");
        let mut blocks = Vec::new();
        let preamble = tidy(&self.preamble);
        if !preamble.is_empty() {
            blocks.push(escape(self.kind, &preamble));
        }
        for (name, value) in &self.fields {
            let value = tidy(value);
            if value.is_empty() {
                continue;
            }
            blocks.push(format!("## {name}\n\n{}", escape(self.kind, &value)));
        }
        if !blocks.is_empty() {
            out.push('\n');
            out.push_str(&blocks.join("\n\n"));
            out.push('\n');
        }
        out
    }

    /// Reads an item's file. `file_name`, when given, supplies the id and kind a file leaves out.
    pub fn parse(text: &str, file_name: Option<&str>) -> Result<Item, ParseError> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text).replace("\r\n", "\n");
        let rest = text
            .strip_prefix("---\n")
            .ok_or_else(|| ParseError("no front matter".into()))?;
        let (front, body) = match rest.find("\n---\n") {
            Some(at) => (&rest[..at], &rest[at + 5..]),
            None => match rest.strip_suffix("\n---") {
                Some(front) => (front, ""),
                None if rest.starts_with("---\n") => ("", &rest[4..]),
                None => return Err(ParseError("the front matter doesn't end".into())),
            },
        };
        let from_file = file_name.and_then(split_file_name);
        let mut id = None;
        let mut kind = None;
        let mut item = Item::new("", Kind::Task, "");
        item.order = String::new();
        for (key, raw) in entries(front) {
            match key.as_str() {
                "id" => id = Some(scalar(&raw)),
                "type" => {
                    let name = scalar(&raw);
                    kind = Some(Kind::from_name(&name).ok_or_else(|| ParseError(format!("unknown type {name:?}")))?);
                }
                "name" => item.name = scalar(&raw),
                "tags" => {
                    item.tags.clear();
                    for tag in list(&raw) {
                        let tag = normalize_tag(&tag);
                        if !tag.is_empty() && !item.tags.contains(&tag) {
                            item.tags.push(tag);
                        }
                    }
                }
                "order" => item.order = scalar(&raw),
                "created" => item.created = scalar(&raw),
                "updated" => item.updated = scalar(&raw),
                _ => item.extra.push((key, raw)),
            }
        }
        item.kind = kind
            .or(from_file.as_ref().map(|(k, _)| *k))
            .ok_or_else(|| ParseError("no type".into()))?;
        item.id = id
            .filter(|id| !id.is_empty())
            .or(from_file.map(|(_, id)| id))
            .ok_or_else(|| ParseError("no id".into()))?;
        if !crate::id::is_valid_id(&item.id) {
            return Err(ParseError(format!("the id {:?} can't be part of a file name", item.id)));
        }
        let own = item.own_tag();
        item.tags.retain(|t| *t != own);
        read_body(&mut item, body);
        Ok(item)
    }
}

/// The file name of an item of this kind and id.
pub fn file_name(kind: Kind, id: &str) -> String {
    format!("{}-{id}.md", kind.name())
}

/// The kind and id an item's file name says, if it's an item's file name.
pub fn split_file_name(name: &str) -> Option<(Kind, String)> {
    let stem = name.strip_suffix(".md")?;
    let (kind, id) = stem.split_once('-')?;
    let kind = Kind::from_name(kind).filter(|k| k.name() == kind || kind == crate::kind::LEGACY_FEATURE)?;
    crate::id::is_valid_id(id).then(|| (kind, id.to_string()))
}

/// Markdown without blank lines at its start or space at its end.
pub(crate) fn tidy(text: &str) -> String {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        if !line.trim().is_empty() {
            break;
        }
        start += line.len();
    }
    text[start..].trim_end().to_string()
}

fn line(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push_str(": ");
    out.push_str(&quote(value));
    out.push('\n');
}

fn quote(value: &str) -> String {
    serde_json::to_string(value).expect("a string")
}

/// The front matter's entries: a key at the start of a line, and everything after its `:` (with any indented or `-`
/// lines after it) as written.
fn entries(front: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in front.split('\n') {
        let continues = line.starts_with([' ', '\t', '-']) || line.trim().is_empty() || line.starts_with('#');
        match line.split_once(':') {
            Some((key, rest)) if !continues && !key.contains(' ') => out.push((key.to_string(), rest.to_string())),
            // Text before any key isn't YAML anyone could have meant, so it's left out.
            _ => {
                if let Some((_, raw)) = out.last_mut() {
                    raw.push('\n');
                    raw.push_str(line);
                }
            }
        }
    }
    out
}

/// A string value: a JSON (YAML double-quoted) string, a YAML single-quoted one, or plain text.
fn scalar(raw: &str) -> String {
    let raw = raw.trim();
    if raw.starts_with('"') {
        if let Ok(s) = serde_json::from_str::<String>(raw) {
            return s;
        }
    } else if let Some(inner) = raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        return inner.replace("''", "'");
    }
    raw.to_string()
}

/// A list: `[...]` on one line, or `- value` lines.
fn list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    if trimmed.starts_with('[') {
        if let Ok(v) = serde_json::from_str::<Vec<String>>(trimmed) {
            return v;
        }
        let inner = trimmed.trim_start_matches('[').trim_end_matches(']');
        return inner.split(',').map(scalar).filter(|s| !s.is_empty()).collect();
    }
    raw.lines()
        .filter_map(|l| l.trim().strip_prefix('-'))
        .map(scalar)
        .filter(|s| !s.is_empty())
        .collect()
}

/// The field a line is the heading of, if it's `## Field` for one of the kind's fields.
fn heading(kind: Kind, line: &str) -> Option<&'static str> {
    kind.field_named(line.trim_end().strip_prefix("## ")?)
}

/// A line that would read as a heading after `levels` backslashes: `\\## Summary` has 2.
fn escaped_heading(kind: Kind, line: &str) -> Option<usize> {
    let rest = line.trim_start_matches('\\');
    let levels = line.len() - rest.len();
    heading(kind, rest).map(|_| levels)
}

fn escape(kind: Kind, text: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| {
            if escaped_heading(kind, l).is_some() {
                format!("\\{l}")
            } else {
                l.to_string()
            }
        })
        .collect();
    lines.join("\n")
}

fn unescape(kind: Kind, text: &str) -> String {
    let lines: Vec<&str> = text
        .split('\n')
        .map(|l| match escaped_heading(kind, l) {
            Some(n) if n > 0 => &l[1..],
            _ => l,
        })
        .collect();
    lines.join("\n")
}

fn read_body(item: &mut Item, body: &str) {
    let kind = item.kind;
    let mut current: Option<&'static str> = None;
    let mut text = String::new();
    let finish = |item: &mut Item, name: Option<&'static str>, text: &str| {
        let value = tidy(&unescape(kind, text));
        match name {
            None => item.preamble = value,
            Some(name) if !value.is_empty() => item.fields.push((name.to_string(), value)),
            Some(_) => {}
        }
    };
    for line in body.split('\n') {
        if let Some(name) = heading(kind, line) {
            finish(item, current, &text);
            current = Some(name);
            text.clear();
        } else {
            text.push_str(line);
            text.push('\n');
        }
    }
    finish(item, current, &text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Item {
        let mut item = Item::new("k3j9x2abqe", Kind::Problem, "Remote Connections account: \"quoted\"");
        item.add_tag("Status:Concept");
        item.add_tag("BUG");
        item.add_tag("problem:Remote Connections");
        item.created = "2026-12-08T10:00:00Z".into();
        item.updated = "2026-12-08T11:30:00+02:00".into();
        item.set_field("how", "1. Sign in\n2. Connect\n\n```sh\n## Summary\n```");
        item.set_field(
            "Summary",
            "\n\nThe account shows twice.\n\n## Its own heading\n\nMore text.\n\\## Who\n\n### Deeper\n",
        );
        item.set_field("Who", "Anyone signed in on two computers.");
        item.set_field("Why", "   \n");
        assert!(!item.set_field("Investigation", "Not a problem's field."));
        item.extra.push(("estimate".into(), " 3".into()));
        item.extra.push(("links".into(), "\n  - \"a\"\n  - \"b\"".into()));
        item.preamble = "A note an agent left.".into();
        item
    }

    #[test]
    fn an_item_round_trips_exactly() {
        let item = sample();
        let text = item.to_markdown();
        let read = Item::parse(&text, Some(&item.file_name())).unwrap();
        assert_eq!(read, item);
        assert_eq!(read.to_markdown(), text);
        // Fields in the kind's order, empty ones left out, a field's own `##` heading kept inside it.
        let names: Vec<&str> = read.fields.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Summary", "Who", "How"]);
        assert!(
            read.field("summary")
                .unwrap()
                .contains("## Its own heading\n\nMore text.\n\\## Who")
        );
        assert!(read.field("How").unwrap().ends_with("```sh\n## Summary\n```"));
        assert!(text.contains("\\## Summary\n```"), "{text}");
    }

    #[test]
    fn the_file_reads_as_documented() {
        let item = sample();
        let text = item.to_markdown();
        assert!(text.starts_with(
            "---\nid: \"k3j9x2abqe\"\ntype: \"problem\"\nname: \"Remote Connections account: \\\"quoted\\\"\"\ntags:\n  - \"status:concept\"\n  - \"bug\"\n  - \"problem:remote-connections\"\norder: \"V\"\ncreated: \"2026-12-08T10:00:00Z\"\nupdated: \"2026-12-08T11:30:00+02:00\"\nestimate: 3\nlinks:\n  - \"a\"\n  - \"b\"\n---\n\nA note an agent left.\n\n## Summary\n\nThe account shows twice.\n"
        ), "{text}");
        assert!(text.ends_with("```\n"));
        let empty = Item::new("x1", Kind::Task, "Nothing yet");
        assert_eq!(
            empty.to_markdown(),
            "---\nid: \"x1\"\ntype: \"task\"\nname: \"Nothing yet\"\ntags: []\norder: \"V\"\ncreated: \"\"\nupdated: \"\"\n---\n"
        );
        assert_eq!(Item::parse(&empty.to_markdown(), None).unwrap(), empty);
    }

    #[test]
    fn a_file_written_by_hand_is_read() {
        let text = "---\r\ntype: solution\r\nname: 'It''s fixed'\r\ntags: [\"Status:Done\", problem:Remote Account]\r\norder: a\r\n---\r\n## summary\r\nDone.\r\n## Testing\r\n\r\n- a test\r\n";
        let item = Item::parse(text, Some("solution-abc12.md")).unwrap();
        assert_eq!(item.id, "abc12");
        assert_eq!(item.kind, Kind::Solution);
        assert_eq!(item.name, "It's fixed");
        assert_eq!(item.tags, ["status:done", "problem:remote-account"]);
        assert_eq!(item.field("Summary"), Some("Done."));
        assert_eq!(item.field("Testing"), Some("- a test"));
        assert_eq!(item.status(), Some(Status::Done));
    }

    #[test]
    fn files_that_arent_items_are_refused() {
        assert!(Item::parse("no front matter", Some("task-a.md")).is_err());
        assert!(Item::parse("---\nname: \"x\"\n", Some("task-a.md")).is_err());
        assert!(Item::parse("---\ntype: \"project\"\nid: \"a\"\n---\n", None).is_err());
        assert!(Item::parse("---\ntype: \"task\"\n---\n", None).is_err());
        assert!(Item::parse("---\ntype: \"task\"\nid: \"../a\"\n---\n", None).is_err());
        assert!(Item::parse("---\nname: \"x\"\n---\n", Some("task-a.md")).is_ok());
    }

    #[test]
    fn file_names_say_kind_and_id() {
        assert_eq!(split_file_name("problem-k3j9.md"), Some((Kind::Problem, "k3j9".into())));
        assert_eq!(split_file_name("Problem-k3j9.md"), None);
        assert_eq!(split_file_name("quick-tags.json"), None);
        assert_eq!(split_file_name("note-a.md"), None);
        // (A feature's file from before there were none is read as a problem)
        assert_eq!(split_file_name("feature-k3j9.md"), Some((Kind::Problem, "k3j9".into())));
        assert_eq!(file_name(Kind::Story, "a1"), "story-a1.md");
    }

    #[test]
    fn a_status_tag_replaces_another() {
        let mut item = Item::new("a", Kind::Solution, "Fix");
        item.add_tag("status:planned");
        item.add_tag("bug");
        assert!(item.add_tag("Status:In Progress"));
        assert_eq!(item.tags, ["bug", "status:in-progress"]);
        item.set_status(Some(Status::InReview));
        assert_eq!(item.status(), Some(Status::InReview));
        assert_eq!(item.tags.iter().filter(|t| Status::from_tag(t).is_some()).count(), 1);
        item.set_status(None);
        assert_eq!(item.tags, ["bug"]);
    }

    #[test]
    fn tags_are_kept_once_and_the_own_tag_is_never_stored() {
        let mut item = Item::new("a", Kind::Problem, "Slow start");
        assert!(item.add_tag("Bug"));
        assert!(!item.add_tag("bug"));
        assert!(!item.add_tag("problem:Slow Start"));
        assert!(item.has_tag("PROBLEM:slow-start") && item.has_tag("bug") && !item.has_tag("blocked"));
        item.toggle_tag("blocked");
        item.toggle_tag("bug");
        assert_eq!(item.quick_tags().collect::<Vec<_>>(), ["blocked"]);
    }
}
