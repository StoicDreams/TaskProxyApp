//! Convert to Proxy Terminal, for a page's PowerShell blocks (a child of `pages.rs`): a block's PWSH label clicked
//! shows its translation (`proxsh`'s, through `shell_view::to_proxy`) in a second block beside it, or below it
//! where there's no room, with CANCEL at the left of its bar and CONVERT TO PROXY at the right. CONVERT TO PROXY makes the block a
//! ` ```proxsh ` block in the page's markdown, its title or the rest of its info line kept, and leaves the page unsaved
//! until its own Save; a block that can't be translated shows each problem with its line, and CONVERT TO PROXY is off. Only
//! in the page's own view, never in a segment's editor's preview.

use super::Pages;
use fabric_ui::Ui;

/// A PowerShell block being converted: the page, its segment and place among the page's code blocks (from 1, as
/// `parts_ui` numbers them), its code, and its translation or each problem with its line.
pub struct Converting {
    page: String,
    segment: usize,
    index: usize,
    code: String,
    result: Result<String, Vec<String>>,
}

/// `segment` with its `index`th fenced block (from 1, found as `parts` finds them), whose code is `code`, made a
/// ` ```proxsh ` block of `proxy`: its fence, indent and the rest of its info line (its title) kept. None when that
/// block isn't there with that code (the page changed meanwhile).
pub fn with_proxy_block(segment: &str, index: usize, code: &str, proxy: &str) -> Option<String> {
    let lines: Vec<&str> = segment.lines().collect();
    let mut found = 0;
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        let trimmed = line.trim_start();
        let fence: String = trimmed.chars().take_while(|c| *c == '`' || *c == '~').collect();
        if fence.len() < 3 || !fence.chars().all(|c| fence.starts_with(c)) {
            at += 1;
            continue;
        }
        let close = (at + 1..lines.len()).find(|&j| lines[j].trim_start().starts_with(&fence) && lines[j].trim().chars().all(|c| fence.starts_with(c)));
        let end = close.unwrap_or(lines.len());
        found += 1;
        if found < index {
            at = end + 1;
            continue;
        }
        if lines[at + 1..end].join("\n") != code {
            return None;
        }
        let indent = &line[..line.len() - trimmed.len()];
        let info = &trimmed[fence.len()..];
        let spaced = info.len() - info.trim_start().len();
        let (language, _) = fabric_ui::widgets::fence_info(info);
        let rest = &info[spaced + language.len()..];
        let mut out: Vec<String> = lines[..at].iter().map(|l| l.to_string()).collect();
        out.push(format!("{indent}{fence}{}proxsh{rest}", &info[..spaced]));
        out.extend(proxy.trim_end_matches(['\n', '\r']).lines().map(|l| if l.is_empty() { String::new() } else { format!("{indent}{l}") }));
        match close {
            Some(close) => out.extend(lines[close..].iter().map(|l| l.to_string())),
            None => out.push(format!("{indent}{fence}")),
        }
        let mut text = out.join("\n");
        if segment.ends_with('\n') {
            text.push('\n');
        }
        return Some(text);
    }
    None
}

impl Pages {
    /// Whether block `index` of the segment drawn, with `code`, is being converted (its translation shown beside it).
    pub(super) fn converting_here(&self, index: usize, code: &str) -> bool {
        let (Some(segment), Some(c), Some(l)) = (self.shown_segment, &self.converting, &self.loaded) else { return false };
        c.page == l.id && c.segment == segment && c.index == index && c.code == code
    }

    /// A PowerShell block's PWSH clicked: it's translated, and shown beside it.
    pub(super) fn convert(&mut self, index: usize, code: &str) {
        let (Some(segment), Some(l)) = (self.shown_segment, &self.loaded) else { return };
        let result = taskproxy::shell_view::to_proxy(code);
        self.converting = Some(Converting { page: l.id.clone(), segment, index, code: code.to_string(), result });
    }

    /// The translation beside its block: CANCEL at the left of its bar and CONVERT TO PROXY at the right, then the Proxy
    /// Terminal version, or why it can't be one in an alert, with CONVERT TO PROXY off.
    pub(super) fn convert_ui(&mut self, ui: &mut Ui) {
        let Some(result) = self.converting.as_ref().map(|c| c.result.clone()) else { return };
        let mut cancel = false;
        let tip = if result.is_ok() { "Put this Proxy Terminal version in the page in place of the PowerShell block; Save the page to keep it" } else { "This block can't be converted to Proxy Terminal" };
        let action = crate::code_block::TagAction { name: "Convert to Proxy", tip, enabled: result.is_ok() };
        let (_, save) = crate::code_block::bar_with(ui, "", "save proxy", None, Some(action), |row| {
            cancel = crate::code_block::bar_button(row, "Cancel", "Cancel", "Close this without changing the page");
        });
        match &result {
            Ok(proxy) => {
                let tokens = self.highlights.tokens(&crate::code_block::block_path("proxsh"), proxy);
                crate::code_block::lines(ui, proxy, tokens);
            }
            Err(problems) => {
                crate::widgets::alert(ui, &format!("Proxy Terminal can't run this block yet:\n{}", problems.join("\n")), "danger", false);
            }
        }
        if cancel {
            self.converting = None;
        } else if save {
            self.save_proxy();
        }
    }

    /// CONVERT TO PROXY: the block made a ` ```proxsh ` block in the page, which is then unsaved until Save.
    fn save_proxy(&mut self) {
        let Some(c) = self.converting.take() else { return };
        let Ok(proxy) = &c.result else { return };
        // (Its place in its own segment: blocks are numbered in the page's order)
        let local = c.index.saturating_sub(self.code_starts.get(c.segment).copied().unwrap_or_default());
        let Some(l) = self.loaded.as_mut().filter(|l| l.id == c.page) else { return };
        match l.now.segments.get(c.segment).and_then(|segment| with_proxy_block(segment, local, &c.code, proxy)) {
            Some(text) => {
                l.now.segments[c.segment] = text;
                self.changed_now();
            }
            None => self.note = Some((String::from("The block changed since it was converted: convert it again."), "warning")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use serde_json::json;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use taskproxy::app::AppCtx;
    use taskproxy::commands::Args;
    use taskproxy::shell_view::ScriptLanguage;

    /// The block chosen by its place and code is made a proxy block, its title, indent and what's around it kept; one
    /// whose code changed isn't touched.
    #[test]
    fn a_block_is_made_a_proxsh_block_with_its_title_kept() {
        let segment = "First:\n\n```pwsh\nWrite-Host one\n```\n\nThen:\n\n````PowerShell:Deploy the site\n$Name = 'a'\n````\n\nAfter.";
        assert_eq!(
            with_proxy_block(segment, 2, "$Name = 'a'", "let name = 'a'\n").as_deref(),
            Some("First:\n\n```pwsh\nWrite-Host one\n```\n\nThen:\n\n````proxsh:Deploy the site\nlet name = 'a'\n````\n\nAfter.")
        );
        assert_eq!(with_proxy_block("- Step:\n  ```ps1 run it\n  dir\n  ```\n", 1, "  dir", "ls\n\necho done").as_deref(), Some("- Step:\n  ```proxsh run it\n  ls\n\n  echo done\n  ```\n"));
        assert_eq!(with_proxy_block(segment, 1, "Write-Host changed", "x"), None);
        assert_eq!(with_proxy_block(segment, 3, "", "x"), None);
    }

    /// A project with page `p` holding `markdown`, opened and drawn.
    async fn page_shown(markdown: &str) -> (tempfile::TempDir, std::path::PathBuf, Rc<RefCell<Pages>>, Harness<'static>) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/p.md"), markdown).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let pages = Rc::new(RefCell::new(Pages::new(app, Arc::new(|| {}))));
        pages.borrow_mut().open("p");
        let drawn = pages.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1400.0, 1000.0));
        wait(&mut harness, "the page read", || pages.borrow().loaded.is_some()).await;
        crate::ui::settle(&mut harness);
        (dir, root, pages, harness)
    }

    async fn wait(harness: &mut Harness<'_>, what: &str, done: impl Fn() -> bool) {
        let started = Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", harness.tree().dump());
            harness.step();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        crate::ui::settled(harness).await;
    }

    fn segments(pages: &Rc<RefCell<Pages>>) -> Vec<String> {
        pages.borrow().loaded.as_ref().unwrap().now.segments.clone()
    }

    /// PWSH clicked shows the block's translation beside it; CANCEL closes it with the page as it was; CONVERT TO PROXY
    /// makes the block a proxy block with its title, the page unsaved until Save writes it. Its variable, lower case
    /// once converted, still binds the page's input named `ProjectName`.
    #[tokio::test(flavor = "multi_thread")]
    async fn pwsh_clicked_shows_the_proxy_version_and_save_proxy_makes_the_block_proxy_until_the_page_is_saved() {
        let segment = "```taskproxy-input\nvariable: ProjectName\nlabel: Project\n```\n\nDeploy:\n\n```pwsh:Deploy the site\n$ProjectName = 'demo'\nWrite-Host \"Deploying $ProjectName\"\n```";
        let (_dir, root, pages, mut h) = page_shown(&format!("---\ntitle: \"Dev\"\n---\n\n{segment}\n")).await;
        let before = segments(&pages);
        assert!(h.query(Role::Button, "Convert to Proxy").is_none());
        h.click(Role::Button, "Convert to Proxy Terminal").step();
        h.step();
        assert!(h.tree().dump().contains("let projectname = \\\"demo\\\""), "the translation shows: {}", h.tree().dump());
        assert!(h.query(Role::Button, "Convert to Proxy").is_some_and(|b| !b.disabled));
        assert!(h.query(Role::Button, "Run script: Deploy the site").is_some(), "the PowerShell block stays beside it");
        // CANCEL: closed, nothing changed
        h.click(Role::Button, "Cancel").step();
        h.step();
        assert!(h.query(Role::Button, "Convert to Proxy").is_none());
        assert_eq!(segments(&pages), before);
        assert!(!pages.borrow().changed());
        // CONVERT TO PROXY: a proxy block with its title, unsaved
        h.click(Role::Button, "Convert to Proxy Terminal").step();
        h.step();
        h.click(Role::Button, "Convert to Proxy").step();
        h.step();
        let now = segments(&pages)[0].clone();
        assert!(now.contains("```proxsh:Deploy the site\n# proxsh: powershell\nlet projectname = \"demo\"\n"), "{now}");
        assert!(!now.contains("```pwsh"), "{now}");
        assert!(pages.borrow().changed(), "unsaved until Save");
        assert!(h.query(Role::Button, "Convert to Proxy").is_none());
        assert!(std::fs::read_to_string(root.join(".taskproxy/pages/p.md")).unwrap().contains("```pwsh:Deploy the site"), "not written yet");
        // Its variable binds the page's ProjectName, whatever its case
        h.focus(Role::TextInput, "Project");
        h.type_text("Shop");
        h.step();
        let script = "let projectname = \"demo\"";
        assert_eq!(pages.borrow().page_values(script, ScriptLanguage::Proxy), json!({ "projectname": "Shop" }));
        wait(&mut h, "the proxy block filled with the page's value", || preview_has(&pages, "Shop")).await;
        // Save writes it
        h.click(Role::Button, "Save").step();
        let file = root.join(".taskproxy/pages/p.md");
        wait(&mut h, "saved", || !pages.borrow().changed() && std::fs::read_to_string(&file).unwrap().contains("```proxsh:Deploy the site")).await;
    }

    /// A script shows the values as they are now: an answer asked for with an earlier value, coming last, is left (a
    /// name typed quickly ended as "Sho" for "Shop"), and a project's variable changed is shown at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_shows_the_newest_values_whatever_order_the_answers_come_in() {
        let code = "$Name = 'demo'\nWrite-Host $Name";
        let (_dir, _root, pages, mut h) = page_shown(&format!("---\ntitle: \"Dev\"\n---\n\nRun:\n\n```pwsh\n{code}\n```\n")).await;
        let shows = |value: &str| pages.borrow().previews.iter().any(|(key, masked)| key.starts_with("pwsh\n") && masked.contains(&format!("$Name = '{value}'")));
        pages.borrow_mut().set_value("Name", "Sho");
        let round = pages.borrow().preview_round;
        pages.borrow_mut().set_value("Name", "Shop");
        wait(&mut h, "filled with the value set last", || shows("Shop")).await;
        let script = pages.borrow().previews.keys().find(|key| key.starts_with("pwsh\n")).cloned().unwrap();
        pages.borrow_mut().receive(super::super::Incoming::Preview { round, script, masked: String::from("$Name = 'Sho'") });
        assert!(shows("Shop"), "{:?}", pages.borrow().previews);
        // A project's variable, for one the page has no value for
        pages.borrow_mut().values.clear();
        let app = pages.borrow().app.clone();
        let project = taskproxy::shell_view::open_project(&app).unwrap().id;
        let patch = Args::new(json!({ "id": project, "patch": { "set": { "Name": "Store" } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", patch).await.unwrap();
        wait(&mut h, "filled with the project's value", || shows("Store")).await;
    }

    /// Whether the proxy block's preview, as the page asked for it, is filled with `value`.
    fn preview_has(pages: &Rc<RefCell<Pages>>, value: &str) -> bool {
        pages.borrow().previews.iter().any(|(key, masked)| key.starts_with("proxsh\n") && masked.contains(&format!("let projectname = \"{value}\"")))
    }

    /// A block that can't be translated shows each problem with its line in an alert, and CONVERT TO PROXY is off.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_block_that_cant_be_translated_says_why_and_save_proxy_is_off() {
        let (_dir, _root, pages, mut h) = page_shown("---\ntitle: \"Dev\"\n---\n\nTest:\n\n```pwsh\nWrite-Host 'a'\nGet-AzVM\n```\n").await;
        h.click(Role::Button, "Convert to Proxy Terminal").step();
        h.step();
        assert!(h.tree().dump().contains("Line 2: the cmdlet Get-AzVM isn't translated"), "{}", h.tree().dump());
        assert!(h.query(Role::Button, "Convert to Proxy").is_some_and(|b| b.disabled));
        let before = segments(&pages);
        h.click(Role::Button, "Convert to Proxy").step();
        h.step();
        assert_eq!(segments(&pages), before);
        assert!(!pages.borrow().changed());
    }

    /// While a segment is edited, its editor's preview has no conversion: PWSH is only a label there.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_edited_segments_preview_converts_nothing() {
        let (_dir, _root, pages, mut h) = page_shown("---\ntitle: \"Dev\"\n---\n\nRun:\n\n```pwsh\nWrite-Host hi\n```\n").await;
        assert!(h.query(Role::Button, "Convert to Proxy Terminal").is_some());
        pages.borrow_mut().editing.insert(0);
        h.step();
        h.step();
        assert!(h.query(Role::Button, "Convert to Proxy Terminal").is_none(), "{}", h.tree().dump());
    }

    /// A block in a later segment converts in its own segment: blocks are numbered in the page's order, and its place
    /// in its segment is found from that (2026-12-10).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_block_in_a_later_segment_converts_in_its_own_segment() {
        let (_dir, _root, pages, mut h) = page_shown("---\ntitle: \"Dev\"\n---\n\nFirst:\n\n```pwsh\nWrite-Host one\n```\n\n<!-- segment -->\n\nSecond:\n\n```pwsh\nWrite-Host two\n```\n").await;
        let converts: Vec<_> = h.all(Role::Button).into_iter().filter(|b| b.label == "Convert to Proxy Terminal").collect();
        assert_eq!(converts.len(), 2, "{}", h.tree().dump());
        h.click_at(converts[1].rect.center()).step();
        h.step();
        h.click(Role::Button, "Convert to Proxy").step();
        h.step();
        let now = segments(&pages);
        assert!(now[0].contains("```pwsh") && now[1].contains("```proxsh"), "{now:?} {:?}", pages.borrow().note);
    }
}
