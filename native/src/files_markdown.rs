//! A markdown file's Preview in Files (and the Git Controller), drawn by the app's one markdown renderer
//! (`webui_md`, through Fabric UI's `markdown_view`) as GitHub or VS Code show one rendered, in the theme: front
//! matter as a small table of its fields with values, HTML comments left out, tags showing only their text, Web UI's
//! elements the app knows drawn as they are (`webui_md::parse`), code blocks highlighted with Copy, and links to the
//! web or the project's files. A project's page file (`.taskproxy/pages/*.md`) is drawn as the page view draws it:
//! its title and subtitle, then each segment (a heading, a rule, or the segment's prose, code blocks and pictures in
//! the theme's segment look), never its front matter or `<!-- segment -->` lines.

use super::{Files, Incoming, preview};
use crate::webui_md::{self, Reading};
use fabric_ui::Ui;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use taskproxy::services::page_format;

/// The scheme a markdown file's links to the project's files resolve on (`files_preview`'s, which `link_target`
/// reads).
const FILE_SCHEME: &str = "taskproxy-file";

/// Whether `path` is one of a project's Task Proxy pages, which preview as the page view draws them.
pub fn is_page(path: &str) -> bool {
    let path = path.replace('\\', "/").to_lowercase();
    (path.starts_with(".taskproxy/pages/") || path.contains("/.taskproxy/pages/")) && path.ends_with(".md")
}

/// A page read for its preview: its title and subtitle, and each segment's type (`pages::kind_of`), markdown and
/// parts.
struct PagePreview {
    title: String,
    subtitle: String,
    segments: Vec<(usize, String, Vec<crate::pages::Part>)>,
}

/// How many pages' previews are kept read, before all are let go.
const MOST_KEPT: usize = 64;

thread_local! {
    /// Pages read for their previews, by their text: drawn every frame, each is read once.
    static PAGES: RefCell<HashMap<String, Rc<PagePreview>>> = RefCell::new(HashMap::new());
}

/// `text`, a page, read once for its preview.
fn page_of(text: &str) -> Rc<PagePreview> {
    PAGES.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some(page) = kept.get(text) {
            return page.clone();
        }
        if kept.len() >= MOST_KEPT {
            kept.clear();
        }
        let read = Rc::new(read_page(text));
        kept.insert(text.to_string(), read.clone());
        read
    })
}

fn read_page(text: &str) -> PagePreview {
    let page = page_format::parse(text);
    let segments = page
        .segments
        .iter()
        .map(|segment| {
            let (kind, inner) = crate::pages::kind_of(segment);
            let parts = if kind == 0 { crate::pages::parts(&inner) } else { Vec::new() };
            (kind, segment.clone(), parts)
        })
        .collect();
    PagePreview { title: page.title, subtitle: page.subtitle, segments }
}

impl PagePreview {
    /// Its prose in order, which its tasks are in.
    fn prose(&self) -> Vec<&str> {
        let parts = self.segments.iter().flat_map(|(_, _, parts)| crate::pages::every_part(parts));
        parts.filter_map(|part| if let crate::pages::Part::Prose(prose) = part { Some(prose.as_str()) } else { None }).collect()
    }
}

/// How a markdown file that isn't a page is read, its links from `base`.
fn file_reading(base: Option<&str>) -> Reading<'_> {
    Reading { joined: true, front_matter: true, base }
}

/// `text`, the markdown file at `path`, with its task number `task` (as `preview_ui` numbers them inside
/// `webui_md::with_tasks`) ticked or unticked.
pub fn toggle_task(path: &str, text: &str, task: usize) -> Option<String> {
    if !is_page(path) {
        return webui_md::toggle_prose_task(text, task, file_reading(None));
    }
    fabric_ui::widgets::toggle_task_read(text, task, |text| read_page(text).prose().into_iter().flat_map(|prose| webui_md::prose_tasks(prose, Reading::WEB)).collect())
}

/// Draws `text`, a markdown file at `path`, rendered (`key` naming its scroll place and tabs chosen). A link clicked
/// in it, as `preview::link_target` reads one.
pub fn preview_ui(ui: &mut Ui, key: &str, path: &str, text: &str) -> Option<String> {
    let base = format!("{FILE_SCHEME}:///{path}");
    let mut clicked = None;
    ui.scroll_area(("markdown-preview", key), f32::INFINITY, |ui| {
        clicked = if is_page(path) {
            let page = page_of(text);
            webui_md::with_tasks_of(text, page.prose(), |prose| webui_md::prose_tasks(prose, Reading::WEB).len(), || page_ui(ui, key, &page, &base))
        } else {
            webui_md::prose_ui(ui, key, text, file_reading(Some(&base)))
        };
    });
    clicked
}

/// A page file as the page view shows it: its title and subtitle, then its segments, each read as Web UI's markdown.
fn page_ui(ui: &mut Ui, key: &str, page: &PagePreview, base: &str) -> Option<String> {
    let reading = Reading { base: Some(base), ..Reading::WEB };
    let mut clicked = None;
    if !page.title.is_empty() {
        let title = fabric_ui::widgets::RichText::new().heading_level(page.title.clone(), 1);
        ui.rich_label(&title);
    }
    if !page.subtitle.is_empty() {
        ui.weak(&page.subtitle);
    }
    let gap = ui.theme().text_size * 0.75;
    for (k, (kind, segment, parts)) in page.segments.iter().enumerate() {
        if k > 0 || !page.title.is_empty() || !page.subtitle.is_empty() {
            ui.add_space(gap);
        }
        ui.push_id(("segment", k), |ui| match kind {
            7 => ui.separator(),
            1..=6 => {
                if let Some(url) = webui_md::markdown_read_ui(ui, segment, reading) {
                    clicked = Some(url);
                }
            }
            _ => {
                ui.segment(12.0, |ui| {
                    for (p, part) in parts.iter().enumerate() {
                        ui.push_id(("part", p), |ui| {
                            if let Some(url) = part_ui(ui, key, part, reading) {
                                clicked = Some(url);
                            }
                        });
                    }
                });
            }
        });
    }
    clicked
}

/// A part of a page's segment: prose as Web UI's markdown (its elements drawn, the app's components not), a code
/// block highlighted with Copy (a `taskproxy-` block quietly named, as only the page view runs it), or a picture or
/// video named by its text.
fn part_ui(ui: &mut Ui, key: &str, part: &crate::pages::Part, reading: Reading) -> Option<String> {
    match part {
        crate::pages::Part::Prose(prose) => webui_md::prose_ui(ui, key, prose, reading),
        crate::pages::Part::Code { language, code, .. } if language.starts_with("taskproxy-") => {
            let what = match language.as_str() {
                "taskproxy-website" => {
                    let url = crate::site_view::block_settings(code).get("url").cloned().unwrap_or_default();
                    format!("A website, shown in the page: {url}")
                }
                other => format!("A Task Proxy block ({}), shown in the page.", other.trim_start_matches("taskproxy-")),
            };
            ui.weak(&what);
            None
        }
        // (A website shows in the page, in the isolated web view, which Files' preview doesn't make)
        crate::pages::Part::Code { language, title, .. } if language == crate::pages::WEB_BLOCK => {
            let url = crate::site_view::web_block(title).map(|(url, _)| url).unwrap_or_else(|| title.clone());
            ui.weak(&format!("A website, shown in the page: {url}"));
            None
        }
        crate::pages::Part::Code { language, code, title, .. } => {
            webui_md::code_ui(ui, language, title, code);
            None
        }
        crate::pages::Part::Media(media) => {
            ui.weak(&format!("Picture or video: {}", media.label()));
            None
        }
        crate::pages::Part::Gallery(items) => {
            let names: Vec<String> = items.iter().map(|m| m.label()).collect();
            ui.weak(&format!("A gallery: {}", names.join(", ")));
            None
        }
        crate::pages::Part::Layout { layout, panes } => {
            let mut clicked = None;
            crate::page_layouts::ui(ui, layout, panes, &mut |ui, k| {
                for (p, part) in panes[k].parts.iter().enumerate() {
                    if let Some(url) = ui.push_id(("pane", k, p), |ui| part_ui(ui, key, part, reading)) {
                        clicked = Some(url);
                    }
                }
            });
            clicked
        }
        // (Every tab, each under its name: the page view shows one at a time)
        crate::pages::Part::Tabs { tabs, .. } => {
            let mut clicked = None;
            for (t, tab) in tabs.iter().enumerate() {
                ui.push_id(("tab", t), |ui| {
                    ui.rich_label(&fabric_ui::RichText::new().bold(format!("Tab: {}", tab.name)));
                    for (p, part) in tab.parts.iter().enumerate() {
                        if let Some(url) = ui.push_id(("part", p), |ui| part_ui(ui, key, part, reading)) {
                            clicked = Some(url);
                        }
                    }
                });
            }
            clicked
        }
    }
}

impl Files {
    /// A markdown file drawn from its text as it is in the editor (`preview_ui`), its links opened: the web's in the
    /// browser, the project's files in Files. A task ticked in it is an edit of the file's text, saved and undone as
    /// one typed is.
    pub(super) fn markdown_ui(&mut self, ui: &mut Ui, at: usize) {
        let tab = &mut self.tabs[at];
        let Some(text) = tab.text_now() else {
            return;
        };
        let path = tab.path.clone();
        // (A file only shown, as one too large to edit, keeps its boxes as they are)
        let editable = tab.editor.as_ref().is_some_and(|editor| !editor.read_only);
        let mut draw = || preview_ui(ui, &format!("files:{path}"), &path, &text);
        let (clicked, ticked) = if editable { webui_md::with_tasks(draw) } else { (draw(), None) };
        if let Some(now) = ticked.and_then(|t| toggle_task(&path, &text, t.task))
            && let Some(editor) = tab.editor.as_mut()
        {
            editor.apply_edit(vec![super::change_between(&text, &now)], Vec::new(), 0.0);
            tab.dirty = now != tab.saved;
            self.unsynced = Some(std::time::Instant::now());
            self.wake_after(super::DRAFT_DELAY);
        }
        match clicked.and_then(|url| preview::link_target(&path, &url)) {
            Some(Ok(url)) => self.call("open_url", serde_json::json!({ "url": url }), |result| match result {
                Ok(_) => Incoming::Wake,
                Err(err) => Incoming::Failed(err),
            }),
            Some(Err(file)) => self.open(&file),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};

    const PAGE: &str = "---\ntitle: \"Dev Guide\"\nsubtitle: \"\"\n---\n\n### Run Project\n\n<!-- segment -->\n\nRun the app.\n\n<app-files data-path=\"src\"></app-files>\n<webui-dropdown label=\"Pick\" data-options=\"a,b\"></webui-dropdown>\n\n```pwsh\n./PowerShell/RunNative.ps1\nWrite-Host done\n```\n\n<!-- segment -->\n\n---\n\n<!-- segment -->\n\n<webui-alert variant=\"warning\">Careful now.</webui-alert>\n";

    /// A task's box in a file's preview is said by its number in the file, a page's segments and tabs included, and
    /// ticked where it's written.
    #[test]
    fn a_task_ticked_in_a_preview_is_ticked_in_the_file() {
        let page = "---\ntitle: \"T\"\n---\n\n- [ ] One\n\n<!-- segment -->\n\n```sh\n- [ ] code\n```\n\n<!-- tabs -->\n<!-- tab: A -->\n- [ ] Two\n<!-- tab: B -->\n- [x] Three\n<!-- /tabs -->\n";
        let readme = "---\ntitle: x\n---\n\n- [ ] One\n- [ ] Two\n- [x] Three\n";
        for (path, text) in [(".taskproxy/pages/0a57.md", page), ("README.md", readme)] {
            let mut harness = Harness::new_state(move |ui, seen: &mut Vec<usize>| seen.extend(webui_md::with_tasks(|| preview_ui(ui, "tick", path, text)).1.map(|t| t.task)), Vec::new());
            harness.step();
            for name in ["One", "Two", "Three"] {
                harness.click(Role::CheckBox, name).step();
            }
            assert_eq!(harness.state(), &vec![0, 1, 2], "{path}");
            assert_eq!(toggle_task(path, text, 1), Some(text.replace("[ ] Two", "[x] Two")));
            assert_eq!(toggle_task(path, text, 2), Some(text.replace("[x] Three", "[ ] Three")));
        }
    }

    /// A page's tabs preview with every tab under its name, as the preview shows the whole page.
    #[test]
    fn a_pages_tabs_preview_each_under_its_name() {
        let parts = crate::pages::parts("<!-- tabs -->\n<!-- tab: Windows -->\nOn Windows.\n<!-- tab: Linux -->\nOn Linux.\n<!-- /tabs -->");
        let mut h = Harness::new(move |ui| {
            for part in &parts {
                part_ui(ui, "tabs", part, Reading::WEB);
            }
        });
        h.step();
        let tree = h.tree().dump();
        assert!(["Tab: Windows", "On Windows.", "Tab: Linux", "On Linux."].iter().all(|t| tree.contains(t)) && !tree.contains("<!--"), "{tree}");
    }

    /// A page file previews as the page view shows it: its title, its segments' text, its heading as a heading and
    /// its code as one block, while its front matter, `<!-- segment -->` lines and the tags of components show
    /// nowhere (2026-12-07: they showed as text, the front matter as a bold heading).
    #[test]
    fn a_page_file_previews_as_its_page_without_front_matter_comments_or_tags() {
        let mut harness = Harness::new(|ui| {
            preview_ui(ui, "k", ".taskproxy/pages/0a57.md", PAGE);
        });
        harness.step();
        let tree = harness.tree().dump();
        assert!(harness.query(Role::Heading, "Dev Guide").is_some(), "{tree}");
        assert!(harness.query(Role::Heading, "Run Project").is_some(), "{tree}");
        assert!(harness.query(Role::Paragraph, "Run the app.").is_some(), "{tree}");
        assert!(harness.query(Role::Paragraph, "./PowerShell/RunNative.ps1\nWrite-Host done").is_some(), "the code is one block: {tree}");
        assert!(harness.query(Role::Button, "Copy code").is_some(), "{tree}");
        assert!(tree.contains("Careful now."), "{tree}");
        for hidden in ["title:", "subtitle", "segment", "app-files", "webui-dropdown", "data-path", "<", "---"] {
            assert!(!tree.contains(hidden), "{hidden} shows: {tree}");
        }
    }

    /// A README previews as GitHub draws it: its front matter as fields (none of its `---`), a heading, paragraphs,
    /// a fenced block as one block of code with Copy that copies it all, a list's items with a nested one, a task, and
    /// HTML's text without its tags or comments (2026-12-07: each code line was a strip of inline code of its own,
    /// and tags and comments showed as written).
    #[test]
    fn a_readme_previews_as_github_draws_it() {
        let readme = "---\nlayout: docs\n---\n# Project\n\n<p align=\"center\"><img src=\"logo.png\" alt=\"The Logo\"></p>\n\n<!-- a note for editors -->\nSome **bold** text\nthat runs on.\n\n`install.sh`\n\n```bash\nnpm install\nnpm test\n```\n\n- One\n  - Inner\n- [x] Done\n\n> Quoted\n";
        let mut harness = Harness::new(move |ui| {
            preview_ui(ui, "r", "README.md", readme);
        });
        harness.step();
        let tree = harness.tree().dump();
        assert!(harness.query(Role::Heading, "Project").is_some(), "{tree}");
        assert!(harness.query(Role::Paragraph, "Some bold text that runs on.").is_some(), "{tree}");
        assert!(harness.query(Role::Paragraph, "The Logo").is_some(), "{tree}");
        assert!(harness.query(Role::Paragraph, "npm install\nnpm test").is_some(), "the code is one block: {tree}");
        assert!(harness.query(Role::Paragraph, "Inner").is_some() && harness.query(Role::Paragraph, "Quoted").is_some(), "{tree}");
        assert_eq!(harness.query(Role::CheckBox, "Done").and_then(|n| n.toggled), Some(true.into()));
        assert!(tree.contains("layout") && tree.contains("docs"), "front matter as fields: {tree}");
        for hidden in ["---", "<p", "<img", "a note for editors", "```"] {
            assert!(!tree.contains(hidden), "{hidden} shows: {tree}");
        }
        harness.click(Role::Button, "Copy code").step();
        assert_eq!(harness.take_copied().as_deref(), Some("npm install\nnpm test"));
    }

    /// A preview drawn frame after frame reads its markdown once, and highlights its code off the window's thread
    /// (plain until it's done), as pages do.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_preview_reads_its_markdown_once_and_highlights_off_the_windows_thread() {
        let readme = "# Once\n\nRead **once**.\n\n```rust\nfn preview_plain_first() {}\n```\n";
        let mut harness = Harness::new(move |ui| {
            preview_ui(ui, "once", "ONCE.md", readme);
        });
        let (read, highlighted) = (crate::webui_md::MARKDOWN_READ.with(|n| n.get()), crate::code_block::HIGHLIGHTED_HERE.with(|n| n.get()));
        harness.step();
        assert!(harness.tree().dump().contains("fn preview_plain_first"), "the code shows before it's highlighted");
        let first = crate::webui_md::MARKDOWN_READ.with(|n| n.get()) - read;
        for _ in 0..5 {
            harness.step();
        }
        assert_eq!(crate::webui_md::MARKDOWN_READ.with(|n| n.get()) - read, first, "read once, not every frame");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !crate::webui_md::highlighted() {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("highlighted");
        harness.step();
        assert_eq!(crate::code_block::HIGHLIGHTED_HERE.with(|n| n.get()), highlighted, "nothing highlighted on the window's thread");
    }

    #[test]
    fn pages_are_told_by_their_place_in_the_project() {
        assert!(is_page(".taskproxy/pages/0a57.md") && is_page("repo/.taskproxy/pages/sub/x.MD"));
        assert!(!is_page("README.md") && !is_page(".taskproxy/Navigation.json"));
    }
}
