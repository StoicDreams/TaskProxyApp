//! The tray icon (off until turned on in Settings, `app-tray`): Task Proxy's icon in the system tray, whose menu runs
//! the open project's favorite scripts as the favorites bar does, shows the window, or quits. Our own code for each
//! system, with nothing added to the app's dependencies:
//! - Linux: a StatusNotifierItem and its DBusMenu over D-Bus (zbus, which the app already has), shown by KDE, GNOME
//!   with the AppIndicator extension, and the other desktops that read it;
//! - Windows: the notification area's icon (`Shell_NotifyIconW`) and a popup menu, on a thread with a window of its own;
//! - macOS: not yet (its menu bar item needs checking on a Mac), so Settings doesn't offer it there.
//!
//! A window starts it with `Tray::start` and keeps it current with `Tray::set_favorites`; what's chosen comes back as
//! a `TrayAction` through the callback it was given, on another thread.

use std::sync::{Arc, Mutex};

/// The app data key that turns the tray icon on.
pub const KEY: &str = "app-tray";

static PROBLEM: Mutex<Option<String>> = Mutex::new(None);

/// Why the tray icon couldn't be shown, when it couldn't (Settings says so).
pub fn problem() -> Option<String> {
    PROBLEM.lock().ok().and_then(|p| p.clone())
}

pub fn set_problem(problem: Option<String>) {
    if let Ok(mut p) = PROBLEM.lock() {
        *p = problem;
    }
}

/// What the tray's menu asked for.
#[derive(Clone, Debug, PartialEq)]
pub enum TrayAction {
    /// Show the window, in front.
    Show,
    /// Run the favorite with this id.
    Run(String),
    /// End the app, as its window's close does.
    Quit,
}

/// One row of the tray's menu.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item { label: String, action: Option<TrayAction> },
    Separator,
}

/// The menu for `favorites` (each favorite's id and name, as the bar shows them): Show, the favorites by name (or a
/// line saying there are none), and Quit.
pub fn menu(favorites: &[(String, String)]) -> Vec<MenuEntry> {
    let mut entries = vec![MenuEntry::Item { label: String::from("Show Task Proxy"), action: Some(TrayAction::Show) }, MenuEntry::Separator];
    if favorites.is_empty() {
        entries.push(MenuEntry::Item { label: String::from("No favorite scripts for this project"), action: None });
    }
    for (id, name) in favorites {
        entries.push(MenuEntry::Item { label: name.clone(), action: Some(TrayAction::Run(id.clone())) });
    }
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::Item { label: String::from("Quit Task Proxy"), action: Some(TrayAction::Quit) });
    entries
}

/// Whether this system has a tray icon here.
pub fn supported() -> bool {
    cfg!(any(target_os = "linux", windows))
}

/// What a tray item's choice is given to.
pub type OnAction = Arc<dyn Fn(TrayAction) + Send + Sync>;

/// The app's icon for the tray, 32 by 32 RGBA.
fn icon() -> (u32, u32, Vec<u8>) {
    fabric_ui::images::decode(include_bytes!("../icons/32x32.png"))
        .map(|image| (image.width, image.height, image.rgba))
        .unwrap_or((1, 1, vec![0; 4]))
}

/// The tray icon, while it's shown. Dropped, it goes.
pub struct Tray {
    entries: Arc<Mutex<Vec<MenuEntry>>>,
    favorites: Vec<(String, String)>,
    #[allow(dead_code)]
    os: os::Icon,
}

impl Tray {
    /// Shows the icon, its menu made for `favorites`; what's chosen is given to `on`.
    pub fn start(favorites: &[(String, String)], on: OnAction) -> Result<Tray, String> {
        let entries = Arc::new(Mutex::new(menu(favorites)));
        let os = os::Icon::start(entries.clone(), on)?;
        Ok(Tray { entries, favorites: favorites.to_vec(), os })
    }

    /// The favorites the menu runs are now `favorites` (the open project changed, or its favorites did).
    pub fn set_favorites(&mut self, favorites: &[(String, String)]) {
        if self.favorites == favorites {
            return;
        }
        self.favorites = favorites.to_vec();
        if let Ok(mut entries) = self.entries.lock() {
            *entries = menu(favorites);
        }
        self.os.menu_changed();
    }
}

#[cfg(target_os = "linux")]
mod os {
    //! StatusNotifierItem (`org.kde.StatusNotifierItem`) and DBusMenu (`com.canonical.dbusmenu`), registered with the
    //! desktop's StatusNotifierWatcher.

    use super::{MenuEntry, OnAction, TrayAction};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::{Arc, Mutex};
    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{ObjectPath, OwnedValue, Structure, Value};

    struct Item {
        pixmap: Vec<(i32, i32, Vec<u8>)>,
        on: OnAction,
    }

    #[zbus::interface(name = "org.kde.StatusNotifierItem")]
    impl Item {
        #[zbus(property)]
        fn category(&self) -> &str {
            "ApplicationStatus"
        }
        #[zbus(property)]
        fn id(&self) -> &str {
            "task-proxy"
        }
        #[zbus(property)]
        fn title(&self) -> &str {
            "Task Proxy"
        }
        #[zbus(property)]
        fn status(&self) -> &str {
            "Active"
        }
        #[zbus(property)]
        fn icon_name(&self) -> &str {
            ""
        }
        #[zbus(property)]
        fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
            self.pixmap.clone()
        }
        #[zbus(property)]
        fn item_is_menu(&self) -> bool {
            false
        }
        #[zbus(property)]
        fn menu(&self) -> ObjectPath<'static> {
            ObjectPath::from_static_str_unchecked(MENU)
        }
        fn activate(&self, _x: i32, _y: i32) {
            (self.on)(TrayAction::Show);
        }
        fn secondary_activate(&self, _x: i32, _y: i32) {}
        fn context_menu(&self, _x: i32, _y: i32) {}
        fn scroll(&self, _delta: i32, _orientation: &str) {}
    }

    struct Menu {
        entries: Arc<Mutex<Vec<MenuEntry>>>,
        revision: AtomicU32,
        on: OnAction,
    }

    /// An entry's properties, as DBusMenu names them.
    fn properties(entry: &MenuEntry) -> HashMap<String, OwnedValue> {
        let mut out = HashMap::new();
        let mut put = |k: &str, v: Value<'_>| {
            if let Ok(v) = OwnedValue::try_from(v) {
                out.insert(k.to_string(), v);
            }
        };
        match entry {
            MenuEntry::Separator => put("type", Value::from("separator")),
            MenuEntry::Item { label, action } => {
                put("label", Value::from(label.as_str()));
                put("enabled", Value::from(action.is_some()));
            }
        }
        out
    }

    /// A DBusMenu layout node: its id, its properties, and its children (each a node, in a variant).
    pub(super) type Node = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);

    /// The menu's layout: the root (0), and each entry under it, numbered from 1.
    pub(super) fn layout(entries: &[MenuEntry]) -> Node {
        let children: Vec<OwnedValue> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| {
                let node = Structure::from((i as i32 + 1, properties(entry), Vec::<OwnedValue>::new()));
                OwnedValue::try_from(Value::from(node)).ok()
            })
            .collect();
        let mut root = HashMap::new();
        if let Ok(v) = OwnedValue::try_from(Value::from("submenu")) {
            root.insert(String::from("children-display"), v);
        }
        (0, root, children)
    }

    #[zbus::interface(name = "com.canonical.dbusmenu")]
    impl Menu {
        #[zbus(property)]
        fn version(&self) -> u32 {
            3
        }
        #[zbus(property)]
        fn text_direction(&self) -> &str {
            "ltr"
        }
        #[zbus(property)]
        fn status(&self) -> &str {
            "normal"
        }
        #[zbus(property)]
        fn icon_theme_path(&self) -> Vec<String> {
            Vec::new()
        }
        fn get_layout(&self, _parent_id: i32, _recursion_depth: i32, _property_names: Vec<String>) -> (u32, Node) {
            let entries = self.entries.lock().map(|e| e.clone()).unwrap_or_default();
            (self.revision.load(Ordering::SeqCst), layout(&entries))
        }
        fn get_group_properties(&self, ids: Vec<i32>, _property_names: Vec<String>) -> Vec<(i32, HashMap<String, OwnedValue>)> {
            let entries = self.entries.lock().map(|e| e.clone()).unwrap_or_default();
            ids.into_iter()
                .filter_map(|id| entries.get((id as usize).checked_sub(1)?).map(|entry| (id, properties(entry))))
                .collect()
        }
        fn get_property(&self, id: i32, name: String) -> OwnedValue {
            let entries = self.entries.lock().map(|e| e.clone()).unwrap_or_default();
            (id as usize)
                .checked_sub(1)
                .and_then(|i| entries.get(i))
                .and_then(|entry| properties(entry).remove(&name))
                .unwrap_or_else(|| OwnedValue::from(0u32))
        }
        fn event(&self, id: i32, event_id: String, _data: OwnedValue, _timestamp: u32) {
            if event_id != "clicked" {
                return;
            }
            let action = self.entries.lock().ok().and_then(|e| match e.get((id as usize).checked_sub(1)?) {
                Some(MenuEntry::Item { action, .. }) => action.clone(),
                _ => None,
            });
            if let Some(action) = action {
                (self.on)(action);
            }
        }
        fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
            for (id, event_id, data, timestamp) in events {
                self.event(id, event_id, data, timestamp);
            }
            Vec::new()
        }
        fn about_to_show(&self, _id: i32) -> bool {
            false
        }
        fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
            (Vec::new(), Vec::new())
        }
        #[zbus(signal)]
        async fn layout_updated(emitter: &SignalEmitter<'_>, revision: u32, parent: i32) -> zbus::Result<()>;
    }

    const ITEM: &str = "/StatusNotifierItem";
    const MENU: &str = "/MenuBar";

    pub struct Icon {
        connection: zbus::blocking::Connection,
    }

    /// RGBA as StatusNotifierItem's pixmaps want it: ARGB, each pixel big-endian.
    pub(super) fn argb(rgba: &[u8]) -> Vec<u8> {
        rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect()
    }

    impl Icon {
        pub fn start(entries: Arc<Mutex<Vec<MenuEntry>>>, on: OnAction) -> Result<Icon, String> {
            let (w, h, rgba) = super::icon();
            let item = Item { pixmap: vec![(w as i32, h as i32, argb(&rgba))], on: on.clone() };
            let menu = Menu { entries, revision: AtomicU32::new(1), on };
            let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
            let unavailable = |err: zbus::Error| format!("The tray isn't available here: {err}");
            let connection = zbus::blocking::connection::Builder::session()
                .and_then(|b| b.name(name.as_str()))
                .and_then(|b| b.serve_at(ITEM, item))
                .and_then(|b| b.serve_at(MENU, menu))
                .and_then(|b| b.build())
                .map_err(unavailable)?;
            connection
                .call_method(Some("org.kde.StatusNotifierWatcher"), "/StatusNotifierWatcher", Some("org.kde.StatusNotifierWatcher"), "RegisterStatusNotifierItem", &(name.as_str(),))
                .map_err(|_| String::from("This desktop shows no tray icons (it has no StatusNotifierWatcher)."))?;
            Ok(Icon { connection })
        }

        pub fn menu_changed(&self) {
            if let Ok(menu) = self.connection.object_server().interface::<_, Menu>(MENU) {
                let revision = menu.get().revision.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = zbus::block_on(Menu::layout_updated(menu.signal_emitter(), revision, 0));
            }
        }
    }
}

#[cfg(windows)]
mod os {
    //! The notification area's icon, on a thread with a message-only window of its own, whose right click shows the
    //! menu and left click the app.

    use super::{MenuEntry, OnAction, TrayAction};
    use std::sync::{Arc, Mutex};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    const CALLBACK: u32 = WM_APP + 1;
    const QUIT: u32 = WM_APP + 2;

    struct State {
        entries: Arc<Mutex<Vec<MenuEntry>>>,
        on: OnAction,
    }

    pub struct Icon {
        window: Arc<Mutex<isize>>,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        // SAFETY: the window's user data is the `State` the thread made, alive while the window is
        let state = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const State;
        if msg == CALLBACK && !state.is_null() {
            let state = unsafe { &*state };
            match lparam as u32 {
                WM_LBUTTONUP => (state.on)(TrayAction::Show),
                WM_RBUTTONUP | WM_CONTEXTMENU => show_menu(hwnd, state),
                _ => {}
            }
            return 0;
        }
        if msg == QUIT {
            unsafe { DestroyWindow(hwnd) };
            return 0;
        }
        if msg == WM_DESTROY {
            unsafe { PostQuitMessage(0) };
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn show_menu(hwnd: HWND, state: &State) {
        let entries = state.entries.lock().map(|e| e.clone()).unwrap_or_default();
        // SAFETY: a menu made, shown and destroyed here, on the window's own thread
        unsafe {
            let menu = CreatePopupMenu();
            for (i, entry) in entries.iter().enumerate() {
                match entry {
                    MenuEntry::Separator => {
                        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
                    }
                    MenuEntry::Item { label, action } => {
                        let flags = if action.is_some() { MF_STRING } else { MF_STRING | MF_GRAYED };
                        let label = wide(label);
                        AppendMenuW(menu, flags, i + 1, label.as_ptr());
                    }
                }
            }
            let mut at = POINT { x: 0, y: 0 };
            GetCursorPos(&mut at);
            SetForegroundWindow(hwnd);
            let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, hwnd, std::ptr::null());
            DestroyMenu(menu);
            if chosen > 0
                && let Some(MenuEntry::Item { action: Some(action), .. }) = entries.get(chosen as usize - 1)
            {
                (state.on)(action.clone());
            }
        }
    }

    /// The app's icon as a Windows icon.
    fn make_icon() -> HICON {
        let (w, h, rgba) = super::icon();
        let bgra: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
        // SAFETY: bitmaps made from buffers alive for the calls, and freed once the icon has copied them
        unsafe {
            let color = CreateBitmap(w as i32, h as i32, 1, 32, bgra.as_ptr().cast());
            let mask = CreateBitmap(w as i32, h as i32, 1, 1, std::ptr::null());
            let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
            let icon = CreateIconIndirect(&info);
            DeleteObject(color);
            DeleteObject(mask);
            icon
        }
    }

    impl Icon {
        pub fn start(entries: Arc<Mutex<Vec<MenuEntry>>>, on: OnAction) -> Result<Icon, String> {
            let window = Arc::new(Mutex::new(0isize));
            let made = window.clone();
            let (ready, started) = std::sync::mpsc::channel();
            std::thread::Builder::new()
                .name(String::from("tray"))
                .spawn(move || {
                    let state = Box::new(State { entries, on });
                    let class = wide("TaskProxyTray");
                    // SAFETY: a message-only window and its icon, made, used and destroyed on this thread
                    unsafe {
                        let instance = GetModuleHandleW(std::ptr::null());
                        let wc = WNDCLASSW { lpfnWndProc: Some(window_proc), hInstance: instance, lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
                        RegisterClassW(&wc);
                        let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), instance, std::ptr::null());
                        if hwnd.is_null() {
                            let _ = ready.send(Err(String::from("The tray's window couldn't be made.")));
                            return;
                        }
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*state as *const State as isize);
                        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
                        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                        data.hWnd = hwnd;
                        data.uID = 1;
                        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
                        data.uCallbackMessage = CALLBACK;
                        data.hIcon = make_icon();
                        for (i, c) in "Task Proxy".encode_utf16().enumerate() {
                            data.szTip[i] = c;
                        }
                        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
                            DestroyWindow(hwnd);
                            let _ = ready.send(Err(String::from("The notification area took no icon.")));
                            return;
                        }
                        if let Ok(mut w) = made.lock() {
                            *w = hwnd as isize;
                        }
                        let _ = ready.send(Ok(()));
                        let mut msg: MSG = std::mem::zeroed();
                        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                            TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                        Shell_NotifyIconW(NIM_DELETE, &data);
                        DestroyIcon(data.hIcon);
                    }
                    drop(state);
                })
                .map_err(|err| format!("The tray couldn't start: {err}"))?;
            started.recv().map_err(|_| String::from("The tray stopped as it started."))??;
            Ok(Icon { window })
        }

        /// The menu is made as it's shown, from the entries as they are then.
        pub fn menu_changed(&self) {}
    }

    impl Drop for Icon {
        fn drop(&mut self) {
            if let Ok(w) = self.window.lock() {
                // SAFETY: a message to the tray's own window, which ends its thread
                unsafe { PostMessageW(*w as HWND, QUIT, 0, 0) };
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod os {
    use super::{MenuEntry, OnAction};
    use std::sync::{Arc, Mutex};

    pub struct Icon;

    impl Icon {
        pub fn start(_entries: Arc<Mutex<Vec<MenuEntry>>>, _on: OnAction) -> Result<Icon, String> {
            Err(String::from("The tray icon isn't on this system yet."))
        }
        pub fn menu_changed(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_shows_the_window_runs_each_favorite_and_quits() {
        let favorites = [(String::from("f1"), String::from("Run tests")), (String::from("f2"), String::from("Clean"))];
        let entries = menu(&favorites);
        let labels: Vec<String> = entries.iter().map(|e| match e { MenuEntry::Item { label, .. } => label.clone(), MenuEntry::Separator => String::from("—") }).collect();
        assert_eq!(labels, ["Show Task Proxy", "—", "Run tests", "Clean", "—", "Quit Task Proxy"]);
        assert_eq!(entries[3], MenuEntry::Item { label: String::from("Clean"), action: Some(TrayAction::Run(String::from("f2"))) });
        // With none, a line saying so that does nothing
        assert_eq!(menu(&[])[2], MenuEntry::Item { label: String::from("No favorite scripts for this project"), action: None });
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_linux_menu_is_dbusmenus_layout_and_the_icon_argb() {
        let (root, props, children) = os::layout(&menu(&[(String::from("f1"), String::from("Deploy"))]));
        assert_eq!(root, 0);
        assert!(props.contains_key("children-display"));
        assert_eq!(children.len(), 5);
        assert_eq!(os::argb(&[1, 2, 3, 4, 5, 6, 7, 8]), vec![4, 1, 2, 3, 8, 5, 6, 7]);
    }
}
