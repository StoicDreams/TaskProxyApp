//! Tags, as Task Story uses them in place of states: an item's own tag, link tags, status tags and quick tags.
//!
//! Every tag is a lowercase slug, `prefix:rest` or a plain word. Tags are compared after [`normalize_tag`], so `Bug`,
//! `bug` and ` BUG ` are one tag, and `Status:In Progress` is `status:in-progress`.

/// The prefixes a link tag can have: an item links to another only by carrying that item's own tag (or a person's).
pub const LINK_PREFIXES: [&str; 3] = ["problem", "solution", "person"];

/// The quick tags a project or the computer starts with, until its own set is saved.
pub const DEFAULT_QUICK_TAGS: [&str; 2] = ["bug", "blocked"];

/// Where an item is in its life. An item carries at most one status tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Status {
    Concept,
    Planned,
    InProgress,
    QaReady,
    InReview,
    Done,
    Cancelled,
}

impl Status {
    /// Every status, in the order the dashboard shows their toggles.
    pub const ALL: [Status; 7] = [
        Status::Concept,
        Status::Planned,
        Status::InProgress,
        Status::QaReady,
        Status::InReview,
        Status::Done,
        Status::Cancelled,
    ];

    /// The name shown to people.
    pub fn label(self) -> &'static str {
        match self {
            Status::Concept => "Concept",
            Status::Planned => "Planned",
            Status::InProgress => "In Progress",
            Status::QaReady => "QA Ready",
            Status::InReview => "In Review",
            Status::Done => "Done",
            Status::Cancelled => "Cancelled",
        }
    }

    /// The tag written in files: `status:in-progress`.
    pub fn tag(self) -> String {
        format!("status:{}", slug(self.label()))
    }

    /// The status a tag names, if it's a status tag.
    pub fn from_tag(tag: &str) -> Option<Status> {
        let tag = normalize_tag(tag);
        Status::ALL.into_iter().find(|s| s.tag() == tag)
    }
}

/// `text` as a slug: lowercase letters and digits, everything else one `-`, none at either end.
pub fn slug(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut dash = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.extend(c.to_lowercase());
        } else {
            dash = true;
        }
    }
    out
}

/// A tag as it's kept: a slug, or a slugged prefix and a slugged rest joined by `:`. Empty when nothing is left.
pub fn normalize_tag(tag: &str) -> String {
    match tag.split_once(':') {
        Some((prefix, rest)) => {
            let (mut prefix, rest) = (slug(prefix), slug(rest));
            if prefix == crate::kind::LEGACY_FEATURE {
                // (Features are problems now)
                prefix = String::from("problem");
            }
            match (prefix.is_empty(), rest.is_empty()) {
                (false, false) => format!("{prefix}:{rest}"),
                (true, _) => rest,
                (false, true) => prefix,
            }
        }
        None => slug(tag),
    }
}

/// The tag an item of this kind and name has as its own: `problem:remote-connections-account`.
pub fn own_tag(kind: crate::Kind, name: &str) -> String {
    format!("{}:{}", kind.name(), slug(name))
}

/// A link tag (`problem:`, `solution:`, `person:`).
pub fn is_link_tag(tag: &str) -> bool {
    tag.split_once(':').is_some_and(|(p, _)| LINK_PREFIXES.contains(&p))
}

/// A quick tag: a plain word, with no prefix.
pub fn is_quick_tag(tag: &str) -> bool {
    !tag.is_empty() && !tag.contains(':')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;

    #[test]
    fn tags_are_lowercase_slugs() {
        assert_eq!(slug("  Remote Connections: account!  "), "remote-connections-account");
        assert_eq!(normalize_tag(" BUG "), "bug");
        assert_eq!(normalize_tag("Status:In Progress"), "status:in-progress");
        assert_eq!(normalize_tag("person: Erik G."), "person:erik-g");
        assert_eq!(normalize_tag(":blocked"), "blocked");
        assert_eq!(normalize_tag("!!"), "");
        assert_eq!(
            own_tag(Kind::Problem, "Remote Connections account"),
            "problem:remote-connections-account"
        );
    }

    #[test]
    fn status_tags_read_back() {
        for s in Status::ALL {
            assert_eq!(Status::from_tag(&s.tag()), Some(s));
        }
        assert_eq!(Status::QaReady.tag(), "status:qa-ready");
        assert_eq!(Status::from_tag("Status:In Review"), Some(Status::InReview));
        assert_eq!(Status::from_tag("bug"), None);
    }

    #[test]
    fn link_and_quick_tags_are_told_apart() {
        assert!(is_link_tag("problem:x") && is_link_tag("person:erik"));
        assert!(!is_link_tag("status:done") && !is_link_tag("bug"));
        assert!(is_quick_tag("blocked") && !is_quick_tag("status:done") && !is_quick_tag(""));
    }
}
