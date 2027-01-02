//! The app's own pages (`d/`: help in `d/help/`, About, Contact, Privacy, Terms, and the first-run pages), written in
//! the page format a project's pages are (`page_format`: front matter with the title and subtitle, `<!-- segment -->`
//! between segments, `<!-- tabs -->` tab sets, GitHub's callouts, `taskproxy-include` blocks) and drawn read-only as
//! the page view draws a page (`pages::kind_of`, `pages::parts`): a heading or a rule as it is, other segments in the
//! theme's segment look, code with Copy and never Run, and no Edit, segment tools or Save. A ```` ```taskproxy-app ````
//! block names one of the app's own controls (`security-key-setter`, `add-project`, `update-manager`), drawn by the
//! screen showing the page. Help's `{key:id}` is filled from the keymap (`keys::fill_keys`). The tab chosen in a tab
//! set is kept app-wide in the app's data (`TABS_KEY`), since these pages are the app's, not a project's.

use crate::pages::{Part, PageTab};
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use taskproxy::app::AppCtx;
use taskproxy::services::page_format;

/// Where the tabs chosen in the app's own pages are kept, in the app's data: by the page's file and its tab set
/// (`d/help/files.md#tabs1`), the tab's name.
pub const TABS_KEY: &str = "app-doc-tabs";

/// The language of a block naming one of the app's own controls, drawn by the screen showing the page.
const APP_BLOCK: &str = "taskproxy-app";

/// A segment of one of the app's pages, read for drawing.
#[derive(Debug)]
enum Segment {
    Rule,
    /// A heading segment, as written (`## Title`).
    Heading(String),
    Parts(Vec<Part>),
}

/// One of the app's pages, read: its title, subtitle and segments.
#[derive(Debug, Default)]
pub struct AppPage {
    pub title: String,
    pub subtitle: String,
    segments: Vec<Segment>,
}

/// The app's page `text` read: its front matter and its segments' parts.
pub fn read_text(text: &str) -> AppPage {
    let page = page_format::parse(text);
    let segments = page
        .segments
        .iter()
        .map(|segment| match crate::pages::kind_of(segment) {
            (7, _) => Segment::Rule,
            (1..=6, _) => Segment::Heading(segment.clone()),
            (_, inner) => Segment::Parts(crate::pages::parts(&inner)),
        })
        .collect();
    AppPage { title: page.title, subtitle: page.subtitle, segments }
}

thread_local! {
    /// The app's pages read, by their path and the keymap their `{key:...}` were filled from (0 unfilled): drawn every
    /// frame, each is read once, and again only when the keymap changes.
    static READ: RefCell<HashMap<(String, u64), Rc<AppPage>>> = RefCell::new(HashMap::new());
    /// Tabs chosen while the app runs, by `TABS_KEY`'s keys: shown at once, before (or without) the app's data
    /// keeping them.
    static CHOSEN: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// The app's page at `path` (`d/about.md`), read once (its `{key:...}` filled from `keymap` when given). None when
/// the app has no such file.
pub fn read(path: &str, keymap: Option<&fabric_ui::Keymap>) -> Option<Rc<AppPage>> {
    let bytes = crate::assets::page(path)?;
    let applied = keymap.map_or(0, |k| k.applied.wrapping_add(1));
    Some(READ.with(|read| {
        read.borrow_mut()
            .entry((path.to_string(), applied))
            .or_insert_with(|| {
                let text = String::from_utf8_lossy(bytes).replace('\r', "");
                let text = match keymap {
                    Some(keymap) => crate::keys::fill_keys(&text, keymap),
                    None => text,
                };
                Rc::new(read_text(&text))
            })
            .clone()
    }))
}

/// A page of text at `route` (`/about`: `d/about.md`), one with none of the app's own controls in it, which only home
/// shows. Its title and subtitle, when it is.
pub fn doc_title(route: &str) -> Option<(String, String)> {
    let path = format!("d/{}.md", route.trim_start_matches('/'));
    let text = String::from_utf8_lossy(crate::assets::page(&path)?).into_owned();
    if text.contains(&format!("```{APP_BLOCK}")) {
        return None;
    }
    let page = read(&path, None)?;
    Some((page.title.clone(), page.subtitle.clone()))
}

/// Draws the page of text at `route` (`doc_title`). A link clicked in it, for the caller to follow.
pub fn doc_ui(ui: &mut Ui, app: &AppCtx, route: &str) -> Option<String> {
    let path = format!("d/{}.md", route.trim_start_matches('/'));
    let page = read(&path, None)?;
    ui.push_id(&path, |ui| draw(ui, app, &path, &page, &mut |_, _| {}))
}

/// Draws one of the app's help files (`d/help/...`), its keys as they're bound now, under its title when `titled` (the
/// Help panel and window show their own heading instead). A link clicked in it, for the caller to follow.
pub fn help_ui(ui: &mut Ui, app: &AppCtx, path: &str, titled: bool) -> Option<String> {
    let keymap = ui.ctx().keymap.clone();
    let page = read(path, Some(&keymap))?;
    ui.push_id(path, |ui| {
        if titled && !page.title.is_empty() {
            ui.rich_label(&fabric_ui::widgets::RichText::new().heading_level(page.title.clone(), 2));
        }
        draw(ui, app, path, &page, &mut |_, _| {})
    })
}

/// Draws `page` (the app's file at `path`) read-only, the app's own controls in it drawn by `control` (given each
/// one's name). A link clicked in it, for the caller to follow.
pub fn draw(ui: &mut Ui, app: &AppCtx, path: &str, page: &AppPage, control: &mut dyn FnMut(&mut Ui, &str)) -> Option<String> {
    let mut clicked = None;
    let mut tab_sets = 0;
    let gap = ui.theme().text_size * 0.75;
    for (k, segment) in page.segments.iter().enumerate() {
        if k > 0 {
            ui.add_space(gap);
        }
        ui.push_id(("segment", k), |ui| match segment {
            Segment::Rule => ui.separator(),
            Segment::Heading(text) => {
                if let Some(url) = markdown_ui(ui, text) {
                    clicked = Some(url);
                }
            }
            Segment::Parts(parts) => {
                ui.segment(12.0, |ui| {
                    if let Some(url) = parts_ui(ui, app, path, parts, &mut tab_sets, control) {
                        clicked = Some(url);
                    }
                });
            }
        });
    }
    clicked
}

/// Markdown of one of the app's pages, as a page draws its prose: its links to the web, mail, or the app's routes
/// (`/contact`), the one clicked given as written.
fn markdown_ui(ui: &mut Ui, text: &str) -> Option<String> {
    let reading = crate::webui_md::Reading { base: Some(crate::webui_md::APP_BASE), ..crate::webui_md::Reading::WEB };
    let url = crate::webui_md::markdown_read_ui(ui, text, reading)?;
    Some(match url.strip_prefix(crate::webui_md::APP_BASE) {
        Some(route) => format!("/{route}"),
        None => url,
    })
}

/// A segment's parts drawn in order, `tab_sets` numbering its tab sets in the page's order.
fn parts_ui(ui: &mut Ui, app: &AppCtx, path: &str, parts: &[Part], tab_sets: &mut usize, control: &mut dyn FnMut(&mut Ui, &str)) -> Option<String> {
    let mut clicked = None;
    for (p, part) in parts.iter().enumerate() {
        let url = ui.push_id(("part", p), |ui| match part {
            Part::Prose(prose) => markdown_ui(ui, prose),
            Part::Code { language, code, .. } if language == APP_BLOCK => {
                control(ui, code.trim());
                None
            }
            Part::Code { language, code, .. } if language == "taskproxy-include" => include_ui(ui, code, &format!("{path}#{p}")),
            // (Copy, never Run: help shows code to read and copy)
            Part::Code { language, code, title, .. } => {
                crate::webui_md::code_ui(ui, language, title, code);
                None
            }
            Part::Media(media) => {
                ui.weak(&media.label());
                None
            }
            Part::Gallery(items) => {
                ui.weak(&items.iter().map(|m| m.label()).collect::<Vec<_>>().join(", "));
                None
            }
            Part::Tabs { side, tabs } => {
                *tab_sets += 1;
                let key = format!("{path}#tabs{tab_sets}");
                ui.push_id(("tabs", *tab_sets), |ui| tabs_ui(ui, app, path, &key, *side, tabs, tab_sets, control))
            }
            Part::Layout { layout, panes } => {
                let mut starts = Vec::with_capacity(panes.len());
                let mut sets = *tab_sets;
                for pane in panes {
                    starts.push(sets);
                    sets += crate::pages::counts(&pane.parts).1;
                }
                let mut clicked = None;
                crate::page_layouts::ui(ui, layout, panes, &mut |ui, k| {
                    let mut at = starts[k];
                    if let Some(url) = ui.push_id(("pane", k), |ui| parts_ui(ui, app, path, &panes[k].parts, &mut at, control)) {
                        clicked = Some(url);
                    }
                });
                *tab_sets = sets;
                clicked
            }
        });
        if url.is_some() {
            clicked = url;
        }
    }
    clicked
}

/// A `taskproxy-include` block in one of the app's pages: one of Web UI's shared documents (`src:
/// https://cdn.myfi.ws/d/...`), read in its place.
fn include_ui(ui: &mut Ui, settings: &str, key: &str) -> Option<String> {
    let src = crate::site_view::block_settings(settings).get("src").cloned().unwrap_or_default();
    let src = src.trim();
    if taskproxy::services::cdn_docs::doc_name(src).is_none() {
        crate::widgets::alert(ui, "This include block needs a src: setting with one of Web UI's documents at https://cdn.myfi.ws/d/.", "warning", false);
        return None;
    }
    crate::webui_md::ui(ui, key, &[crate::webui_md::Block::Remote(src.to_string())])
}

/// The tab of `names` last chosen at `key` (this run's choice, else the app's data), else the one for this computer's
/// system, else the first.
fn chosen_tab(app: &AppCtx, key: &str, tabs: &[PageTab]) -> usize {
    let names: Vec<&str> = tabs.iter().map(|t| t.name.as_str()).collect();
    let kept = CHOSEN.with(|c| c.borrow().get(key).cloned()).or_else(|| taskproxy::shell_view::app_value(app, TABS_KEY)[key].as_str().map(String::from));
    kept.and_then(|name| names.iter().position(|n| *n == name))
        .or_else(|| tabs.iter().position(|t| t.os.as_deref() == Some(crate::pages::this_os())))
        .unwrap_or_else(|| crate::webui_md::os_tab(names.iter().copied()))
        .min(tabs.len().saturating_sub(1))
}

/// Tab sets whose tab chosen last couldn't be kept in the app's data, and why: said under their tabs until another is
/// chosen there or it's dismissed.
static NOT_KEPT: std::sync::LazyLock<std::sync::Mutex<HashMap<String, String>>> = std::sync::LazyLock::new(Default::default);

/// Keeps `name` as the tab chosen at `key`, at once for this run, and in the app's data with every other kept (one
/// that couldn't be says why under its tabs, as a page's do: the failure was dropped, and help opened on another tab
/// next time, 2026-12-10).
fn keep_tab(app: &AppCtx, key: &str, name: &str) {
    if let Ok(mut not_kept) = NOT_KEPT.lock() {
        not_kept.remove(key);
    }
    CHOSEN.with(|c| c.borrow_mut().insert(key.to_string(), name.to_string()));
    let mut kept = taskproxy::shell_view::app_value(app, TABS_KEY);
    if !kept.is_object() {
        kept = json!({});
    }
    // (Every choice made this run too, so a quick second choice never drops the first while it's still on its way)
    CHOSEN.with(|c| {
        for (k, v) in c.borrow().iter() {
            kept[k] = Value::from(v.clone());
        }
    });
    let args = json!({ "patch": { "set": { TABS_KEY: kept } }, "screen": "native-docs" });
    let (app, key) = (app.clone(), key.to_string());
    taskproxy::app::spawn_ordered(app.turns(), async move {
        let kept = match taskproxy::commands::Args::new(args) {
            Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
            Err(err) => Err(err),
        };
        if let Err(err) = kept {
            if let Ok(mut not_kept) = NOT_KEPT.lock() {
                not_kept.insert(key, err);
            }
            app.host().emit(crate::ui::REDRAW, &Value::Null, None);
        }
    });
}

/// Why the tab chosen at `key` couldn't be kept, under its tabs until dismissed or another is chosen.
fn not_kept_ui(ui: &mut Ui, key: &str) {
    let said = NOT_KEPT.lock().ok().and_then(|n| n.get(key).cloned());
    if let Some(err) = said
        && crate::widgets::alert(ui, &format!("The tab shown couldn't be kept for next time: {err}"), "warning", true)
        && let Ok(mut not_kept) = NOT_KEPT.lock()
    {
        not_kept.remove(key);
    }
}

/// A tab set: the tab chosen (`chosen_tab`), across the top or down the side, then what it holds.
#[allow(clippy::too_many_arguments)]
fn tabs_ui(ui: &mut Ui, app: &AppCtx, path: &str, key: &str, side: bool, tabs: &[PageTab], tab_sets: &mut usize, control: &mut dyn FnMut(&mut Ui, &str)) -> Option<String> {
    if tabs.is_empty() {
        return None;
    }
    let names: Vec<&str> = tabs.iter().map(|t| t.name.as_str()).collect();
    let shown = chosen_tab(app, key, tabs);
    let mut chosen = shown;
    // (Tab sets are numbered in the page's order, those in tabs not shown included, so each keeps its key)
    let count = |tabs: &[PageTab]| tabs.iter().flat_map(|t| crate::pages::every_part(&t.parts)).filter(|p| matches!(p, Part::Tabs { .. })).count();
    let mut sets = *tab_sets + count(&tabs[..shown]);
    let mut clicked = None;
    if side {
        ui.horizontal(|ui| {
            let w = names.iter().map(|n| ui.layout_text(n, ui.theme().text_size, None).size.x).fold(0.0, f32::max) + 32.0;
            ui.vertical_sized(w.min(ui.available_width() * 0.4), |ui| {
                for (k, name) in names.iter().enumerate() {
                    if ui.selectable(k == shown, name).clicked() {
                        chosen = k;
                    }
                }
            });
            let w = ui.available_width();
            ui.vertical_sized(w, |ui| {
                not_kept_ui(ui, key);
                clicked = parts_ui(ui, app, path, &tabs[shown].parts, &mut sets, control);
            });
        });
    } else {
        ui.tabs(&mut chosen, &names);
        not_kept_ui(ui, key);
        clicked = parts_ui(ui, app, path, &tabs[shown].parts, &mut sets, control);
    }
    *tab_sets += count(tabs);
    if chosen != shown {
        keep_tab(app, key, names[chosen.min(names.len() - 1)]);
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};

    fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        (app, dir)
    }

    /// The text of `text` outside its code (fenced blocks and `code` spans), where a tag would be read.
    fn outside_code(text: &str) -> String {
        crate::webui_md::mask_code(text).replace('\u{1}', "")
    }

    /// Every one of the app's own pages is in the page format: front matter with a title, segments, and no Web UI
    /// element or app component left outside code (an example in code is shown, not read).
    #[test]
    fn every_app_page_is_in_the_page_format_with_no_web_ui_tags() {
        let pages: Vec<_> = crate::assets::PAGES.iter().filter(|(name, _)| name.ends_with(".md")).collect();
        assert!(pages.len() >= 20, "the app's pages are built in");
        for (name, bytes) in pages {
            let text = String::from_utf8_lossy(bytes);
            assert!(text.starts_with("---\n"), "{name} starts with front matter");
            assert!(!page_format::is_legacy(&text), "{name} isn't in the format before");
            let page = page_format::parse(&text);
            assert!(!page.title.is_empty(), "{name} has a title");
            assert!(!page.segments.is_empty(), "{name} has segments");
            let outside = outside_code(&text);
            for tag in ["<webui-", "</webui-", "<app-", "</app-"] {
                assert!(!outside.contains(tag), "{name} has {tag} outside code");
            }
            // (Every tab set is closed, and every tab has a name)
            let read = read_text(&text);
            for segment in &read.segments {
                if let Segment::Parts(parts) = segment {
                    for part in crate::pages::every_part(parts) {
                        if let Part::Tabs { tabs, .. } = part {
                            assert!(tabs.iter().all(|t| !t.name.is_empty() && !t.parts.is_empty()), "{name}'s tabs have names and content");
                        }
                    }
                }
            }
        }
    }

    /// Help opens with its tabs, the first shown, and the tab chosen is kept: shown at once, and in the app's data,
    /// so help opens on it again (after a restart too).
    #[tokio::test(flavor = "multi_thread")]
    async fn help_opens_with_its_tabs_and_keeps_the_tab_chosen() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let (app, _dir) = app();
        let args = |value: Value| taskproxy::commands::Args::new(value).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", args(json!({}))).await.unwrap();
        let drawn = app.clone();
        let path = "d/help/variable_management.md";
        let mut h = Harness::new(move |ui| {
            help_ui(ui, &drawn, path, true);
        });
        h.set_size(fabric_ui::vec2(900.0, 3000.0)).step();
        assert!(h.query(Role::Heading, "Variable Management Help").is_some(), "{}", h.tree().dump());
        let first = h.get(Role::Tab, "Variable Scopes");
        assert_eq!(first.selected, Some(true));
        assert!(h.query(Role::Tab, "Environments").is_some() && h.query(Role::Tab, "Sync").is_some());
        assert!(!h.tree().dump().contains("<!--"), "no tab or segment line shows");
        h.click(Role::Tab, "Sync").step();
        assert_eq!(h.get(Role::Tab, "Sync").selected, Some(true));
        let key = format!("{path}#tabs1");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while taskproxy::shell_view::app_value(&app, TABS_KEY)[&key] != json!("Sync") {
            assert!(std::time::Instant::now() < deadline, "kept in the app's data");
            tokio::task::yield_now().await;
        }
        // Read back from the app's data alone (a restart)
        CHOSEN.with(|c| c.borrow_mut().clear());
        let tabs = vec![PageTab { name: String::from("Variable Scopes"), os: None, parts: Vec::new() }, PageTab { name: String::from("Sync"), os: None, parts: Vec::new() }];
        assert_eq!(chosen_tab(&app, &key, &tabs), 1);
        assert_eq!(chosen_tab(&app, "d/help/other.md#tabs1", &tabs), 0, "another tab set opens on its first");
    }

    /// Help's code shows with Copy and never Run, its titled blocks under their title, and its `{key:...}` say the
    /// keys bound now.
    #[test]
    fn help_code_has_copy_but_no_run_and_keys_are_filled() {
        let (app, _dir) = app();
        let mut h = Harness::new(move |ui| {
            help_ui(ui, &app, "d/help/page_guide.md", false);
        });
        h.set_size(fabric_ui::vec2(900.0, 8000.0)).step();
        h.click(Role::Tab, "Scripts & Variables").steps(2);
        let tree = h.tree().dump();
        assert!(h.query(Role::Button, "Copy code").is_some(), "{tree}");
        // (Its text names "Run scripts on")
        assert!(h.all(Role::Button).iter().all(|b| !b.label.starts_with("Run script")), "no Run in help: {tree}");
        assert!(!tree.contains("{key:"), "keys filled: {tree}");
        assert!(tree.contains("Variables in a script"), "a titled block shows its title: {tree}");
    }

    /// The page guide shows what it teaches as a page draws it: an emoji by name, a task's box, a callout, and tab
    /// sets inside its tab, across the top and down the side.
    #[test]
    fn the_page_guide_shows_what_it_teaches() {
        let (app, _dir) = app();
        let mut h = Harness::new(move |ui| {
            help_ui(ui, &app, "d/help/page_guide.md", false);
        });
        h.set_size(fabric_ui::vec2(900.0, 8000.0)).step();
        h.click(Role::Tab, "Markdown").steps(3);
        let tree = h.tree().dump();
        assert!(tree.contains('🚀'), "an emoji by name");
        assert!(tree.contains("CheckBox"), "a task's box: {tree}");
        assert!(tree.contains("Warning") && !tree.contains("Shows as:\n> [!WARNING]"), "a callout: {tree}");
        assert!(h.query(Role::Tab, "Linux").is_some(), "a tab set in a tab: {tree}");
        let (first, second) = (h.get(Role::ToggleButton, "Build").rect, h.get(Role::ToggleButton, "Test").rect);
        assert!(second.min.y >= first.max.y, "vertical tabs, one under the other: {first:?} {second:?}");
        h.click(Role::ToggleButton, "Test").steps(3);
        assert!(h.tree().dump().contains("Then run its tests."), "the tab chosen shows");
    }

    /// The page guide's split showing one side at a time has a button named for the other, which switches to it, however
    /// wide the page.
    #[test]
    fn the_page_guide_shows_a_split_switched_by_its_side_button() {
        let (app, _dir) = app();
        let mut h = Harness::new(move |ui| {
            help_ui(ui, &app, "d/help/page_guide.md", false);
        });
        h.set_size(fabric_ui::vec2(1400.0, 8000.0)).step();
        h.click(Role::Tab, "Layout").steps(3);
        let shows = |h: &Harness, text: &str| h.query(Role::Paragraph, text).is_some();
        assert!(shows(&h, "The script's steps.") && !shows(&h, "What it printed."), "{}", h.tree().dump());
        h.click(Role::Button, "Output").steps(3);
        assert!(shows(&h, "What it printed.") && !shows(&h, "The script's steps."));
        h.click(Role::Button, "Script").steps(3);
        assert!(shows(&h, "The script's steps."));
    }

    /// About draws as a page of text: its title for the header, its headings and text, and its links clicked.
    #[test]
    fn a_doc_page_draws_and_its_links_click() {
        assert_eq!(doc_title("/about").map(|t| t.0), Some(String::from("About Task Proxy")));
        assert!(doc_title("/first_run").is_none(), "pages with the app's controls are home's");
        assert!(doc_title("/nothing_here").is_none());
        let (app, _dir) = app();
        let mut h = Harness::new_state(
            move |ui, clicked: &mut Option<String>| {
                if let Some(url) = doc_ui(ui, &app, "/about") {
                    *clicked = Some(url);
                }
            },
            None,
        );
        h.set_size(fabric_ui::vec2(900.0, 3000.0)).step();
        assert!(h.query(Role::Heading, "What It Does").is_some(), "{}", h.tree().dump());
        assert!(h.query(Role::Button, "Edit segment").is_none() && h.query(Role::Button, "Save").is_none(), "read-only");
        h.click(Role::Link, "Contact").step();
        assert_eq!(h.state().as_deref(), Some("/contact"));
    }

    /// The first-run page draws the app's own controls where its blocks name them.
    #[test]
    fn the_apps_controls_are_drawn_where_their_blocks_are() {
        let (app, _dir) = app();
        let page = read("d/first_run.md", None).unwrap();
        assert_eq!(page.title, "Welcome to Task Proxy!");
        let mut h = Harness::new_state(
            move |ui, seen: &mut Vec<String>| {
                draw(ui, &app, "d/first_run.md", &page, &mut |_, name| seen.push(name.to_string()));
            },
            Vec::new(),
        );
        h.step();
        assert!(h.state().iter().any(|n| n == "security-key-setter"), "{:?}", h.state());
        assert!(!h.tree().dump().contains("taskproxy-app"), "the block itself never shows");
    }

    /// A tab chosen that couldn't be kept in the app's data says why under its tabs, until dismissed (2026-12-10: the
    /// failure was dropped, and the page opened on another tab next time).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tab_not_kept_says_why_under_its_tabs() {
        let (app, _dir) = app();
        // (A remote browser's screen that's gone: what it asks to keep is refused)
        let gone = app.for_browser("gone");
        let page = read_text("---\ntitle: Tabs\n---\n\n<!-- tabs -->\n<!-- tab: First -->\nIn the first.\n<!-- tab: Second -->\nIn the second.\n<!-- /tabs -->\n");
        let mut h = Harness::new(move |ui| {
            draw(ui, &gone, "test/not-kept.md", &page, &mut |_, _| {});
        });
        h.step();
        h.click(Role::Tab, "Second");
        crate::ui::settle(&mut h);
        h.get_label("In the second.");
        assert!(h.tree().dump().contains("The tab shown couldn't be kept for next time:"), "{}", h.tree().dump());
    }
}
