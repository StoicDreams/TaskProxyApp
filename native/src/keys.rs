//! The keymap (the Tasks page's "Keymap manager"): Task Proxy's shortcuts as named actions with default bindings, in
//! FabricUI's `Keymap` that every context holds (`apply`, from `look::apply`, so remote screens go by this computer's
//! bindings too). People change them on Settings' **Keymap** tab: a binding pressed to set it (chords too), more than
//! one, removed, reset, ready-made sets (VS Code's, JetBrains'), a conflict said before it's saved with Swap or Cancel,
//! keys the system or terminal programs keep warned about, and the whole keymap exported and imported as a file.
//! Kept in app data (`app-keymap`), per person, never with a project. Tooltips and help show the bindings now
//! (`label`, `fill_keys`).

use fabric_ui::keymap::{Action, Binding, KeyChord};
use fabric_ui::{InputEvent, Key, Role, Ui};
use serde_json::{Value, json};
use std::collections::HashMap;
use taskproxy::app::AppCtx;

/// Where the bindings set are kept.
pub const KEY: &str = "app-keymap";

/// Task Proxy's actions, beside the code editor's (`fabric_ui::widgets::code_editor::actions`).
pub fn actions() -> Vec<Action> {
    let mut list = vec![
        Action::new("save", "Save", "everywhere", &["Ctrl+S"]),
        Action::new("list.moveUp", "Move Up (a focused segment, page or item)", "everywhere", &["Alt+Up"]),
        Action::new("list.moveDown", "Move Down (a focused segment, page or item)", "everywhere", &["Alt+Down"]),
        Action::new("tools.toggle", "Open or Close Tools", "everywhere", &[]),
        Action::new("tools.terminals", "Open Terminals", "everywhere", &["Ctrl+`"]),
        Action::new("files.find", "Find", "files", &["Ctrl+F"]),
        Action::new("files.replace", "Replace", "files", &["Ctrl+H"]),
        Action::new("files.findNext", "Find Next", "files", &["F3"]),
        Action::new("files.findPrevious", "Find Previous", "files", &["Shift+F3"]),
        Action::new("files.goToLine", "Go to Line", "files", &["Ctrl+G"]),
        Action::new("files.goToSymbol", "Go to Symbol", "files", &["Ctrl+Shift+O"]),
        Action::new("search.open", "Search", "everywhere", &["Ctrl+Shift+F"]),
        Action::new("ai.guide", "AI Guide", "everywhere", &["Ctrl+Shift+I"]),
        Action::new("files.definition", "Go to Definition", "files", &["F12"]),
        Action::new("files.references", "Find References", "files", &["Shift+F12"]),
        Action::new("files.back", "Go Back", "files", &["Alt+Left"]),
        Action::new("files.forward", "Go Forward", "files", &["Alt+Right"]),
        Action::new("files.renameSymbol", "Rename Symbol", "files", &["F2"]),
        Action::new("files.format", "Format Document", "files", &["Shift+Alt+F"]),
        Action::new("files.wordWrap", "Word Wrap", "files", &["Alt+Z"]),
        Action::new("remote.releaseKeys", "Give the Keys Back (from another computer's screen)", "remote", &["Shift+Escape"]),
    ];
    list.extend(fabric_ui::widgets::code_editor::actions());
    list
}

/// A scope as people read it.
pub fn scope_name(scope: &str) -> &str {
    match scope {
        "everywhere" => "Everywhere",
        "files" => "Files",
        "editor" => "Code editor",
        "remote" => "Another computer's screen",
        other => other,
    }
}

/// Ready-made sets: their names, and the bindings each gives in place of Task Proxy's.
pub const PRESETS: [&str; 3] = ["Task Proxy", "VS Code", "JetBrains"];

fn preset(name: &str) -> HashMap<String, Vec<String>> {
    let pairs: &[(&str, &[&str])] = match name {
        // (VS Code's bindings for the actions it shares: mostly Task Proxy's own)
        "VS Code" => &[("files.back", &["Alt+Left"]), ("files.forward", &["Alt+Right"]), ("tools.toggle", &["Ctrl+J"]), ("editor.redo", &["Ctrl+Y", "Ctrl+Shift+Z"])],
        "JetBrains" => &[
            ("files.find", &["Ctrl+F"]),
            ("files.replace", &["Ctrl+R"]),
            ("files.goToLine", &["Ctrl+G"]),
            ("files.goToSymbol", &["Ctrl+F12"]),
            ("search.open", &["Ctrl+Shift+F"]),
            ("files.definition", &["Ctrl+B"]),
            ("files.references", &["Alt+F7"]),
            ("files.back", &["Ctrl+Alt+Left"]),
            ("files.forward", &["Ctrl+Alt+Right"]),
            ("files.renameSymbol", &["Shift+F6"]),
            ("files.format", &["Ctrl+Alt+L"]),
            ("tools.terminals", &["Alt+F12"]),
            ("editor.redo", &["Ctrl+Shift+Z"]),
            ("editor.addNextMatch", &["Alt+J"]),
            ("editor.selectAllMatches", &["Ctrl+Alt+Shift+J"]),
            ("editor.fold", &["Ctrl+-"]),
            ("editor.unfold", &["Ctrl+="]),
            ("editor.foldAll", &["Ctrl+Shift+-"]),
            ("editor.unfoldAll", &["Ctrl+Shift+="]),
        ],
        _ => &[],
    };
    pairs.iter().map(|(id, b)| (id.to_string(), b.iter().map(|b| b.to_string()).collect())).collect()
}

/// Keys the system or the window manager keeps, or that terminal programs need, and why.
pub fn reserved(binding: &Binding, scope: &str) -> Option<&'static str> {
    let label = binding.to_string();
    let first = binding.0.first().map(|c| KeyChord { mods: c.mods, key: c.key }.label(false)).unwrap_or_default();
    match first.as_str() {
        "Alt+F4" | "Alt+Tab" | "Ctrl+Alt+Delete" | "Alt+Shift+Tab" => Some("Your system keeps these keys, so Task Proxy may never see them."),
        "Ctrl+Alt+T" | "Ctrl+Alt+Left" | "Ctrl+Alt+Right" | "Ctrl+Alt+Up" | "Ctrl+Alt+Down" if scope != "editor" => Some("Many Linux desktops keep these keys (a terminal, or switching workspaces)."),
        "Ctrl+C" | "Ctrl+D" | "Ctrl+Z" | "Ctrl+\\" if scope == "everywhere" && label == first => Some("Programs in Terminals need these keys (stopping, ending input), so they'd stop reaching them."),
        "Ctrl+Q" | "Ctrl+W" | "Ctrl+H" | "Ctrl+M" if cfg!(target_os = "macos") && scope == "everywhere" => Some("macOS keeps these keys (Cmd+Q quits, Cmd+W closes, Cmd+H hides, Cmd+M minimizes)."),
        _ => None,
    }
}

/// Actions renamed since bindings were kept for them: (old id, new id).
const RENAMED: [(&str, &str); 1] = [("files.searchAll", "search.open")];

/// A keymap's bindings by action, read from `value`'s `bindings`, a renamed action's moved to its new id (unless the
/// new one has its own).
fn bindings_in(value: &Value) -> Result<HashMap<String, Vec<String>>, serde_json::Error> {
    let mut bindings: HashMap<String, Vec<String>> = serde_json::from_value(value["bindings"].clone())?;
    for (old, new) in RENAMED {
        if let Some(keys) = bindings.remove(old) {
            bindings.entry(new.to_string()).or_insert(keys);
        }
    }
    Ok(bindings)
}

/// The bindings kept (`app-keymap`): those set in place of their defaults, by action.
#[cfg(test)]
pub fn kept(app: &AppCtx) -> HashMap<String, Vec<String>> {
    let value = taskproxy::shell_view::app_value(app, KEY);
    bindings_in(&value).unwrap_or_default()
}

/// Keymap saves sent and not landed yet, by app (`AppCtx::turns`, each app's own): while any are, `apply` leaves the
/// bindings set here as they are, so an earlier save landing can't put back what it held over a newer change (Alt+F
/// set, then Alt+R: the first save landing undid Alt+R, and a change made then saved the keymap without it).
static SAVING: std::sync::LazyLock<std::sync::Mutex<HashMap<usize, usize>>> = std::sync::LazyLock::new(Default::default);

fn app_id(app: &AppCtx) -> usize {
    std::sync::Arc::as_ptr(&app.turns()) as usize
}

/// One keymap save of an app's on its way, counted until it lands (or is dropped unsent).
struct Saving(usize);

impl Saving {
    fn begin(app: &AppCtx) -> Saving {
        let id = app_id(app);
        if let Ok(mut saving) = SAVING.lock() {
            *saving.entry(id).or_default() += 1;
        }
        Saving(id)
    }

    /// Whether any of `app`'s keymap saves are on their way.
    fn any(app: &AppCtx) -> bool {
        SAVING.lock().is_ok_and(|saving| saving.get(&app_id(app)).is_some_and(|n| *n > 0))
    }
}

impl Drop for Saving {
    fn drop(&mut self) {
        if let Ok(mut saving) = SAVING.lock()
            && let Some(n) = saving.get_mut(&self.0)
        {
            *n = n.saturating_sub(1);
            if *n == 0 {
                saving.remove(&self.0);
            }
        }
    }
}

/// Gives the context's keymap Task Proxy's actions (once) and the bindings kept, when they change (not while a
/// change made here is still being saved: it shows as made until its save lands).
pub fn apply(ui: &mut Ui, app: &AppCtx) {
    use std::hash::{Hash, Hasher};
    if ui.ctx().keymap.is_empty() {
        for action in actions() {
            ui.ctx().keymap.register(action);
        }
    }
    if Saving::any(app) {
        return;
    }
    let value = taskproxy::shell_view::app_value(app, KEY);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.to_string().hash(&mut h);
    let key = h.finish() | 1;
    if ui.ctx().keymap.applied != key {
        let custom = bindings_in(&value).unwrap_or_default();
        ui.ctx().keymap.set_custom(&custom);
        ui.ctx().keymap.applied = key;
    }
}

/// `id`'s binding as people write it on this system ("Ctrl+F"), for tooltips, or None when unbound.
pub fn label(ui: &mut Ui, id: &str) -> Option<String> {
    ui.ctx().keymap.label(id)
}

/// `text` with " (Ctrl+F)" after it, when `id` is bound: a button's tooltip.
pub fn tip(ui: &mut Ui, text: &str, id: &str) -> String {
    match label(ui, id) {
        Some(keys) => format!("{text} ({keys})"),
        None => text.to_string(),
    }
}

/// Help's `{key:files.find}` written as that action's binding now ("Ctrl+F", or "no key" when unbound), so help never
/// says a changed binding wrongly.
pub fn fill_keys(text: &str, keymap: &fabric_ui::Keymap) -> String {
    if !text.contains("{key:") {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("{key:") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 5..];
        match after.find('}') {
            Some(end) => {
                let id = &after[..end];
                let bindings = keymap.bindings(id);
                let mac = cfg!(target_os = "macos");
                out.push_str(&if bindings.is_empty() { String::from("no key") } else { bindings.iter().map(|b| b.label(mac)).collect::<Vec<_>>().join(" or ") });
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[at..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// Whether `id` is pressed in `input` (its key, with exactly its modifiers), for a screen that reads the frame's input
/// itself (another computer's screen, which sends every other key on).
pub fn pressed_in(keymap: &fabric_ui::Keymap, id: &str, input: &fabric_ui::UiInput) -> Option<Key> {
    keymap.bindings(id).iter().filter(|b| b.0.len() == 1).find_map(|b| {
        let c = b.0[0];
        (input.modifiers.matches(c.mods) && input.events.contains(&InputEvent::Key(c.key))).then_some(c.key)
    })
}

/// A keymap file, as Export writes it, read back: its bindings by action, each read; why not.
pub fn read_file(text: &str) -> Result<HashMap<String, Vec<String>>, String> {
    let value: Value = serde_json::from_str(text).map_err(|err| format!("That isn't a keymap file: {err}"))?;
    let bindings = bindings_in(&value).map_err(|_| String::from("That isn't a keymap file: it has no bindings."))?;
    for (id, list) in &bindings {
        if let Some(bad) = list.iter().find(|b| Binding::parse(b).is_none()) {
            return Err(format!("{id}'s binding \"{bad}\" can't be read."));
        }
    }
    Ok(bindings)
}

/// A keymap file read (its bindings by action), or why not.
type Imported = Result<HashMap<String, Vec<String>>, String>;

/// A binding being set on the Keymap tab: for which action, which of its bindings it replaces (None: a new one), the
/// keys pressed so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recording {
    pub id: String,
    pub replaces: Option<usize>,
    pub chords: Vec<KeyChord>,
}

/// A binding that another action of the same place has: said before it's saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Conflict {
    pub recording: Recording,
    pub binding: Binding,
    pub others: Vec<String>,
}

/// The Keymap tab's state.
#[derive(Default)]
pub struct KeymapTab {
    pub filter: String,
    pub recording: Option<Recording>,
    pub conflict: Option<Conflict>,
    pub note: Option<(String, &'static str)>,
    preset: usize,
    inbox: std::sync::Arc<std::sync::Mutex<Vec<Imported>>>,
    /// Whether the keymap syncs with your computers (`sync_status`'s `settings`), once read, and why a switch was
    /// refused.
    pub synced: std::sync::Arc<std::sync::Mutex<(Option<bool>, Option<String>)>>,
    synced_asked: bool,
    /// The table's sorting, by a column.
    sort: Option<fabric_ui::widgets::TableSort>,
    /// Reset All asking first.
    pub confirm_reset: bool,
    /// Draws the window again once an answer arrives.
    wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

impl KeymapTab {
    /// The tab, drawn again by `wake` once an answer it asked for arrives.
    pub fn new(wake: std::sync::Arc<dyn Fn() + Send + Sync>) -> KeymapTab {
        KeymapTab { wake: Some(wake), ..KeymapTab::default() }
    }

    /// The waker to call once an answer has been kept (none for a tab made with `default`).
    fn waker(&self) -> impl Fn() + Send + 'static {
        let wake = self.wake.clone();
        move || {
            if let Some(wake) = &wake {
                wake();
            }
        }
    }

    /// Saves the bindings set (`custom`) with the app, in order with other changes.
    fn save(app: &AppCtx, custom: HashMap<String, Vec<String>>) {
        let args = json!({ "patch": { "set": { KEY: { "bindings": custom } } }, "screen": "native-keymap" });
        let app = app.clone();
        let saving = Saving::begin(&app);
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _saving = saving;
            if let Ok(args) = taskproxy::commands::Args::new(args) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
            }
        });
    }

    /// Asks whether the keymap syncs, or switches it (`on`), keeping the answer in `synced`.
    fn ask_sync(&self, app: &AppCtx, on: Option<bool>) {
        let (app, synced, wake) = (app.clone(), self.synced.clone(), self.waker());
        crate::ui::spawn_command(app.turns(), false, async move {
            let (name, args) = match on {
                Some(on) => ("sync_set", json!({ "scope": "app", "name": KEY, "on": on })),
                None => ("sync_status", json!({})),
            };
            let Ok(args) = taskproxy::commands::Args::new(args) else { return };
            let answer = taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await;
            if let Ok(mut synced) = synced.lock() {
                match (on, answer) {
                    (Some(on), Ok(_)) => *synced = (Some(on), None),
                    // (Refused: back as it was, saying why)
                    (Some(on), Err(err)) => *synced = (Some(!on), Some(err)),
                    (None, Ok(status)) => synced.0 = Some(status["settings"][KEY].as_bool().unwrap_or(false)),
                    (None, Err(_)) => {}
                }
            }
            wake();
        });
    }

    /// Sync with Your Computers: the keymap carried between your computers approved for sync (Remote Connections),
    /// as synced variables are. Not on a remote screen.
    fn sync_ui(&mut self, ui: &mut Ui, app: &AppCtx) {
        if crate::remote_screens::is_remote() {
            return;
        }
        if !self.synced_asked {
            self.synced_asked = true;
            self.ask_sync(app, None);
        }
        let (shown, refused) = self.synced.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let Some(mut on) = shown else { return };
        if ui.toggle(&mut on, "Sync this keymap with your computers").changed() {
            *self.synced.lock().unwrap_or_else(|e| e.into_inner()) = (Some(on), None);
            self.ask_sync(app, Some(on));
        }
        if let Some(err) = refused
            && crate::widgets::alert(ui, &err, "warning", true)
        {
            self.synced.lock().unwrap_or_else(|e| e.into_inner()).1 = None;
        }
        ui.small("Your computers approved for sync, in Tools, Account, under Remote Connections, get the same shortcuts when they switch this on too.");
    }

    /// Sets the keymap's bindings and keeps them, at once (this frame's keymap too).
    fn set_all(ui: &mut Ui, app: &AppCtx, custom: HashMap<String, Vec<String>>) {
        ui.ctx().keymap.set_custom(&custom);
        Self::save(app, custom);
    }

    /// Changes `id`'s bindings and keeps the keymap.
    fn set_one(ui: &mut Ui, app: &AppCtx, id: &str, bindings: Vec<Binding>) {
        ui.ctx().keymap.set(id, bindings);
        let custom = ui.ctx().keymap.custom();
        Self::save(app, custom);
    }

    /// The keys pressed while a binding is set: a first key, then a second for a chord, or Done.
    fn record_keys(&mut self, ui: &mut Ui) -> Option<Binding> {
        let recording = self.recording.as_mut()?;
        let input = ui.ctx().input().clone();
        let key = input.events.iter().find_map(|e| match e {
            InputEvent::Key(k) => Some(*k),
            _ => None,
        })?;
        ui.ctx().consume_key(key);
        // (Escape alone cancels, a chord's second key too: it was taken as the chord's end, binding "Ctrl+K Escape")
        if key == Key::Escape && input.modifiers == fabric_ui::Modifiers::NONE {
            self.recording = None;
            return None;
        }
        recording.chords.push(KeyChord::new(input.modifiers, key));
        (recording.chords.len() == 2).then(|| Binding(recording.chords.clone()))
    }

    /// Saves `binding` for the recording's action, or says what else has it first.
    fn finish(&mut self, ui: &mut Ui, app: &AppCtx, recording: Recording, binding: Binding) {
        let scope = ui.ctx().keymap.action(&recording.id).map(|a| a.scope.clone()).unwrap_or_default();
        let mut others = ui.ctx().keymap.conflicts(&recording.id, &scope, &binding);
        // (Keys two actions share by default are meant to: Save's Ctrl+S and the code editor's Save File, whose own
        // comes first in the editor. Pressing an action's own default again isn't a clash with them)
        let keymap = &ui.ctx().keymap;
        let own_default = keymap.action(&recording.id).is_some_and(|a| a.defaults.contains(&binding));
        others.retain(|o| !(own_default && keymap.action(o).is_some_and(|a| a.defaults.contains(&binding))));
        if !others.is_empty() {
            self.conflict = Some(Conflict { recording, binding, others });
            return;
        }
        Self::put(ui, app, &recording, binding);
    }

    /// Puts `binding` in the recording's place among its action's bindings, and keeps it.
    fn put(ui: &mut Ui, app: &AppCtx, recording: &Recording, binding: Binding) {
        let mut list = ui.ctx().keymap.bindings(&recording.id);
        match recording.replaces {
            Some(i) if i < list.len() => list[i] = binding,
            _ => list.push(binding),
        }
        list.dedup();
        Self::set_one(ui, app, &recording.id, list);
    }

    /// The conflict answered: Swap gives the others the binding it replaces (or none), and this action the new one.
    fn swap(ui: &mut Ui, app: &AppCtx, conflict: &Conflict) {
        let old = conflict.recording.replaces.and_then(|i| ui.ctx().keymap.bindings(&conflict.recording.id).get(i).cloned());
        for other in &conflict.others {
            let mut list: Vec<Binding> = ui.ctx().keymap.bindings(other).into_iter().filter(|b| b != &conflict.binding && !(b.0.len() != conflict.binding.0.len() && b.0[0] == conflict.binding.0[0])).collect();
            if let Some(old) = &old {
                list.push(old.clone());
            }
            ui.ctx().keymap.set(other, list);
        }
        Self::put(ui, app, &conflict.recording, conflict.binding.clone());
    }

    /// Settings' Keymap tab.
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx) {
        apply(ui, app);
        for imported in std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner())) {
            match imported {
                Ok(custom) => {
                    Self::set_all(ui, app, custom);
                    self.note = Some((String::from("Keymap imported."), "success"));
                }
                Err(err) => self.note = Some((err, "danger")),
            }
        }
        // The header: Export and Import (only on the computer itself, never a dialog on its desktop for a remote
        // browser) at the right
        let mut actions = vec![crate::widgets::Action::icon("Export", "upload", "")];
        if !crate::remote_screens::is_remote() {
            actions.push(crate::widgets::Action::icon("Import", "download", ""));
        }
        let pressed = crate::layout::screen_header(ui, "Keymap", Some("Change Task Proxy's keyboard shortcuts. Click a binding to change it (press the new keys; a second key makes a chord, as Ctrl+K Ctrl+0), add another, remove one, or reset. They're kept for you, never with a project. Ctrl is Cmd on macOS."), &actions);
        if pressed[0].clicked() {
            self.export(ui, app);
        }
        if pressed.get(1).is_some_and(|r| r.clicked()) {
            self.import();
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        // The toolbar: a ready-made set at the left; Reset All (asking first), then Use This Set at the right
        let preset_at = &mut self.preset;
        let (_, pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                ui.combo("Ready-made set", preset_at, &PRESETS);
            },
            &[crate::widgets::Action::icon("Reset All", "refresh", ""), crate::widgets::Action::icon("Use This Set", "check", "primary")],
        );
        if pressed[1].clicked() {
            Self::set_all(ui, app, preset(PRESETS[self.preset]));
            self.note = Some((format!("Using {}'s bindings.", PRESETS[self.preset]), "success"));
        }
        if pressed[0].clicked() {
            self.confirm_reset = true;
        }
        if self.confirm_reset {
            let mut open = true;
            let answer = ui.confirm_dialog(&mut open, "Reset All Shortcuts", "Put every shortcut back to its default? The keys you've set are forgotten.", "Reset All", "Cancel");
            if answer == Some(true) {
                Self::set_all(ui, app, HashMap::new());
                self.note = Some((String::from("Every binding is back to its default."), "success"));
            }
            if answer.is_some() || !open {
                self.confirm_reset = false;
            }
        }
        self.sync_ui(ui, app);
        ui.text_edit(&mut self.filter, "Find an action or key");
        // Keys pressed while a binding is being set
        if let Some(binding) = self.record_keys(ui)
            && let Some(recording) = self.recording.take()
        {
            self.finish(ui, app, recording, binding);
        }
        let filter = self.filter.trim().to_lowercase();
        let actions: Vec<Action> = ui.ctx().keymap.actions().to_vec();
        let mut act: Option<(String, &'static str, Option<usize>)> = None;
        // A table: the action, where it works, its keys (each changed by clicking it, removed by its ×), and its
        // Add (and Done and Cancel while keys are being pressed) and Reset
        let mut rows: Vec<(Action, Vec<Binding>, Vec<String>)> = actions
            .iter()
            .map(|a| {
                let bindings = ui.ctx().keymap.bindings(&a.id);
                let labels: Vec<String> = bindings.iter().map(|b| b.label(cfg!(target_os = "macos"))).collect();
                (a.clone(), bindings, labels)
            })
            .filter(|(a, _, labels)| filter.is_empty() || a.name.to_lowercase().contains(&filter) || scope_name(&a.scope).to_lowercase().contains(&filter) || labels.iter().any(|l| l.to_lowercase().contains(&filter)))
            .collect();
        if let Some(sort) = &self.sort {
            rows.sort_by(|x, y| match sort.column.as_str() {
                "where" => scope_name(&x.0.scope).cmp(scope_name(&y.0.scope)).then(x.0.name.cmp(&y.0.name)),
                "keys" => x.2.join(" ").cmp(&y.2.join(" ")).then(x.0.name.cmp(&y.0.name)),
                _ => x.0.name.cmp(&y.0.name),
            });
            if sort.direction == fabric_ui::SortDirection::Descending {
                rows.reverse();
            }
        }
        let width = ui.available_width() - ui.theme().scrollbar_width - 6.0;
        let (where_w, actions_w) = (150.0, 210.0);
        let rest = (width - where_w - actions_w).max(320.0);
        let columns = [
            fabric_ui::widgets::Column::new("action", "Action", (rest * 0.45).max(180.0)),
            fabric_ui::widgets::Column::new("where", "Where", where_w),
            fabric_ui::widgets::Column::new("keys", "Keys", (rest * 0.55).max(200.0)),
            fabric_ui::widgets::Column::new("change", "", actions_w).unsortable(),
        ];
        // (As tall as its rows: Settings draws its tabs in a place far taller than the window and scrolls the page,
        // so the height left there was screens of empty rows; the header, the gap under it and a sideways
        // scrollbar's room on top)
        let theme = ui.theme();
        let height = (theme.row_height + 2.0 + theme.item_spacing.y + theme.scrollbar_width + rows.len() as f32 * theme.row_height + 4.0).max(240.0);
        let mut selection = fabric_ui::widgets::Selection::new();
        let mut sort = self.sort.take();
        let recording_now = self.recording.clone();
        ui.table("keymap", fabric_ui::widgets::ListOptions::new("Keyboard shortcuts", rows.len()).height(height).not_selectable(), &columns, &mut sort, &mut selection, |ui, cell| {
            let Some((a, bindings, labels)) = rows.get(cell.row) else { return };
            let recording = recording_now.as_ref().filter(|r| r.id == a.id);
            match cell.column {
                0 => {
                    crate::terminals::bold_label(ui, &a.name);
                }
                1 => {
                    ui.weak(scope_name(&a.scope));
                }
                2 => {
                    crate::widgets::small(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (i, label) in labels.iter().enumerate() {
                                let now = recording.filter(|r| r.replaces == Some(i)).map(|r| match r.chords.first() {
                                    Some(c) => format!("{} … (a second key, or Done)", c.label(cfg!(target_os = "macos"))),
                                    None => String::from("Press keys…"),
                                });
                                let r = ui.push_id(("key", i), |ui| crate::widgets::button(ui, now.as_deref().unwrap_or(label), if now.is_some() { "primary" } else { "secondary" }));
                                ui.tooltip(&r, &format!("Change {label} for {}", a.name));
                                if r.clicked() {
                                    act = Some((a.id.clone(), "change", Some(i)));
                                }
                                if ui.push_id(("remove", i), |ui| crate::icons::button_tip(ui, "xmark", 22.0, &format!("Remove {label} from {}", a.name), "Remove this binding")).clicked() {
                                    act = Some((a.id.clone(), "remove", Some(i)));
                                }
                            }
                            if bindings.is_empty() {
                                ui.weak("No key");
                            }
                            // (A key the system or Task Proxy keeps for itself: said on its warning)
                            let warnings: Vec<String> = bindings.iter().filter_map(|b| reserved(b, &a.scope).map(|why| format!("{}: {why}", b.label(cfg!(target_os = "macos"))))).collect();
                            if !warnings.is_empty() {
                                let r = crate::widgets::badge(ui, "!", "warning");
                                ui.tooltip(&r, &warnings.join("\n"));
                                ui.access(&r, Role::Label, &warnings.join(" "));
                            }
                        });
                    });
                }
                _ => {
                    crate::widgets::small(ui, |ui| {
                        ui.horizontal(|ui| {
                            let adding = recording.filter(|r| r.replaces.is_none()).map(|r| match r.chords.first() {
                                Some(c) => format!("{} …", c.label(cfg!(target_os = "macos"))),
                                None => String::from("Press keys…"),
                            });
                            let r = crate::widgets::button(ui, adding.as_deref().unwrap_or("Add"), if adding.is_some() { "primary" } else { "success" });
                            ui.access(&r, Role::Button, &format!("Add a key to {}", a.name));
                            if r.clicked() {
                                act = Some((a.id.clone(), "add", None));
                            }
                            if recording.is_some() {
                                if crate::widgets::button(ui, "Done", "primary").clicked() {
                                    act = Some((a.id.clone(), "done", None));
                                }
                                if crate::widgets::button(ui, "Cancel", "secondary").clicked() {
                                    act = Some((a.id.clone(), "cancel", None));
                                }
                            }
                            if *bindings != a.defaults {
                                let r = crate::widgets::button(ui, "Reset", "warning");
                                ui.access(&r, Role::Button, &format!("Reset {}", a.name));
                                if r.clicked() {
                                    act = Some((a.id.clone(), "reset", None));
                                }
                            }
                        });
                    });
                }
            }
        });
        self.sort = sort;
        match act {
            Some((id, "change", at)) => self.recording = Some(Recording { id, replaces: at, chords: Vec::new() }),
            Some((id, "add", _)) => self.recording = Some(Recording { id, replaces: None, chords: Vec::new() }),
            Some((id, "remove", Some(at))) => {
                let mut list = ui.ctx().keymap.bindings(&id);
                if at < list.len() {
                    list.remove(at);
                }
                Self::set_one(ui, app, &id, list);
            }
            Some((id, "reset", _)) => {
                ui.ctx().keymap.reset(&id);
                let custom = ui.ctx().keymap.custom();
                Self::save(app, custom);
            }
            Some((_, "done", _)) => {
                if let Some(recording) = self.recording.take()
                    && !recording.chords.is_empty()
                {
                    let binding = Binding(recording.chords.clone());
                    self.finish(ui, app, recording, binding);
                }
            }
            Some((_, "cancel", _)) => self.recording = None,
            _ => {}
        }
        if let Some(conflict) = self.conflict.clone() {
            let names: Vec<String> = conflict.others.iter().map(|o| {
                let a = ui.ctx().keymap.action(o).cloned();
                a.map_or_else(|| o.clone(), |a| format!("{} ({})", a.name, scope_name(&a.scope)))
            }).collect();
            let mut open = true;
            let keys = conflict.binding.label(cfg!(target_os = "macos"));
            if let Some(swap) = ui.confirm_dialog(&mut open, "Key Already Used", &format!("{keys} is already {}. Swap: it does this now, and {} gets this action's old key, if it had one.", names.join(", "), if names.len() == 1 { "that" } else { "those" }), "Swap", "Cancel") {
                if swap {
                    Self::swap(ui, app, &conflict);
                }
                self.conflict = None;
            } else if !open {
                self.conflict = None;
            }
        }
    }

    /// Saves the keymap as a file where the person chooses.
    fn export(&mut self, ui: &mut Ui, app: &AppCtx) {
        let custom = ui.ctx().keymap.custom();
        let text = serde_json::to_string_pretty(&json!({ "keymap": "Task Proxy", "bindings": custom })).unwrap_or_default();
        let headers = HashMap::from([(String::from("x-export-title"), crate::pages::bar::encode_component("Task Proxy Keymap")), (String::from("x-export-kind"), String::from("json"))]);
        let (app, inbox, wake) = (app.clone(), self.inbox.clone(), self.waker());
        taskproxy::app::spawn(async move {
            if let Err(err) = taskproxy::commands::from_window(&app, crate::host::WINDOW, "export_save", taskproxy::commands::Args::raw(text.into_bytes(), headers)).await
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(Err(format!("The keymap couldn't be saved: {err}")));
                drop(inbox);
                wake();
            }
        });
    }

    /// Reads a keymap file the person chooses.
    fn import(&mut self) {
        let (inbox, wake) = (self.inbox.clone(), self.waker());
        taskproxy::app::spawn(async move {
            let Some(file) = rfd::AsyncFileDialog::new().set_title("Import a keymap").add_filter("Keymap", &["json"]).pick_file().await else { return };
            let read = String::from_utf8(file.read().await).map_err(|_| String::from("That isn't a keymap file.")).and_then(|t| read_file(&t));
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(read);
            }
            wake();
        });
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Modifiers, Role};

    #[test]
    fn every_action_has_a_name_a_scope_and_readable_defaults() {
        let list = actions();
        let mut ids = std::collections::HashSet::new();
        for a in &list {
            assert!(ids.insert(a.id.clone()), "{} twice", a.id);
            assert!(!a.name.is_empty());
        }
        // (Every default written was read)
        assert_eq!(list.iter().find(|a| a.id == "editor.foldAll").unwrap().defaults[0].to_string(), "Ctrl+K Ctrl+0");
        for name in PRESETS {
            for (id, bindings) in preset(name) {
                assert!(ids.contains(&id), "{name}'s {id}");
                assert!(bindings.iter().all(|b| Binding::parse(b).is_some()), "{name}'s {id}: {bindings:?}");
            }
        }
    }

    #[test]
    fn help_says_the_bindings_as_they_are_now() {
        let mut keymap = fabric_ui::Keymap::default();
        for a in actions() {
            keymap.register(a);
        }
        let mac = cfg!(target_os = "macos");
        let ctrl = if mac { "Cmd" } else { "Ctrl" };
        assert_eq!(fill_keys("Press **{key:files.find}** to find.", &keymap), format!("Press **{ctrl}+F** to find."));
        keymap.set("files.find", vec![Binding::parse("Alt+F").unwrap(), Binding::parse("F6").unwrap()]);
        assert_eq!(fill_keys("{key:files.find}", &keymap), format!("{} or F6", if mac { "Option+F" } else { "Alt+F" }));
        assert_eq!(fill_keys("{key:tools.toggle}", &keymap), "no key");
        assert_eq!(fill_keys("no keys here {key:broken", &keymap), "no keys here {key:broken");
    }

    /// A button's tooltip says its action's keys as they're bound now.
    #[test]
    fn tooltips_say_the_keys_bound_now() {
        let mut said = Vec::new();
        let mut ctx = fabric_ui::Context::new();
        ctx.fonts.set_system_fonts(false);
        for a in actions() {
            ctx.keymap.register(a);
        }
        ctx.keymap.set("save", vec![Binding::parse("F9").unwrap()]);
        ctx.run(fabric_ui::UiInput::default(), fabric_ui::Rect::from_min_size(fabric_ui::vec2(0.0, 0.0), fabric_ui::vec2(100.0, 100.0)), |ui| {
            said.push(tip(ui, "Save", "save"));
            said.push(tip(ui, "Open or Close Tools", "tools.toggle"));
        });
        assert_eq!(said, ["Save (F9)", "Open or Close Tools"]);
    }

    #[test]
    fn some_keys_are_warned_about() {
        assert!(reserved(&Binding::parse("Alt+F4").unwrap(), "files").is_some());
        assert!(reserved(&Binding::parse("Ctrl+C").unwrap(), "everywhere").is_some(), "terminal programs need it");
        assert!(reserved(&Binding::parse("Ctrl+C").unwrap(), "files").is_none());
        assert!(reserved(&Binding::parse("Ctrl+Shift+P").unwrap(), "everywhere").is_none());
    }

    #[test]
    fn an_exported_keymap_is_read_back_and_a_bad_one_says_why() {
        let text = serde_json::to_string(&json!({ "keymap": "Task Proxy", "bindings": { "files.find": ["Alt+F"] } })).unwrap();
        assert_eq!(read_file(&text).unwrap()["files.find"], ["Alt+F"]);
        assert!(read_file("{}").is_err());
        assert!(read_file(r#"{"bindings": {"files.find": ["Hyper+F"]}}"#).unwrap_err().contains("Hyper+F"));
    }

    /// On the Keymap tab a binding is changed by pressing the new keys, kept with the app, said when another
    /// action has it (Swap gives that one the old keys), and reset.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_binding_is_changed_by_pressing_it_kept_swapped_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(KeymapTab::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app));
        h.set_size(fabric_ui::vec2(1200.0, 4000.0)).step();
        let ctrl_f = if cfg!(target_os = "macos") { "Cmd+F" } else { "Ctrl+F" };
        // Find's Ctrl+F, changed to Alt+F
        h.click(Role::Button, ctrl_f).step();
        h.shortcut(Modifiers::ALT, Key::F).step();
        h.click(Role::Button, "Done").step();
        h.step();
        let started = std::time::Instant::now();
        while kept(&app).get("files.find").map(|b| b.as_slice()) != Some(&[String::from("Alt+F")][..]) {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "kept with the app: {:?}", kept(&app));
            h.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        // Replace's Ctrl+H set to Alt+F: Find has it, so it's asked first; Swap gives Find Replace's old Ctrl+H
        let ctrl_h = if cfg!(target_os = "macos") { "Cmd+H" } else { "Ctrl+H" };
        h.click(Role::Button, ctrl_h).step();
        h.shortcut(Modifiers::ALT, Key::F).step();
        h.click(Role::Button, "Done").step();
        h.steps(2);
        h.get(Role::AlertDialog, "Key Already Used");
        h.click(Role::Button, "Swap").steps(2);
        assert_eq!(h.ctx().keymap.bindings("files.replace"), vec![Binding::parse("Alt+F").unwrap()]);
        assert_eq!(h.ctx().keymap.bindings("files.find"), vec![Binding::parse("Ctrl+H").unwrap()]);
        // Reset All asks first, then puts every default back
        h.click(Role::Button, "Reset All").steps(2);
        h.get(Role::AlertDialog, "Reset All Shortcuts");
        let confirm = h.all(Role::Button).into_iter().rfind(|b| b.label == "Reset All").expect("the question's Reset All");
        h.click_at(confirm.rect.center()).steps(2);
        assert_eq!(h.ctx().keymap.bindings("files.find"), vec![Binding::parse("Ctrl+F").unwrap()]);
        assert!(fabric_ui::keymap::scopes_meet("everywhere", "files"));
    }

    /// The modifiers a window gives for the shortcut key held: off macOS, Ctrl is both the command key and Control.
    fn ctrl_held() -> Modifiers {
        Modifiers { command: true, ctrl: !cfg!(target_os = "macos"), ..Modifiers::NONE }
    }

    /// Ctrl+S pressed on the Keymap tab is recorded as the "Ctrl+S" written in the defaults (Control held with it says
    /// nothing more off macOS): pressed for another action it's Save's, asked first; pressed for Save it's Save's own
    /// default again, nothing kept in its place.
    #[test]
    fn ctrl_s_pressed_is_saves_default_and_conflicts_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(KeymapTab::default()));
        let drawn = tab.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &app));
        h.set_size(fabric_ui::vec2(1200.0, 4000.0)).step();
        let ctrl_s = if cfg!(target_os = "macos") { "Cmd+S" } else { "Ctrl+S" };
        // For Open or Close Tools: Save has it
        h.click(Role::Button, "Add a key to Open or Close Tools").step();
        h.shortcut(ctrl_held(), Key::S).step();
        h.click(Role::Button, "Done").steps(2);
        let conflict = tab.borrow().conflict.clone().expect("asked first");
        assert_eq!(conflict.binding, Binding::parse("Ctrl+S").unwrap());
        assert!(conflict.others.iter().any(|o| o == "save"), "{:?}", conflict.others);
        h.get(Role::AlertDialog, "Key Already Used");
        h.click(Role::Button, "Cancel").steps(2);
        assert!(h.ctx().keymap.bindings("tools.toggle").is_empty(), "cancelled: nothing set");
        // For Save itself: its own default, nothing kept in its place
        h.click(Role::Button, ctrl_s).step();
        h.shortcut(ctrl_held(), Key::S).step();
        h.click(Role::Button, "Done").steps(2);
        assert!(tab.borrow().conflict.is_none());
        assert_eq!(h.ctx().keymap.bindings("save"), vec![Binding::parse("Ctrl+S").unwrap()]);
        assert!(!h.ctx().keymap.custom().contains_key("save"), "the default, not a binding set in its place");
    }

    /// Escape stops setting a binding, after a chord's first key too (it was taken as the chord's second key).
    #[test]
    fn escape_stops_setting_a_binding_after_a_chords_first_key() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(KeymapTab::default()));
        let drawn = tab.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &app));
        h.set_size(fabric_ui::vec2(1200.0, 4000.0)).step();
        h.click(Role::Button, "Add a key to Open or Close Tools").step();
        h.shortcut(Modifiers::COMMAND, Key::K).step();
        assert_eq!(tab.borrow().recording.as_ref().map(|r| r.chords.len()), Some(1));
        h.press(Key::Escape).steps(2);
        assert!(tab.borrow().recording.is_none(), "stopped");
        assert!(tab.borrow().conflict.is_none());
        assert!(h.ctx().keymap.bindings("tools.toggle").is_empty(), "nothing set");
    }

    /// A keymap save landing while a newer change is still on its way doesn't put back what it held: the bindings set
    /// here show as set until every save has landed.
    #[test]
    fn a_save_landing_never_undoes_a_newer_binding() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut ctx = fabric_ui::Context::new();
        ctx.fonts.set_system_fonts(false);
        let frame = |ctx: &mut fabric_ui::Context| ctx.run(fabric_ui::UiInput::default(), fabric_ui::Rect::from_min_size(fabric_ui::vec2(0.0, 0.0), fabric_ui::vec2(100.0, 100.0)), |ui| apply(ui, &app));
        frame(&mut ctx);
        // Find set to Alt+F, then Replace to Alt+R: the second save still on its way when the first lands
        ctx.keymap.set("files.find", vec![Binding::parse("Alt+F").unwrap()]);
        ctx.keymap.set("files.replace", vec![Binding::parse("Alt+R").unwrap()]);
        let on_its_way = Saving::begin(&app);
        let args = taskproxy::commands::Args::new(json!({ "patch": { "set": { KEY: { "bindings": { "files.find": ["Alt+F"] } } } }, "screen": "test" })).unwrap();
        taskproxy::app::block_on(taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", args)).unwrap();
        frame(&mut ctx);
        assert_eq!(ctx.keymap.bindings("files.replace"), vec![Binding::parse("Alt+R").unwrap()], "the newer change stays");
        // Once it lands, the keymap is as kept
        let args = taskproxy::commands::Args::new(json!({ "patch": { "set": { KEY: { "bindings": { "files.find": ["Alt+F"], "files.replace": ["Alt+R"] } } } }, "screen": "test" })).unwrap();
        taskproxy::app::block_on(taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", args)).unwrap();
        drop(on_its_way);
        frame(&mut ctx);
        assert_eq!(ctx.keymap.bindings("files.replace"), vec![Binding::parse("Alt+R").unwrap()]);
        assert_eq!(ctx.keymap.bindings("files.find"), vec![Binding::parse("Alt+F").unwrap()]);
    }

    /// The shortcuts are a table: the action, where it works and its keys, sorted by a column when its header is clicked.
    #[test]
    fn the_shortcuts_are_a_table_sorted_by_a_column() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(KeymapTab::default()));
        let drawn = tab.clone();
        let mut h = Harness::new(move |ui| {
            apply(ui, &app);
            drawn.borrow_mut().ui(ui, &app)
        });
        h.set_size(fabric_ui::vec2(1400.0, 4000.0)).step();
        h.step();
        h.get(Role::Table, "Keyboard shortcuts");
        h.click(Role::ColumnHeader, "Where").step();
        assert_eq!(tab.borrow().sort.as_ref().map(|s| s.column.as_str()), Some("where"));
        h.get(Role::Button, "Add a key to Search");
    }

    /// Settings draws its tabs in a very tall place (the page scrolls instead): the table ends at its last row, not
    /// at the bottom of that place, or the page went on scrolling for screens of empty columns (2026-12-09). So it
    /// ends where it does whatever room it's given.
    #[test]
    fn the_shortcuts_table_ends_at_its_last_row() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(KeymapTab::default()));
        let room = std::rc::Rc::new(std::cell::Cell::new(10_000.0_f32));
        let (drawn, given) = (tab.clone(), room.clone());
        let mut h = Harness::new(move |ui| {
            // (As Settings' content: a child as tall as home's)
            let at = ui.cursor();
            let mut c = ui.child_ui(fabric_ui::Rect::from_min_size(at, fabric_ui::vec2(1200.0, given.get())), fabric_ui::Direction::Vertical);
            drawn.borrow_mut().ui(&mut c, &app);
        });
        h.set_size(fabric_ui::vec2(1400.0, 12_000.0)).step();
        // (Whether the keymap is synced has been read: its switch, above the table, moves it down)
        crate::ui::settle(&mut h);
        let table = h.get(Role::Table, "Keyboard shortcuts").rect;
        let rows = h.all(Role::Row);
        let last = rows.iter().map(|r| r.rect.max.y).fold(f32::MIN, f32::max);
        assert_eq!(rows.len(), h.ctx().keymap.actions().len() + 1, "every action's row is drawn, and the header");
        assert!(table.max.y >= last, "every row in the table");
        // Given twice the room, it ends in the same place
        room.set(20_000.0);
        h.set_size(fabric_ui::vec2(1400.0, 22_000.0)).steps(2);
        assert_eq!(h.get(Role::Table, "Keyboard shortcuts").rect.max.y, table.max.y, "the table ends at its rows, not the room given");
    }

    /// A remote browser's screen offers no Import: its file dialog would open on this computer's desktop.
    #[test]
    fn a_browsers_screen_has_no_import() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let shown = |remote: bool| {
            let app = app.clone();
            std::thread::spawn(move || {
                if remote {
                    crate::remote_screens::testing_mark_remote();
                }
                let tab = std::rc::Rc::new(std::cell::RefCell::new(KeymapTab::default()));
                let mut h = Harness::new(move |ui| tab.borrow_mut().ui(ui, &app));
                h.set_size(fabric_ui::vec2(1200.0, 4000.0)).step();
                (h.query(Role::Button, "Import").is_some(), h.query(Role::Button, "Export").is_some())
            })
            .join()
            .unwrap()
        };
        assert_eq!(shown(false), (true, true));
        assert_eq!(shown(true), (false, true));
    }

    /// The Sync switch shows whether the keymap syncs with your computers, and switches it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_keymap_is_switched_to_sync_with_your_computers() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::play_sync_computer(&app, "Studio PC").unwrap();
        let tab = std::rc::Rc::new(std::cell::RefCell::new(KeymapTab::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app));
        h.set_size(fabric_ui::vec2(1200.0, 4000.0)).step();
        let label = "Sync this keymap with your computers";
        let started = std::time::Instant::now();
        while h.query(Role::Switch, label).is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(h.get(Role::Switch, label).toggled, Some(fabric_ui::Toggled::False));
        h.click(Role::Switch, label).step();
        let started = std::time::Instant::now();
        loop {
            let status = taskproxy::commands::from_window(&app, "taskproxy", "sync_status", taskproxy::commands::Args::new(json!({})).unwrap()).await.unwrap();
            if status["settings"][KEY] == true {
                break;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "switched on: {status}");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// A shortcut kept for an action since renamed (Files' Search All, now the header's Search) is kept for its new
    /// name; one set for the new name wins.
    #[test]
    fn a_renamed_actions_kept_keys_follow_it() {
        let kept = bindings_in(&json!({ "bindings": { "files.searchAll": ["Ctrl+Alt+F"], "files.find": ["Alt+F"] } })).unwrap();
        assert_eq!(kept.get("search.open"), Some(&vec![String::from("Ctrl+Alt+F")]));
        assert!(!kept.contains_key("files.searchAll"));
        assert_eq!(kept.get("files.find"), Some(&vec![String::from("Alt+F")]));
        let both = bindings_in(&json!({ "bindings": { "files.searchAll": ["Ctrl+Alt+F"], "search.open": ["Ctrl+K"] } })).unwrap();
        assert_eq!(both.get("search.open"), Some(&vec![String::from("Ctrl+K")]));
    }

    /// Whether the keymap syncs is asked off the window's thread: its answer draws the window again, or the switch
    /// showed only once something else did.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_sync_answer_wakes_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let tab = {
            let woken = woken.clone();
            KeymapTab::new(std::sync::Arc::new(move || woken.store(true, std::sync::atomic::Ordering::SeqCst)))
        };
        tab.ask_sync(&app, None);
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !woken.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("woken once answered");
    }
}
