//! Settings' project icon chooser, as the web `app-project-icon` is: a project's icon (in the Current project heading,
//! and on each saved project's tile) opens a grid of the project's images, each named, with No icon first; the one
//! picked is saved in the project's `.taskproxy/Project.json` (`set_project_icon`), so everyone working on it sees it,
//! and every icon shown is read again. A press outside or Escape closes it.

use super::{Home, Incoming};
use fabric_ui::{Rect, Role, TextureId, Ui, vec2};
use serde_json::json;
use std::collections::HashMap;

/// A file's name, or its path when another image has the same name (`namesFor` in project-icon.js).
pub fn names_for(paths: &[String]) -> Vec<String> {
    let name = |path: &str| path.rsplit('/').next().unwrap_or(path).to_string();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for path in paths {
        *counts.entry(name(path)).or_default() += 1;
    }
    paths.iter().map(|path| if counts[&name(path)] > 1 { path.clone() } else { name(path) }).collect()
}

/// A project's images and the one it uses, once read, or why they couldn't be.
pub type Images = Result<(Vec<String>, Option<String>), String>;

/// The chooser open for one project.
#[derive(Default)]
pub struct Chooser {
    /// The project's path, and the icon under which it opened.
    pub project: String,
    pub anchor: Rect,
    /// Its images and the one it uses, once read (or why they couldn't be).
    pub images: Option<Images>,
    /// Each image's pixels once read, and its texture once drawn.
    pub decoded: HashMap<String, Option<fabric_ui::images::DecodedImage>>,
    pub shown: HashMap<String, Option<TextureId>>,
    /// Being saved.
    pub saving: bool,
}

const TILE: f32 = 96.0;
/// A tile's step across and down the grid (its name under it, and the gaps).
const STEP: (f32, f32) = (TILE + 8.0, TILE + 30.0);

/// Where the chooser for `count` tiles opens under (or over) its icon at `anchor`, in `window`: as tall as its tiles
/// up to the window's height, scrolling past that (a project of hundreds of pictures ran far off the window's bottom,
/// those there out of reach), and the grid's size inside it.
fn chooser_place(anchor: Rect, count: usize, window: Rect) -> (Rect, fabric_ui::Vec2) {
    let columns = 4.min(count).max(1);
    let rows = count.div_ceil(columns);
    let grid = vec2(columns as f32 * STEP.0, rows as f32 * STEP.1 + if count == 1 { 40.0 } else { 0.0 });
    let size = vec2(grid.x + 16.0, (grid.y + 16.0).min((window.height() - 8.0).max(STEP.1)));
    let mut at = vec2(anchor.min.x, anchor.max.y + 4.0);
    at.x = at.x.min(window.max.x - size.x).max(window.min.x);
    if at.y + size.y > window.max.y {
        at.y = (anchor.min.y - size.y - 4.0).max(window.min.y);
    }
    (Rect::from_min_size(at, size), grid)
}

impl Home {
    /// Opens the chooser for `project` under its icon at `anchor`, reading its images.
    pub(super) fn open_icon_chooser(&mut self, project: &str, anchor: Rect) {
        self.close_icon_chooser();
        self.chooser = Some(Chooser { project: project.to_string(), anchor, ..Default::default() });
        let asked = project.to_string();
        self.call("get_project_images", json!({ "project": project }), move |r| {
            Some(Incoming::IconImages(
                asked,
                r.map(|v| {
                    let images = v["images"].as_array().map(|l| l.iter().filter_map(|i| i.as_str().map(String::from)).collect()).unwrap_or_default();
                    (images, v["icon"].as_str().map(String::from))
                }),
            ))
        });
    }

    /// Closes the chooser, its pictures let go.
    pub(super) fn close_icon_chooser(&mut self) {
        if let Some(chooser) = self.chooser.take() {
            self.stale_textures.extend(chooser.shown.into_values().flatten());
        }
    }

    /// The project's images read: each one's pixels read off the window's thread.
    pub(super) fn icon_images(&mut self, project: String, result: Images) {
        let Some(chooser) = self.chooser.as_mut().filter(|c| c.project == project) else { return };
        if let Ok((images, _)) = &result {
            // (One after another on one thread for blocking work, each shown as it's read: a thread each, for a project
            // of hundreds of pictures, started hundreds at once)
            let (app, inbox, wake, project, images) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), project.clone(), images.clone());
            drop(taskproxy::app::spawn_blocking(move || {
                for path in images {
                    let image = taskproxy::shell_view::saved_project_image(&app, &project, &path).ok().and_then(|bytes| crate::widgets::decode_picture(&bytes));
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::IconPicture(project.clone(), path, image));
                    }
                    wake();
                }
            }));
        }
        chooser.images = Some(result);
    }

    pub(super) fn icon_picture(&mut self, project: String, path: String, image: Option<fabric_ui::images::DecodedImage>) {
        // (A picture already shown keeps its texture: one read for a chooser opened before this one would replace it,
        // and the texture it replaced would never be let go)
        if let Some(chooser) = self.chooser.as_mut().filter(|c| c.project == project && !c.shown.contains_key(&path)) {
            chooser.decoded.insert(path, image);
        }
    }

    /// Saves `icon` (None: no icon) as the project's, then reads every icon again.
    fn choose_icon(&mut self, project: &str, icon: Option<String>) {
        if let Some(chooser) = self.chooser.as_mut() {
            chooser.saving = true;
        }
        self.call("set_project_icon", json!({ "project": project, "icon": icon }), |r| Some(Incoming::IconSaved(r.err())));
    }

    /// An icon saved (or why it wasn't): the chooser closes, and the icons shown everywhere are read again.
    pub(super) fn icon_saved(&mut self, error: Option<String>) {
        self.close_icon_chooser();
        match error {
            Some(err) => self.note("projects", err, "danger"),
            None => {
                self.icons_changed = true;
                self.refresh();
            }
        }
    }

    /// The chooser's grid, over the page under its icon, while it's open.
    pub(super) fn icon_chooser_ui(&mut self, ui: &mut Ui) {
        let Some(chooser) = self.chooser.as_mut() else { return };
        // New pictures become textures
        for (path, image) in chooser.decoded.drain() {
            let texture = image.and_then(|image| ui.ctx().load_image(image.width, image.height, image.rgba));
            chooser.shown.insert(path, texture);
        }
        let theme = ui.theme().clone();
        let count = chooser.images.as_ref().and_then(|r| r.as_ref().ok()).map_or(0, |(images, _)| images.len()) + 1;
        let columns = 4.min(count).max(1);
        let (rect, grid_size) = chooser_place(chooser.anchor, count, ui.max_rect());
        // A press outside it, or Escape, closes it
        let input = ui.ctx().input();
        let pressed_outside = input.primary.pressed && input.pointer.is_some_and(|p| !rect.contains(p) && !chooser.anchor.contains(p));
        if pressed_outside || ui.consume_plain_key(fabric_ui::Key::Escape) {
            self.close_icon_chooser();
            return;
        }
        let (project, saving) = (chooser.project.clone(), chooser.saving);
        let images = chooser.images.clone();
        let shown = chooser.shown.clone();
        let mut picked: Option<Option<String>> = None;
        ui.floating_area("project icon chooser", rect, |ui| {
            ui.paint_rect(rect, theme.panel_bg, theme.radius);
            ui.paint_stroke(rect, theme.separator, theme.radius, 1.0);
            let inner = rect.expand(-8.0);
            let mut scroll = ui.child_ui_clipped(inner, fabric_ui::Direction::Vertical);
            let (list, current) = match &images {
                None => {
                    scroll.weak("Reading…");
                    return;
                }
                Some(Err(err)) => {
                    scroll.wrapped_label(err);
                    return;
                }
                Some(Ok((list, current))) => (list.clone(), current.clone()),
            };
            let names = names_for(&list);
            let mut tiles: Vec<(Option<String>, String)> = vec![(None, String::from("No icon"))];
            tiles.extend(list.iter().cloned().map(Some).zip(names));
            scroll.scroll_area("project icon tiles", inner.height(), |grid| {
                let origin = grid.allocate(grid_size).min;
                for (index, (path, name)) in tiles.iter().enumerate() {
                    let (col, row) = (index % columns, index / columns);
                    let tile = Rect::from_min_size(origin + vec2(col as f32 * STEP.0, row as f32 * STEP.1), vec2(TILE, TILE + 24.0));
                    let id = grid.make_id(("icon tile", index));
                    let r = grid.interact(tile, id, if saving { fabric_ui::Sense::HOVER } else { fabric_ui::Sense::CLICK });
                    let chosen = path == &current;
                    let bg = if chosen { theme.accent.alpha(0.25) } else if r.hovered { theme.text.alpha(0.08) } else { fabric_ui::Color::TRANSPARENT };
                    grid.paint_rect(tile, bg, theme.radius);
                    let picture = Rect::from_min_size(tile.min + vec2(12.0, 4.0), vec2(TILE - 24.0, TILE - 24.0));
                    match path {
                        None => crate::icons::paint(grid, "xmark", picture.expand(-14.0), theme.weak_text),
                        Some(p) => match shown.get(p) {
                            Some(Some(texture)) => grid.paint_image(*texture, picture, fabric_ui::Color::WHITE),
                            _ => grid.paint_rect(picture, theme.text.alpha(0.06), theme.radius),
                        },
                    }
                    // (One line under its picture, ended with "…" and named whole by its tooltip when longer: it wrapped
                    // over the tile below)
                    let (g, cut) = grid.layout_text_fitted(name, theme.text_size * 0.8, TILE - 4.0);
                    grid.paint_galley(vec2(tile.center().x - g.size.x / 2.0, picture.max.y + 4.0), &g, theme.text);
                    let node = grid.access(&r, Role::Button, name);
                    node.selected = Some(chosen);
                    if cut {
                        grid.tooltip(&r, name);
                    }
                    if r.clicked() && !chosen {
                        picked = Some(path.clone());
                    }
                }
            });
        });
        if let Some(icon) = picked {
            self.choose_icon(&project, icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_named_by_their_file_or_their_path_when_names_repeat() {
        let paths = ["assets/logo.svg", "public/logo.svg", "src/icon.png"].map(String::from);
        assert_eq!(names_for(&paths), ["assets/logo.svg", "public/logo.svg", "icon.png"]);
    }

    /// A project of hundreds of pictures opens the chooser within the window, its tiles scrolling in it, where it ran
    /// far past the window's bottom and its last tiles couldn't be reached; a few open it no taller than they need.
    #[test]
    fn the_chooser_stays_in_the_window_however_many_pictures() {
        let window = Rect::from_min_size(vec2(0.0, 0.0), vec2(1200.0, 800.0));
        let anchor = Rect::from_min_size(vec2(40.0, 100.0), vec2(48.0, 48.0));
        let (rect, grid) = chooser_place(anchor, 501, window);
        let inside = |r: Rect| window.contains(r.min) && window.contains(r.max);
        assert!(inside(rect), "in the window: {rect:?}");
        assert!(grid.y > rect.height(), "its tiles scroll in it");
        let (few, grid) = chooser_place(anchor, 3, window);
        assert!(inside(few) && few.height() >= grid.y, "{few:?} holds {grid:?}");
    }

    /// A picture read twice (the chooser opened again while the first reads were on their way) keeps the texture it
    /// has, never replacing it with one more that's never let go.
    #[test]
    fn a_picture_read_again_never_replaces_the_texture_shown() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut home = Home::new(app, std::sync::Arc::new(|| {}));
        let mut chooser = Chooser { project: String::from("/p"), ..Default::default() };
        chooser.shown.insert(String::from("logo.png"), Some(TextureId(7)));
        home.chooser = Some(chooser);
        let picture = || Some(fabric_ui::images::DecodedImage { width: 1, height: 1, rgba: vec![0, 0, 0, 255] });
        home.icon_picture(String::from("/p"), String::from("logo.png"), picture());
        assert!(home.chooser.as_ref().unwrap().decoded.is_empty(), "the texture shown is kept");
        home.icon_picture(String::from("/p"), String::from("icon.png"), picture());
        assert!(home.chooser.as_ref().unwrap().decoded.contains_key("icon.png"), "one not shown yet is taken");
    }
}
