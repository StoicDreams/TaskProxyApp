//! Reads a FabricUI frame back as widgets, by role and label with their state, so tests can find a widget, click it,
//! type into it and check what happened, all headless (no window and no GPU).
//!
//! FabricUI doesn't keep what each widget is, so the shell draws its widgets through a `Probe`, which records them as
//! they're drawn. The real version of this belongs in FabricUI itself, from the same tree it gives AccessKit
//! (Phase 1), so every widget is recorded without the app doing anything.

use fabric_ui::{Rect, Response, Ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Heading,
    Text,
    Button,
    TextField,
}

/// Read by the tests; a harness in FabricUI would give them to any test.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone)]
pub struct Widget {
    pub role: Role,
    pub label: String,
    pub rect: Rect,
    pub value: Option<String>,
    pub focused: bool,
}

#[derive(Default)]
pub struct Probe {
    pub widgets: Vec<Widget>,
}

impl Probe {
    pub fn clear(&mut self) {
        self.widgets.clear();
    }

    fn record(&mut self, role: Role, label: &str, response: &Response, value: Option<String>) {
        self.widgets.push(Widget { role, label: label.to_string(), rect: response.rect, value, focused: response.has_focus });
    }

    pub fn heading(&mut self, ui: &mut Ui, text: &str) -> Response {
        let response = ui.heading(text);
        self.record(Role::Heading, text, &response, None);
        response
    }

    pub fn label(&mut self, ui: &mut Ui, text: &str) -> Response {
        let response = ui.label(text);
        self.record(Role::Text, text, &response, None);
        response
    }

    pub fn weak(&mut self, ui: &mut Ui, text: &str) -> Response {
        let response = ui.weak(text);
        self.record(Role::Text, text, &response, None);
        response
    }

    pub fn button(&mut self, ui: &mut Ui, text: &str) -> Response {
        let response = ui.button(text);
        self.record(Role::Button, text, &response, None);
        response
    }

    /// A text field, labeled by its hint.
    pub fn text_edit(&mut self, ui: &mut Ui, text: &mut String, hint: &str) -> Response {
        let response = ui.text_edit(text, hint);
        self.record(Role::TextField, hint, &response, Some(text.clone()));
        response
    }

    pub fn find(&self, role: Role, label: &str) -> Option<&Widget> {
        self.widgets.iter().find(|widget| widget.role == role && widget.label == label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{Command, Shell};
    use fabric_ui::{ButtonState, Context, InputEvent, Key, UiInput, Vec2, vec2};

    /// The shell's native UI driven frame by frame, as a test harness would.
    struct Headless {
        ctx: Context,
        shell: Shell,
        size: Vec2,
        time: f64,
        pointer: Option<Vec2>,
    }

    impl Headless {
        fn new() -> Headless {
            let mut headless = Headless { ctx: Context::new(), shell: Shell::new("headless", false), size: vec2(900.0, 600.0), time: 0.0, pointer: None };
            headless.frame(UiInput::default());
            headless
        }

        fn frame(&mut self, mut input: UiInput) {
            self.time += 0.05;
            input.time = self.time;
            input.pointer = input.pointer.or(self.pointer);
            self.pointer = input.pointer;
            let (shell, size) = (&mut self.shell, self.size);
            self.ctx.run(input, Rect::from_min_size(Vec2::ZERO, size), |ui| shell.ui(ui, size));
        }

        fn widget(&self, role: Role, label: &str) -> Widget {
            self.shell.probe.find(role, label).unwrap_or_else(|| panic!("no {role:?} labeled {label:?} in {:#?}", self.shell.probe.widgets)).clone()
        }

        fn click(&mut self, role: Role, label: &str) {
            let at = self.widget(role, label).rect.center();
            self.frame(UiInput { pointer: Some(at), ..Default::default() });
            self.frame(UiInput { primary: ButtonState { down: true, pressed: true, released: false }, ..Default::default() });
            self.frame(UiInput { primary: ButtonState { down: false, pressed: false, released: true }, ..Default::default() });
            // A frame after, as a window would draw once more, so what the click changed is drawn.
            self.frame(UiInput::default());
        }

        fn keys(&mut self, events: Vec<InputEvent>, shift: bool) {
            let mut input = UiInput { events, ..Default::default() };
            input.modifiers.shift = shift;
            self.frame(input);
            self.frame(UiInput::default());
        }
    }

    #[test]
    fn a_button_is_found_by_its_label_and_clicked() {
        let mut ui = Headless::new();
        ui.click(Role::Button, "Open a menu over the page");
        assert!(ui.shell.menu_open);
        assert_eq!(ui.shell.commands, vec![Command::Menu(true)]);
        // Its label says what it does now.
        ui.click(Role::Button, "Close the menu");
        assert!(!ui.shell.menu_open);
    }

    #[test]
    fn typing_goes_into_the_field_clicked_and_tab_hands_focus_to_the_page() {
        let mut ui = Headless::new();
        let hint = "Type here, IME too";
        ui.click(Role::TextField, hint);
        assert!(ui.widget(Role::TextField, hint).focused);
        ui.keys(vec![InputEvent::Text("héllo".into())], false);
        assert_eq!(ui.widget(Role::TextField, hint).value.as_deref(), Some("héllo"));
        ui.keys(vec![InputEvent::Key(Key::Tab)], false);
        assert!(!ui.widget(Role::TextField, hint).focused);
        assert!(ui.shell.commands.contains(&Command::FocusPage { last: false }));
        assert!(ui.widget(Role::Text, "Keys go to the page").rect.width() > 0.0);
    }

    #[test]
    fn the_page_handing_focus_back_focuses_the_native_field() {
        let mut ui = Headless::new();
        ui.shell.page_message(r#"{"t":"focus"}"#);
        ui.shell.page_message(r#"{"t":"tab-out","dir":"prev"}"#);
        ui.frame(UiInput::default());
        ui.frame(UiInput::default());
        assert!(ui.widget(Role::TextField, "Type here, IME too").focused);
        assert!(ui.shell.commands.contains(&Command::FocusNative));
    }

    #[test]
    fn the_page_size_is_compared_with_the_area_left_for_it() {
        let mut ui = Headless::new();
        ui.shell.page_message(r#"{"t":"size","w":670,"h":552,"dpr":1}"#);
        ui.frame(UiInput::default());
        ui.widget(Role::Text, "Page and native agree");
        ui.shell.page_message(r#"{"t":"size","w":600,"h":552,"dpr":1}"#);
        ui.frame(UiInput::default());
        ui.widget(Role::Text, "Page and native DON'T agree");
    }
}
