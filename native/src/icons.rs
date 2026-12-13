//! Web UI's icons, drawn as `webui-icon` draws them: each named icon's `.webui` file from the services
//! (`web_icons`: kept in the data folder, read from cdn.myfi.ws once), and its piped form (`circle_check|backing`)
//! drawn with Fabric UI's `IconStyle`, in the theme's colours. One store for every screen, so an icon is read once.

use fabric_ui::widgets::Icon;
use fabric_ui::{Color, IconColors, IconSpec, Rect, Response, Role, Sense, Ui, vec2};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use taskproxy::app::AppCtx;

/// What `webui-icon` draws for an icon it can't find.
const NOT_FOUND: &str = "WEBUI-ICON-NOT-FOUND\nM0 -70Q25 -45 25 -45Q45 -25 45 -25Q70 0 70 0Q50 20 50 20Q25 45 25 45Q0 70 0 70Q-35 35 -35 35Q-70 0 -70 0Q-45 -25 -45 -25Q-25 -45 -25 -45Q0 -70 0 -70z";

enum State {
    Loading,
    Ready(Arc<Icon>),
}

#[derive(Default)]
struct Store {
    app: Option<AppCtx>,
    icons: HashMap<String, State>,
    /// Each screen's wake, held no longer than its screen (a remote browser's goes when its screen closes).
    wakes: Vec<std::sync::Weak<dyn Fn() + Send + Sync>>,
}

static STORE: LazyLock<Mutex<Store>> = LazyLock::new(Mutex::default);

/// Lets icons be read for `app`; `wake` is called when one has been, to draw again. Each window area calls it.
pub fn init(app: &AppCtx, wake: Arc<dyn Fn() + Send + Sync>) {
    if let Ok(mut store) = STORE.lock() {
        // (The desktop's context, never a remote browser's screen's, which goes when its screen does)
        if store.app.is_none() || app.browser_key().is_none() {
            store.app = Some(app.clone());
        }
        store.wakes.retain(|w| w.strong_count() > 0);
        store.wakes.push(Arc::downgrade(&wake));
    }
}

fn not_found() -> Arc<Icon> {
    static ICON: LazyLock<Arc<Icon>> = LazyLock::new(|| Arc::new(Icon::from_webui(NOT_FOUND).expect("the not-found icon reads")));
    ICON.clone()
}

/// Puts `text` (a `.webui` file, or None when there's none) as icon `name`.
fn settle(name: &str, text: Option<&str>) {
    let icon = text.and_then(|t| Icon::from_webui(t).ok()).map_or_else(not_found, Arc::new);
    let wakes = match STORE.lock() {
        Ok(mut store) => {
            store.icons.insert(name.to_string(), State::Ready(icon));
            store.wakes.retain(|w| w.strong_count() > 0);
            store.wakes.iter().filter_map(std::sync::Weak::upgrade).collect::<Vec<_>>()
        }
        Err(_) => return,
    };
    for wake in wakes {
        wake();
    }
}

/// Icon `name`'s paths: None until read (it's asked for the first time it's wanted), the not-found icon when it
/// can't be.
pub fn glyph(name: &str) -> Option<Arc<Icon>> {
    let app = {
        let mut store = STORE.lock().ok()?;
        match store.icons.get(name) {
            Some(State::Ready(icon)) => return Some(icon.clone()),
            Some(State::Loading) => return None,
            None => {}
        }
        if !taskproxy::services::web_icons::is_icon_name(name) {
            store.icons.insert(name.to_string(), State::Ready(not_found()));
            return Some(not_found());
        }
        store.icons.insert(name.to_string(), State::Loading);
        store.app.clone()
    };
    let name = name.to_string();
    match app {
        Some(app) => {
            taskproxy::app::spawn(async move {
                let text = taskproxy::services::web_icons::icon_definition(&app, &name).await.ok();
                settle(&name, text.as_deref());
            });
        }
        None => settle(&name, None),
    }
    None
}

/// Sets icon `name` as `text` has it, without reading it: for tests.
#[cfg(test)]
pub fn put(name: &str, text: &str) {
    settle(name, Some(text));
}

/// The colours `spec`'s icon is drawn in: its `theme` colour when it names one, otherwise `color`.
pub fn colors(ui: &Ui, spec: &IconSpec, color: Color) -> IconColors {
    let theme = ui.theme();
    let name = spec.style.theme.as_deref().unwrap_or_default();
    let named = crate::widgets::color(ui, name);
    let main = named.unwrap_or(color);
    // What a named colour's text is drawn in on it (Web UI's `-offset`)
    let offset = crate::widgets::offset(ui, name).unwrap_or(theme.panel_bg);
    // A count is filled with the colour and written in its offset (Web UI's `--theme-color-offset` behind
    // `--theme-color`, which a theme sets to the colour and its offset), info's without one
    let (count_bg, count_text) = match named {
        Some(main) => (main, offset),
        None => (
            crate::widgets::color(ui, "info").unwrap_or(theme.accent),
            crate::widgets::offset(ui, "info").unwrap_or(Color::WHITE),
        ),
    };
    IconColors { main, offset, count_bg, count_text }
}

/// Draws `spec` (an icon's piped form) filling `rect`, in `color` unless it names a theme colour; an `emoji-` name
/// as its emoji. Nothing while its icon is read.
pub fn paint(ui: &mut Ui, spec: &str, rect: Rect, color: Color) {
    let spec = IconSpec::parse(spec);
    if spec.name.is_empty() {
        return;
    }
    // An emoji, drawn as its character in the emoji font, filling the square
    if let Some(code) = spec.name.strip_prefix("emoji-") {
        if let Some(emoji) = taskproxy::shell_view::emoji(code) {
            let g = ui.layout_text(emoji, rect.height() * 0.8, None);
            ui.paint_galley(rect.center() - fabric_ui::vec2(g.size.x, g.size.y) * 0.5, &g, Color::WHITE);
        }
        return;
    }
    let Some(glyph) = glyph(&spec.name) else { return };
    let colors = colors(ui, &spec, color);
    ui.paint_styled_icon(&glyph, &spec.style, rect, &colors);
}

/// `paint` in `color` alone: a filled icon's inside the same colour as its outline, never mixed toward what's behind
/// it (Web UI's `fill` shades it), so one marked as in use stands out.
pub fn paint_solid(ui: &mut Ui, spec: &str, rect: Rect, color: Color) {
    let spec = IconSpec::parse(spec);
    let Some(glyph) = glyph(&spec.name) else { return };
    let colors = IconColors { main: color, offset: color, ..colors(ui, &spec, color) };
    ui.paint_styled_icon(&glyph, &spec.style, rect, &colors);
}

/// `button_tip` with its icon drawn solid in `color` when `solid` is Some (a script's star while it's a favorite).
pub fn button_tip_solid(ui: &mut Ui, spec: &str, size: f32, label: &str, tip: &str, solid: Option<Color>) -> Response {
    let Some(color) = solid else { return button_tip(ui, spec, size, label, tip) };
    let rect = ui.allocate(vec2(size, size));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let theme = ui.theme().clone();
    if r.hovered && r.enabled {
        ui.paint_rect(rect, theme.button.hovered.bg.alpha(0.5), theme.radius);
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    let pad = (size * 0.12).round();
    paint_solid(ui, spec, rect.expand(-pad), color);
    ui.access(&r, Role::Button, label);
    ui.tooltip(&r, tip);
    r
}

/// A button showing only `spec`'s icon, `size` points square, named `label` (and showing it as a tooltip), as the
/// web app's icon buttons are.
pub fn button(ui: &mut Ui, spec: &str, size: f32, label: &str) -> Response {
    button_tip(ui, spec, size, label, label)
}

/// `button`, with `tip` as its tooltip.
pub fn button_tip(ui: &mut Ui, spec: &str, size: f32, label: &str, tip: &str) -> Response {
    let rect = ui.allocate(vec2(size, size));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let theme = ui.theme().clone();
    if r.hovered && r.enabled {
        ui.paint_rect(rect, theme.button.hovered.bg.alpha(0.5), theme.radius);
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    let pad = (size * 0.12).round();
    paint(ui, spec, rect.expand(-pad), theme.text);
    ui.access(&r, Role::Button, label);
    ui.tooltip(&r, tip);
    r
}

/// How wide `labeled_button` draws `text` beside an icon `size` points square.
pub fn labeled_width(ui: &mut Ui, text: &str, size: f32) -> f32 {
    let theme = ui.theme().clone();
    size + ui.layout_text(text, theme.text_size, None).size.x + (size * 0.25).round() * 2.0
}

/// A header button: its icon, `size` points square, with `text` beside it, named `text`, and `tip` on hover.
pub fn labeled_button(ui: &mut Ui, spec: &str, size: f32, text: &str, tip: &str) -> Response {
    let w = labeled_width(ui, text, size);
    let rect = ui.allocate(vec2(w, size));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    let theme = ui.theme().clone();
    if r.hovered && r.enabled {
        ui.paint_rect(rect, theme.button.hovered.bg.alpha(0.5), theme.radius);
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    let pad = (size * 0.12).round();
    paint(ui, spec, Rect::from_min_size(rect.min, vec2(size, size)).expand(-pad), theme.text);
    let g = ui.layout_text(text, theme.text_size, None);
    ui.paint_galley(vec2(rect.min.x + size + (size * 0.12).round(), rect.center().y - g.size.y / 2.0), &g, theme.text);
    ui.access(&r, Role::Button, text);
    ui.tooltip(&r, tip);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Theme};

    #[test]
    fn a_theme_colour_is_used_and_its_offset_reads_on_it() {
        let mut harness = Harness::new(|ui| {
            let spec = IconSpec::parse("bell|theme:danger");
            let c = colors(ui, &spec, Color::BLACK);
            assert_eq!(Some(c.main), crate::widgets::color(ui, "danger"));
            assert_eq!(c.offset, Color::WHITE);
            let plain = colors(ui, &IconSpec::parse("bell"), Color::BLACK);
            assert_eq!(plain.main, Color::BLACK);
        });
        harness.ctx().theme = Theme::dark();
        harness.step();
    }

    /// The top-level arguments of a call whose text starts just after its `(`, up to its `)`.
    fn call_args(text: &str) -> Vec<String> {
        let (mut args, mut at, mut depth, mut quoted, mut escaped) = (Vec::new(), String::new(), 0i32, false, false);
        for c in text.chars() {
            if quoted {
                at.push(c);
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '"' => quoted = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => quoted = true,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth == 0 => break,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    args.push(std::mem::take(&mut at));
                    continue;
                }
                _ => {}
            }
            at.push(c);
        }
        args.push(at);
        args
    }

    /// Every icon the app's screens name in their code is one Web UI has: a name it hasn't (`arrow-left`, which it
    /// calls `arrow|rotate:180`) drew its not-found diamond, as the web view's Back and Forward did, 2026-12-11.
    #[test]
    fn every_icon_named_in_the_screens_is_one_web_ui_has() {
        // (Each call naming an icon, and which of its arguments is the icon)
        const CALLS: &[(&str, usize)] = &[("icons::button(", 1), ("icons::button_tip(", 1), ("icons::paint(", 1), ("Action::icon(", 1), ("widgets::icon_button(", 1), ("widgets::icon_only_button(", 1), ("widgets::nav_link(", 1), ("widgets::nav_group(", 1)];
        let mut files = vec![std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))];
        let (mut missing, mut checked) = (Vec::new(), 0);
        while let Some(path) = files.pop() {
            if path.is_dir() {
                files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            // (Tests draw stand-ins they put themselves)
            let code = text.split("#[cfg(test)]\nmod tests").next().unwrap_or_default();
            for (call, arg) in CALLS {
                for (at, _) in code.match_indices(call) {
                    // (An icon worked out by a call, its literals that call's arguments, is that call's to check)
                    let Some(given) = call_args(&code[at + call.len()..]).into_iter().nth(*arg).filter(|a| !a.contains('(')) else { continue };
                    for spec in given.split('"').skip(1).step_by(2) {
                        let name = IconSpec::parse(spec).name;
                        checked += 1;
                        if !taskproxy::services::web_icons::is_bundled(&name) {
                            missing.push(format!("{}: {spec}", path.file_name().unwrap().to_string_lossy()));
                        }
                    }
                }
            }
        }
        assert!(checked > 100, "only {checked} icons were found in the screens' code");
        assert!(missing.is_empty(), "icons Web UI hasn't: {missing:#?}");
    }

    /// A screen's wake is held only while its screen is: a remote browser's screens come and go, and each one's
    /// stayed in the store for good.
    #[test]
    fn a_screens_wake_goes_with_its_screen() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let held = Arc::downgrade(&wake);
        init(&app, wake);
        assert!(held.upgrade().is_none(), "not kept once its screen let it go");
        // One still held is woken when an icon arrives
        let woke = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let wake: Arc<dyn Fn() + Send + Sync> = {
            let woke = woke.clone();
            Arc::new(move || woke.store(true, std::sync::atomic::Ordering::SeqCst))
        };
        init(&app, wake.clone());
        put("test-wakes", "WEBUI-ICON-WAKES\nM0 0L10 10");
        assert!(woke.load(std::sync::atomic::Ordering::SeqCst));
    }

    #[test]
    fn a_bad_name_is_the_not_found_icon_without_asking() {
        assert_eq!(glyph("../x").as_deref(), Some(&*not_found()));
        put("test-bell", "WEBUI-ICON-BELL\nM0 0L10 10");
        assert_eq!(glyph("test-bell").map(|i| i.path_count()), Some(1));
        // (A file that isn't an icon is the not-found one)
        put("test-broken", "<html>");
        assert_eq!(glyph("test-broken").as_deref(), Some(&*not_found()));
    }

    #[test]
    fn an_icon_button_is_a_button_named_by_its_label() {
        put("test-save", "WEBUI-ICON-SAVE\nM0 0L10 10");
        let mut harness = Harness::new(|ui| {
            button(ui, "test-save|backing", 32.0, "Save");
        });
        harness.step();
        harness.click(Role::Button, "Save").step();
    }
}
