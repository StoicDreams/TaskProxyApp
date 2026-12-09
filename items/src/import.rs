//! Moving a project's Feature Ideas, Tasks and Review pages over to items.
//!
//! The rule for which headings become items:
//!
//! - Front matter and `<!-- segment -->` lines are left out.
//! - A `##` or `###` heading starts an item, unless it's deeper than the heading of the item it's in: under a `##`
//!   item, `###` headings stay in its text. Headings in fenced code are text.
//! - A `#` heading is the page's own structure (`# Review`, `# Features`): it ends the item before it, and the text
//!   after it until the next item is an introduction, left out, as is the text before the first item.
//! - A section whose heading starts with one of [`STRUCTURE_HEADINGS`] ("Background", "Next group") is about the
//!   page, not an item: it's left out with everything in it.
//!
//! Each item's heading is its name and its text (with any `###` subsections) its Summary. Feature Ideas become
//! Problems tagged Concept, Tasks Solutions tagged Planned, and Review Solutions tagged In Review. Linking solutions to
//! problems is left to the person (or AI) checking the result.

use crate::item::{Item, tidy};
use crate::tags::Status;
use crate::{Kind, keys_in_order, new_id};

/// Heading starts (in any case) that mark a section about the page rather than an item.
pub const STRUCTURE_HEADINGS: [&str; 2] = ["background", "next group"];

/// One section of a page that becomes an item: its heading and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub title: String,
    pub text: String,
}

/// The items a project's three pages hold, not yet saved, in order: the Tasks page's, then Review's, then Feature
/// Ideas'.
pub fn import_pages(feature_ideas_md: &str, tasks_md: &str, review_md: &str, now: &str) -> Vec<Item> {
    let pages = [
        (tasks_md, Kind::Solution, Some(Status::Planned)),
        (review_md, Kind::Solution, Some(Status::InReview)),
        // (A problem carries no status: its solutions do)
        (feature_ideas_md, Kind::Problem, None),
    ];
    let found: Vec<(Section, Kind, Option<Status>)> = pages
        .into_iter()
        .flat_map(|(page, kind, status)| sections(page).into_iter().map(move |s| (s, kind, status)))
        .collect();
    let orders = keys_in_order(found.len());
    let mut ids = std::collections::HashSet::new();
    found
        .into_iter()
        .zip(orders)
        .map(|((section, kind, status), order)| {
            let mut id = new_id();
            while !ids.insert(id.clone()) {
                id = new_id();
            }
            let mut item = Item::new(id, kind, section.title);
            item.order = order;
            item.created = now.to_string();
            item.updated = now.to_string();
            item.set_status(status);
            item.set_field("Summary", &section.text);
            item
        })
        .collect()
}

/// The sections of a page that become items, by the rule above.
pub fn sections(page: &str) -> Vec<Section> {
    let page = page.replace("\r\n", "\n");
    let body = strip_front_matter(&page);
    let mut out = Vec::new();
    // The open item: its heading's level, its title, its lines.
    let mut open: Option<(usize, String, Vec<&str>)> = None;
    let mut fence: Option<&str> = None;
    let mut after_marker = false;
    let close = |open: &mut Option<(usize, String, Vec<&str>)>, out: &mut Vec<Section>| {
        if let Some((_, title, lines)) = open.take()
            && !is_structure(&title)
        {
            out.push(Section {
                title,
                text: tidy(&lines.join("\n")),
            });
        }
    };
    for line in body.split('\n') {
        let trimmed = line.trim();
        if fence.is_none() && trimmed == "<!-- segment -->" {
            after_marker = true;
            continue;
        }
        if let Some(mark) = fence_mark(line) {
            match fence {
                Some(open_mark)
                    if mark.starts_with(open_mark) && line.trim_start().trim_start_matches(mark).trim().is_empty() =>
                {
                    fence = None
                }
                None => fence = Some(mark),
                _ => {}
            }
        } else if fence.is_none()
            && let Some((level, title)) = heading(line)
        {
            let inside = open.as_ref().is_some_and(|(at, _, _)| level > *at);
            if level == 1 {
                close(&mut open, &mut out);
                after_marker = false;
                continue;
            }
            if (level == 2 || level == 3) && !inside {
                close(&mut open, &mut out);
                open = Some((level, title.to_string(), Vec::new()));
                after_marker = false;
                continue;
            }
        }
        let Some((_, _, lines)) = open.as_mut() else { continue };
        if trimmed.is_empty() {
            // A blank line around a removed segment marker is kept once.
            if after_marker && lines.last().is_none_or(|l| l.trim().is_empty()) {
                continue;
            }
        } else {
            after_marker = false;
        }
        lines.push(line);
    }
    close(&mut open, &mut out);
    out
}

fn strip_front_matter(page: &str) -> &str {
    let page = page.strip_prefix('\u{feff}').unwrap_or(page);
    if let Some(rest) = page.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---\n")
    {
        return &rest[end + 5..];
    }
    page
}

fn is_structure(title: &str) -> bool {
    let title = title.to_lowercase();
    STRUCTURE_HEADINGS.iter().any(|s| title.starts_with(s))
}

/// The fence a line opens or closes (```` ``` ```` or `~~~`, three or more), if it's a fence line.
fn fence_mark(line: &str) -> Option<&str> {
    let t = line.trim_start();
    if line.len() - t.len() > 3 {
        return None;
    }
    for c in ['`', '~'] {
        let n = t.len() - t.trim_start_matches(c).len();
        if n >= 3 {
            return Some(&t[..n]);
        }
    }
    None
}

/// A markdown heading's level and text.
fn heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if !rest.starts_with(' ') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    (!title.is_empty()).then_some((hashes, title))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name);
        std::fs::read_to_string(path).unwrap()
    }

    #[test]
    fn the_rule_reads_a_small_page() {
        let page = "---\ntitle: \"X\"\n---\n\n# Page\n\nIntro.\n\n<!-- segment -->\n\n## One\n\nText.\n\n<!-- segment -->\n\n### Inside one\n\nMore.\n\n```md\n## Not a heading\n```\n\n# Group\n\nGroup intro.\n\n## Background: why\n\n### Skipped too\n\nSkipped.\n\n# Ideas\n\n### Two\n\nTwo's text.\n#### Deeper\n### Three\n";
        let found = sections(page);
        let titles: Vec<&str> = found.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, ["One", "Two", "Three"]);
        assert_eq!(
            found[0].text,
            "Text.\n\n### Inside one\n\nMore.\n\n```md\n## Not a heading\n```"
        );
        assert_eq!(found[1].text, "Two's text.\n#### Deeper");
        assert_eq!(found[2].text, "");
    }

    #[test]
    fn this_projects_pages_import_as_problems_and_solutions() {
        let items = import_pages(
            &fixture("feature-ideas.md"),
            &fixture("tasks.md"),
            &fixture("review.md"),
            "2026-12-08T10:00:00Z",
        );
        let named = |kind: Kind, status: Option<Status>| {
            items
                .iter()
                .filter(|i| i.kind == kind && i.status() == status)
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            named(Kind::Solution, Some(Status::Planned)),
            [
                "Tasks: a built-in task system",
                "Logs as reports: what's left",
                "VPN for a project, inside Task Proxy"
            ]
        );
        assert_eq!(
            named(Kind::Problem, None),
            [
                "Secrets caught before a commit",
                "Tests in one list",
                "Worktrees",
                "Search across projects",
                "Finding the commit that broke it",
                "Release notes from commits",
                "Catching webhooks while developing",
                "Who knows this code",
                "Standup and status drafts",
                "Command history and snippets",
                "Documentation that stays current",
                "Notifications: what's left",
            ]
        );
        let review = named(Kind::Solution, Some(Status::InReview));
        let headings = fixture("review.md").lines().filter(|l| l.starts_with("## ")).count();
        assert_eq!(review.len(), headings);
        assert_eq!(review[0], "Parts: a dialog with choices");
        assert_eq!(items.len(), 3 + 12 + headings);

        // Each item's text is its Summary, without the page's segment markers, subsections kept.
        let bad: Vec<&str> = items
            .iter()
            .filter(|i| {
                i.field("Summary")
                    .is_none_or(|s| s.lines().any(|l| l.trim() == "<!-- segment -->"))
            })
            .map(|i| i.name.as_str())
            .collect();
        assert!(bad.is_empty(), "{bad:?}");
        let secrets = items
            .iter()
            .find(|i| i.name == "Secrets caught before a commit")
            .unwrap();
        assert!(
            secrets
                .field("Summary")
                .unwrap()
                .starts_with("**Today:** a token pasted")
        );
        let packs = items
            .iter()
            .find(|i| i.name.starts_with("Check the language packs"))
            .unwrap();
        assert!(packs.field("Summary").unwrap().contains("\n\n### Check Results\n\n"));
        assert!(
            !items
                .iter()
                .any(|i| i.name.starts_with("Background") || i.name.starts_with("Next group"))
        );

        // Every item is a new one, in order, ready to save.
        let ids: std::collections::HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids.len(), items.len());
        assert!(items.windows(2).all(|w| w[0].order < w[1].order));
        for item in &items {
            assert_eq!(Item::parse(&item.to_markdown(), None).as_ref(), Ok(item));
        }
    }
}
