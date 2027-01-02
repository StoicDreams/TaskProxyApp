//! Links written in a project's pages (a child of `pages.rs`): to another page or a screen of the app (`/its-id`,
//! `/settings`), to a file of the project from the page's own file (`../../docs/setup.md`, as a repository reads it),
//! to a heading (`#install`, here or after another page's address), and to the web.

use super::{Incoming, Pages};
use crate::files::preview::link_target;
use crate::shell::is_page_path;
use serde_json::json;
use taskproxy::services::page_import::percent_decode;

/// Where files' links are from, in an address of its own so a file in the project's top folder (`../../LICENSE`) is
/// told from one of the app's pages (`/settings`).
const PROJECT: &str = "taskproxy-file:///@project/";

/// The address links in the project's file at `path` are from (`webui_md::Reading::base`).
pub fn base_of(path: &str) -> String {
    format!("{PROJECT}{path}")
}

/// Where a page's link leads.
#[derive(Debug, PartialEq)]
enum Target {
    Web(String),
    /// A page or screen of the app, and the heading named after it.
    Page { path: String, heading: Option<String> },
    /// A file of the project, from its top folder.
    File(String),
}

/// Where `url`, a link as the page's markdown gave it, leads on page `own`. None for one out of the project.
fn target(url: &str, own: &str) -> Option<Target> {
    let Some(rest) = url.strip_prefix("taskproxy-file:///") else { return Some(Target::Web(url.to_string())) };
    let (path, heading) = rest.split_once('#').map_or((rest, None), |(path, heading)| (path, Some(percent_decode(heading)).filter(|h| !h.is_empty())));
    let Some(file) = url.strip_prefix(PROJECT) else {
        return Some(Target::Page { path: format!("/{path}"), heading });
    };
    let file = link_target("", &format!("/{file}"))?.err()?;
    // (Another page by its file, as a repository links it, is that page)
    let page = file.strip_prefix(".taskproxy/pages/").and_then(|f| f.strip_suffix(".md")).map(|id| format!("/{id}"));
    Some(match page.filter(|path| is_page_path(path) || path[1..] == *own) {
        Some(path) => Target::Page { path, heading },
        None => Target::File(file),
    })
}

/// A heading's text as links name it, as GitHub does: `Set It Up!` is `set-it-up`.
fn slug(text: &str) -> String {
    text.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_')).map(|c| if c == ' ' { '-' } else { c }).collect()
}

/// The segment holding the heading `name` names; the first for `top`, when no heading is called that.
fn segment_with(segments: &[String], name: &str) -> Option<usize> {
    let wanted = slug(name);
    let has = |segment: &String| {
        let mut fenced = false;
        segment.lines().map(str::trim_start).any(|line| {
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
            }
            let text = line.trim_start_matches('#');
            !fenced && text.len() < line.len() && text.starts_with(' ') && slug(text) == wanted
        })
    };
    segments.iter().position(has).or((wanted == "top").then_some(0))
}

impl Pages {
    /// Follows a link in the page: a page or screen in the app, a file of the project in Files, a website in the
    /// browser.
    pub(super) fn link(&mut self, url: &str) {
        let own = self.loaded_id().unwrap_or_default();
        match target(url, &own) {
            Some(Target::Web(url)) => self.call("open_url", json!({ "url": url }), |result| result.err().map(|err| Incoming::Note(err, "danger"))),
            Some(Target::Page { path, heading }) => {
                let id = path[1..].to_string();
                let here = id == own;
                self.heading = heading.map(|heading| (id, heading));
                if !here {
                    self.follow = Some(path);
                }
            }
            Some(Target::File(path)) => {
                crate::files::open_in_files(&self.app, &path);
                self.follow = Some(String::from("/files"));
            }
            None => self.note = Some((String::from("That link leads out of the project, so it wasn't opened."), "warning")),
        }
    }

    /// Scrolls to the heading the link followed named, once its page shows.
    pub(super) fn show_heading(&mut self) {
        let Some(loaded) = &self.loaded else { return };
        if let Some((id, heading)) = self.heading.take_if(|(id, _)| *id == loaded.id) {
            self.reveal = segment_with(&loaded.now.segments, &heading).map(|at| (id, at));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OTHER: &str = "3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e47";

    /// A link as the page's markdown gives it, followed from page `p`.
    fn to(written: &str) -> Option<Target> {
        let base = base_of(".taskproxy/pages/p.md");
        let links = fabric_ui::widgets::MarkdownLinks { base: Some(&base), schemes: &["https", "http", "mailto", "taskproxy-file"] };
        target(&links.resolve(written)?, "p")
    }

    #[test]
    fn a_link_leads_to_a_page_a_file_a_heading_or_the_web() {
        let page = |path: &str, heading: Option<&str>| Some(Target::Page { path: path.into(), heading: heading.map(String::from) });
        assert_eq!(to("https://example.com/a#b"), Some(Target::Web("https://example.com/a#b".into())));
        assert_eq!(to(&format!("/{OTHER}")), page(&format!("/{OTHER}"), None));
        assert_eq!(to(&format!("/{OTHER}#set-up")), page(&format!("/{OTHER}"), Some("set-up")));
        assert_eq!(to(&format!("{OTHER}.md")), page(&format!("/{OTHER}"), None), "a page by its file");
        assert_eq!(to("/settings"), page("/settings", None));
        assert_eq!(to("#install"), page("/p", Some("install")));
        assert_eq!(to("../../LICENSE"), Some(Target::File("LICENSE".into())), "a file in the top folder isn't a page");
        assert_eq!(to("../../docs/My%20File.md#x"), Some(Target::File("docs/My File.md".into())));
        assert_eq!(to("../media/notes.zip"), Some(Target::File(".taskproxy/media/notes.zip".into())));
        assert_eq!(to("javascript:alert(1)"), None);
        assert_eq!(to("..%2F..%2F..%2Fout.md"), None, "never out of the project");
    }

    #[test]
    fn a_heading_is_found_by_its_name_in_a_link() {
        let segments: Vec<String> = ["Intro", "```sh\n# Set It Up!\n```", "## Set It Up!", "Text\n### Last one"].map(String::from).to_vec();
        assert_eq!(segment_with(&segments, "set-it-up"), Some(2), "never a comment in code");
        assert_eq!(segment_with(&segments, "last-one"), Some(3));
        assert_eq!(segment_with(&segments, "top"), Some(0));
        assert_eq!(segment_with(&segments, "gone"), None);
    }
}
