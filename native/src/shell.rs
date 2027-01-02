//! The native header and nav, drawn with Fabric UI the same way on every platform. They read what to show from the
//! services (`taskproxy::shell_view`) and from the page, and act by asking the window to run a script in the page,
//! which goes to its pages and opens projects as its own links and picker did.

use fabric_ui::widgets::Motion;
use fabric_ui::{Color, Direction, Rect, Role, Sense, Ui, Vec2, vec2};
use taskproxy::app::AppCtx;
use taskproxy::shell_view::{self, NavLink};

#[path = "page_panes.rs"]
mod page_panes;

/// The nav's width, the header's height and the favorites bar's, in points, as the web app has them. The webview
/// fills the rest of the window.
pub const NAV_W: f32 = 330.0;
pub const FAVORITES_H: f32 = 50.0;
/// Where it's kept which side of the window the title bar is along: "top", or the bottom (anything else).
pub const TITLE_BAR_KEY: &str = "app-title-bar";

/// The least room in the title bar for the environment's "This computer:" label, shown over another computer's screen.
const OURS_LABEL_ROOM: f32 = 800.0;

/// Whether the title bar is along the window's top (Settings' Title Bar), rather than its bottom.
pub fn title_bar_top(app: &AppCtx) -> bool {
    shell_view::app_value(app, TITLE_BAR_KEY) == "top"
}
/// The Tools drawer's width, beside the page, when it is open.
pub const PANEL_W: f32 = 420.0;
/// The room the nav leaves between its links and its edge: Web UI's `--padding`.
pub const NAV_PAD: f32 = 8.0;
/// Where the Help bubble and panel were left, in the app's data (Web UI's `webui-page-help-position`).
const HELP_KEY: &str = "app-page-help-position";
/// The Tools tab last shown, in each project's data (the web app's `session-tools-tab`, kept per project).
const TOOL_KEY: &str = "_toolsTab";
/// Plugins' tab last shown (Plugins, Languages or Themes), in each project's data.
const PLUGINS_TAB_KEY: &str = "_toolsPluginsTab";
/// The nav's folders left open, the project's own and plugins', by their place (`parent/name`), kept per project on
/// this computer.
const NAV_OPEN_KEY: &str = "_navOpen";
/// The narrowest and widest the Tools drawer is sized to.
pub const TOOLS_MIN_W: f32 = 280.0;
pub const TOOLS_MAX_W: f32 = 1200.0;

/// A drawer's width as the web app keeps it (`420px`), in points: None for anything else (`35ch`, a percentage).
pub fn drawer_width(text: &str) -> Option<f32> {
    let w: f32 = text.trim().strip_suffix("px")?.trim().parse().ok()?;
    (w.is_finite() && w > 0.0).then(|| w.clamp(TOOLS_MIN_W, TOOLS_MAX_W))
}

/// The header's icons, as the web header's are.
const UPDATE_ICON: &str = "refresh|theme:info|fill|backing|bordered";
/// The Updates icon when updates were found.
const UPDATES_FOUND_ICON: &str = "download|theme:success|fill|backing|bordered";
const SAVE_ICON: &str = "save|theme:success|fill|backing|bordered";
/// The header's button that starts the screen saver, beside Save.
const SAVER_ICON: &str = "moon|theme:info|fill|backing|bordered";
const SAVER_BUTTON: &str = "Start Screen Saver";
/// Even Out Panes, left of Search while the page area is split (`page_panes`).
const EVEN_OUT_ICON: &str = "table-columns|theme:info|fill|backing|bordered";
pub const EVEN_OUT: &str = "Even Out Panes";
const FEEDBACK_ICON: &str = "feedback|fill";
const TOOLS_ICON: &str = "circle_toolbox|theme:info|fill|backing|bordered";
/// What a favorite without an icon of its own shows.
pub const FAVORITE_ICON: &str = "play|theme:success|fill|backing";
/// The detached Help window's size until it's sized, its header's height, the room its header's buttons take at its
/// right, and its corner that sizes it.
pub const HELP_WINDOW_SIZE: Vec2 = Vec2 { x: 480.0, y: 640.0 };
const HELP_HEADER_H: f32 = 44.0;
const HELP_BUTTONS_W: f32 = 84.0;

/// The space between the page's edges and what it shows: across, and above and below.
const PAGE_PAD: (f32, f32) = (16.0, 10.0);

/// The same where the page is a phone's width or less.
const PAGE_PAD_PHONE: (f32, f32) = (8.0, 6.0);

/// A window drawn whole that's narrower than this (a phone's browser) shows one thing at a time: the page or Tools
/// across all of it, and a bar of the few buttons used most, the rest of them in the start menu.
pub const PHONE_W: f32 = 600.0;

/// Where a page's content goes in the page's area: `PAGE_PAD` in from each edge.
pub fn page_inner(page: Rect) -> Rect {
    let (x, y) = if page.width() < PHONE_W { PAGE_PAD_PHONE } else { PAGE_PAD };
    Rect::from_min_max(page.min + vec2(x, y), vec2((page.max.x - x).max(page.min.x + x), (page.max.y - y).max(page.min.y + y)))
}
const HELP_CORNER: f32 = 18.0;

/// What a press in the detached Help window at `at` (its size `size`) takes hold of: its header moves the window and
/// its corner sizes it, which the window around it hands to the system.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HelpGrab {
    Move,
    Resize,
}

/// One step of carrying help's window along with a drag out of the app's window, where the window around the app moves
/// it itself (GTK on X11): asking the system to carry a window it hasn't put on the screen yet does nothing there (the
/// window manager takes it on only once it's mapped, after the ask), so the window was left where it opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HelpCarry {
    /// The button's still held: the window's corner goes here on the desktop.
    MoveTo(i32, i32),
    /// Let go: the window's corner ends here, and it goes back into the page if let go over the app's window.
    LetGo(i32, i32),
    /// The pointer can't be read (on no screen of this display): left where it is.
    Lost,
}

/// What carrying help's window, held at `grab` from its corner, does with the pointer now: where it is on the desktop
/// and whether its first button is held.
pub fn help_carry(pointer: Option<(i32, i32, bool)>, grab: Vec2) -> HelpCarry {
    let Some((x, y, held)) = pointer else { return HelpCarry::Lost };
    let (cx, cy) = (x - grab.x.round() as i32, y - grab.y.round() as i32);
    if held { HelpCarry::MoveTo(cx, cy) } else { HelpCarry::LetGo(cx, cy) }
}

pub fn help_window_grab(at: Vec2, size: Vec2) -> Option<HelpGrab> {
    if at.x >= size.x - HELP_CORNER && at.y >= size.y - HELP_CORNER && at.x <= size.x && at.y <= size.y {
        Some(HelpGrab::Resize)
    } else if at.y >= 0.0 && at.y < HELP_HEADER_H && at.x >= 0.0 && at.x < size.x - HELP_BUTTONS_W {
        Some(HelpGrab::Move)
    } else {
        None
    }
}

/// The project's own screens, as icons at the bottom of the nav.
pub const PROJECT_LINKS: &[(&str, &str, &str)] = &[
    ("Navigation Manager", "/nav-manager", "list-tree|fill|bordered|theme:success|backing"),
    ("Git Controller", "/git-controller", "git|fill|bordered|theme:success|backing"),
    ("Files", "/files", "folder-open|fill|bordered|theme:success|backing"),
    ("Logs", "/logs", "scroll|fill|bordered|theme:success|backing"),
    ("Parts", "/parts", "window|fill|bordered|theme:success|backing"),
    ("Servers", "/servers", "server|fill|bordered|theme:info|backing"),
    ("Databases", "/databases", "database|fill|bordered|theme:info|backing"),
    ("VPN", "/vpn", "shield|fill|bordered|theme:info|backing"),
    ("Setup", "/setup", "toolbox|fill|bordered|theme:info|backing"),
    ("Services", "/services", "heartbeat|fill|bordered|theme:info|backing"),
    ("Triggers", "/triggers", "bolt|fill|bordered|theme:warning|backing"),
    ("Dependencies", "/dependencies", "package|fill|bordered|theme:warning|backing"),
    ("Runbooks", "/runbooks", "book-open|fill|bordered|theme:warning|backing"),
    ("Agents", "/agents", "robot|fill|bordered|theme:primary|backing"),
    ("Tasks", "/tasks", "kanban|fill|bordered|theme:primary|backing"),
    ("Tests", "/tests", "test|fill|bordered|theme:primary|backing"),
];

/// The room each of the project's screens' icons takes at the bottom of the nav, a side: the icon itself, with no
/// gap between them (Erik, 2026-12-08, with fifteen of them).
const LINK_CELL: f32 = 44.0;

/// The logo's side at the bottom of the nav: two rows of buttons high.
const LOGO_SIDE: f32 = LINK_CELL * 2.0;

/// The bottom of the nav laid out across `width`: `count` buttons (Settings', then the project's screens) filling
/// rows from the top, the full width above the logo and to its right beside it, and the logo at the bottom left.
/// Each button's place and the logo's, from the area's top left, and the area's height.
#[derive(Clone, Debug, PartialEq)]
pub struct BottomLayout {
    pub buttons: Vec<Vec2>,
    pub logo: Vec2,
    pub height: f32,
}

impl BottomLayout {
    /// The same, right to left across `width`: the logo at the bottom right.
    pub fn mirrored(self, width: f32) -> BottomLayout {
        let flip = |at: Vec2, side: f32| vec2(width - at.x - side, at.y);
        BottomLayout { buttons: self.buttons.into_iter().map(|b| flip(b, LINK_CELL)).collect(), logo: flip(self.logo, LOGO_SIDE), height: self.height }
    }
}

/// The project picker's width in the favorites bar, beside the logo, at most.
const BAR_PICKER_W: f32 = 260.0;

pub fn bottom_layout(width: f32, count: usize) -> BottomLayout {
    let fits = |room: f32| ((room - 8.0) / LINK_CELL).floor().max(1.0) as usize;
    let (full, side) = (fits(width), fits(width - LOGO_SIDE - 4.0));
    // (The rows beside the logo take what they can; the rest go in rows above it)
    let beside = count.min(side * 2);
    let above = count - beside;
    let full_rows = above.div_ceil(full);
    let mut buttons = Vec::with_capacity(count);
    for i in 0..above {
        let (row, col) = (i / full, i % full);
        let in_row = (above - row * full).min(full);
        // (Each full row centred)
        let left = ((width - in_row as f32 * LINK_CELL) / 2.0).max(4.0);
        buttons.push(vec2(left + col as f32 * LINK_CELL, row as f32 * LINK_CELL));
    }
    let top = full_rows as f32 * LINK_CELL;
    for i in 0..beside {
        let (row, col) = (i / side, i % side);
        buttons.push(vec2(4.0 + LOGO_SIDE + 4.0 + col as f32 * LINK_CELL, top + row as f32 * LINK_CELL));
    }
    BottomLayout { buttons, logo: vec2(4.0, top), height: top + LOGO_SIDE }
}

/// `bottom_layout` in rows across the whole width, with no logo: the start menu's on a phone, whose logo is the bar's.
fn bottom_rows(width: f32, count: usize) -> BottomLayout {
    let in_row = ((width - 8.0) / LINK_CELL).floor().max(1.0) as usize;
    let rows = count.div_ceil(in_row);
    let left = ((width - count.min(in_row) as f32 * LINK_CELL) / 2.0).max(4.0);
    let buttons = (0..count).map(|i| vec2(left + (i % in_row) as f32 * LINK_CELL, (i / in_row) as f32 * LINK_CELL)).collect();
    BottomLayout { buttons, logo: Vec2::ZERO, height: rows as f32 * LINK_CELL }
}

/// Which of the bar's buttons to draw (`Shell::bar_buttons_ui`): all of them, or on a phone the ones its bar has room
/// for and the rest, in the start menu.
#[derive(Clone, Copy, PartialEq)]
enum BarButtons {
    All,
    Most,
    Rest,
}

/// The Tools drawer's tabs: id, label, icon, and the native screen (None: drawn by the page's Tools for now).
pub const TOOLS: &[(&str, &str, &str, Option<Panel>)] = &[
    ("terminals", "Terminals", "terminal", Some(Panel::Terminals)),
    ("processes", "Processes", "gauge", Some(Panel::Processes)),
    ("variables", "Variables", "dollar", Some(Panel::Variables)),
    ("alerts", "Alerts", "bell", Some(Panel::Alerts)),
    ("ai-guide", crate::ai_chat::TAB, "sparkles", Some(Panel::AiGuide)),
    ("plugins", "Plugins", "cloud_puzzle-piece", Some(Panel::Plugins)),
    ("settings", "Settings", "gear", Some(Panel::Settings)),
    ("theme", "Theme", "palette", Some(Panel::Theme)),
    ("accessibility", "Accessibility", "universal-access", Some(Panel::Accessibility)),
    ("account", "Account", "user", Some(Panel::Account)),
];

/// A Tools id as it is now, from one kept or asked for before a tool was renamed: `tasks` was the Task Manager, now
/// Processes.
pub fn tool_id(id: &str) -> &str {
    match id {
        "tasks" => "processes",
        id => id,
    }
}

/// Which page is shown, for its change to be seen (`Ui::page_transition`): the native page and its route (a project's
/// page, a plugin's, a document).
fn page_key(page: Option<NativePage>, path: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    format!("{page:?}").hash(&mut h);
    // (Files, Git and Nav are their own routes, whatever path was shown before them)
    if matches!(page, Some(NativePage::Home | NativePage::Doc | NativePage::Page | NativePage::Plugin | NativePage::Peer | NativePage::NotFound)) {
        path.hash(&mut h);
    }
    h.finish()
}

/// Where a link the shell opens in the browser was followed from, so a failure to open it is said there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinkFrom {
    Help,
    Doc,
    Feedback,
    /// An update's notes or the AI Guide, with no place of their own to say it.
    Elsewhere,
}

/// Why a link followed `from` here couldn't be opened, closable, when that's where it was.
fn link_note_ui(ui: &mut Ui, note: &mut Option<(LinkFrom, String)>, from: LinkFrom) {
    if let Some((at, text)) = note.as_ref()
        && *at == from
        && crate::widgets::alert(ui, text, "danger", true)
    {
        *note = None;
    }
}

/// Declares `NativePage` and `NativePage::ALL` from one list, so a page added to the enum is in `ALL`, and so in the
/// test that every page can be scrolled to its end, without anyone remembering to add it there.
macro_rules! native_pages {
    ($(#[$attr:meta])* pub enum $name:ident { $($(#[$page_attr:meta])* $page:ident,)* }) => {
        $(#[$attr])*
        pub enum $name {
            $($(#[$page_attr])* $page,)*
        }

        impl $name {
            /// Every page, in the order declared.
            #[cfg(test)]
            pub const ALL: &'static [$name] = &[$($name::$page,)*];
        }
    };
}

native_pages! {
    /// A page the native app draws itself, in the webview's place.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum NativePage {
        Files,
        Git,
        /// Managing favorite scripts, opened from the favorites bar's pencil over the page, as the web bar opens.
        Favorites,
        /// One of the project's pages (`pages`), its route the page's id.
        Page,
        /// The app's home: Settings, once it has a key and a project (`home`).
        Home,
        /// One of the app's own pages of text (About, Privacy, ...), `app_pages::doc_title`, its route in `Shell::doc`.
        Doc,
        /// The Navigation Manager.
        Nav,
        /// A plugin's page (`plugin_page`), its route `/plugin/{id}/{page}`.
        Plugin,
        /// Git Across Repos: git actions and scripts in many projects at once (`repos`).
        Repos,
        /// The project's logs (`logs`).
        Logs,
        /// The project's parts, one view each (`parts`).
        Parts,
        Servers,
        /// The project's database connections, for query blocks (`databases`).
        Databases,
        /// The project's VPN, which only Task Proxy's own connections use (`vpn`).
        Vpn,
        Setup,
        Services,
        Triggers,
        Dependencies,
        Runbooks,
        Agents,
        /// The project's Features, Problems, Solutions, Tasks and Stories (`tasks`).
        Tasks,
        /// The project's tests, run and their coverage (`tests_page`).
        Tests,
        /// Another of the account's computers' screens (`peer_screen`), its route `/computer/{desktopId}`.
        Peer,
        /// A route the app has no page for.
        NotFound,
    }
}

/// The screens the app has one of, each at its own route.
pub const SCREENS: &[NativePage] = &[
    NativePage::Files,
    NativePage::Git,
    NativePage::Nav,
    NativePage::Favorites,
    NativePage::Repos,
    NativePage::Logs,
    NativePage::Parts,
    NativePage::Servers,
    NativePage::Databases,
    NativePage::Vpn,
    NativePage::Setup,
    NativePage::Services,
    NativePage::Triggers,
    NativePage::Dependencies,
    NativePage::Runbooks,
    NativePage::Agents,
    NativePage::Tasks,
    NativePage::Tests,
];

/// Whether `path` is a project page's route: `/` and the page's id, a UUID, as the web app reads unknown routes.
pub fn is_page_path(path: &str) -> bool {
    let Some(id) = path.strip_prefix('/') else { return false };
    let parts: Vec<&str> = id.split('-').collect();
    parts.len() == 5
        && parts.iter().zip([8, 4, 4, 4, 12]).all(|(part, len)| part.len() == len && part.chars().all(|c| c.is_ascii_hexdigit()))
}

impl NativePage {
    /// Whether the page fills its pane and scrolls what it shows itself, with nothing above that a short window could
    /// leave out of reach: Files' tree beside the file, a plugin's page in its own scroll area (beside the page it
    /// opened), Git Across Repos all in its own scroll area, and Tests, whose tabs sit over its scrolled body and whose
    /// coverage is sized to the room left. Every other page is drawn in the shell's scroll area, so whatever it shows
    /// can be scrolled to its end, and a part filling its rest takes `layout::rest_of_page`; a page added later is too,
    /// unless it's named here.
    pub fn scrolls_itself(self) -> bool {
        matches!(self, NativePage::Files | NativePage::Plugin | NativePage::Repos | NativePage::Tests)
    }

    /// The page's route, as the web app has it.
    pub fn path(self) -> &'static str {
        match self {
            NativePage::Files => "/files",
            NativePage::Git => "/git-controller",
            NativePage::Favorites => "/native-favorites",
            NativePage::Page => "/page",
            NativePage::Home => "/",
            NativePage::Doc => "/doc",
            NativePage::Nav => "/nav-manager",
            NativePage::Plugin => "/plugin",
            NativePage::Repos => "/repos",
            NativePage::Logs => "/logs",
            NativePage::Parts => "/parts",
            NativePage::Servers => "/servers",
            NativePage::Databases => "/databases",
            NativePage::Vpn => "/vpn",
            NativePage::Setup => "/setup",
            NativePage::Services => "/services",
            NativePage::Triggers => "/triggers",
            NativePage::Dependencies => "/dependencies",
            NativePage::Runbooks => "/runbooks",
            NativePage::Agents => "/agents",
            NativePage::Tasks => "/tasks",
            NativePage::Tests => "/tests",
            NativePage::Peer => "/computer",
            NativePage::NotFound => "/not-found",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            NativePage::Files => "Files",
            NativePage::Git => "Git Controller",
            NativePage::Favorites => "Favorite Scripts",
            NativePage::Page => "Page",
            NativePage::Home => "Task Proxy Settings",
            NativePage::Doc => "Task Proxy",
            NativePage::Nav => "Project Navigation",
            NativePage::Plugin => "Plugin",
            NativePage::Repos => "Git Across Repos",
            NativePage::Logs => "Logs",
            NativePage::Parts => "Parts",
            NativePage::Servers => "Servers",
            NativePage::Databases => "Databases",
            NativePage::Vpn => "VPN",
            NativePage::Setup => "Setup",
            NativePage::Services => "Services",
            NativePage::Triggers => "Triggers",
            NativePage::Dependencies => "Dependencies",
            NativePage::Runbooks => "Runbooks",
            NativePage::Agents => "Agents",
            NativePage::Tasks => "Tasks",
            NativePage::Tests => "Tests",
            NativePage::Peer => "Another Computer",
            NativePage::NotFound => "Page Not Found",
        }
    }
}

/// The page shown: its route, title and subtitle, and whether its title can be edited.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PageInfo {
    pub path: String,
    pub title: String,
    pub subtitle: String,
    pub editable: bool,
}

/// What the window does with the isolated web views after a frame (`Shell::take_sites`).
pub struct SiteFrame {
    pub requests: Vec<crate::site_view::Request>,
    pub commands: Vec<(String, crate::site_view::Command)>,
    pub open: Vec<String>,
    /// (Read only where there are web views)
    #[cfg_attr(not(feature = "web-view"), allow(dead_code))]
    pub events: std::sync::Arc<std::sync::Mutex<Vec<(String, crate::site_view::SiteEvent)>>>,
}

/// The most alerts the Alerts tool keeps.
const MOST_ALERTS: usize = 100;

/// The native screen in the side panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Panel {
    Terminals,
    Processes,
    Variables,
    Theme,
    Accessibility,
    Alerts,
    Account,
    Plugins,
    AiGuide,
    Settings,
}

pub struct Shell {
    pub app: AppCtx,
    /// The window's own messages, for the tray icon (None in a remote browser's screen, the recorder and tests,
    /// which have no tray).
    pub window: Option<std::sync::Arc<dyn crate::ui::UiSender>>,
    /// The tray icon while it's on (`app-tray`), and the favorites its menu asked to run, for the next frame.
    tray: Option<crate::tray::Tray>,
    tray_runs: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// What page the webview shows.
    pub page: PageInfo,
    /// Scripts for the window to run in the page, after the frame that asked for them.
    /// The native screens, and which one the side panel shows beside the page.
    pub terminals: crate::terminals::Terminals,
    pub processes: crate::processes::Processes,
    pub panel: Option<Panel>,
    pub files: crate::files::Files,
    pub git: crate::git::Git,
    /// Git Across Repos, and the page to show once the project it asked to open opens (`after_open`).
    pub repos: crate::repos::Repos,
    /// The project's logs.
    pub logs: crate::logs::Logs,
    /// The project's parts.
    pub parts: crate::parts::PartsPage,
    /// The project's tasks.
    pub tasks: crate::tasks::TasksPage,
    pub servers: crate::servers::ServersPage,
    pub databases: crate::databases::DatabasesPage,
    pub vpn: crate::vpn::VpnPage,
    pub setup: crate::setup::SetupPage,
    pub services: crate::project_services::ServicesPage,
    pub triggers: crate::triggers::TriggersPage,
    pub dependencies: crate::dependencies::DependenciesPage,
    /// The timer on a ticket, in the header.
    pub timer: crate::ticket_timer::TimerView,
    /// The header's Search, a floating panel over the page.
    pub search: crate::search::SearchPanel,
    /// The AI Guide, the first tab of Tools' AI tab.
    pub ai_guide: crate::ai_guide::GuidePanel,
    /// Tools' AI tab: the Guide, the chats, and every chat running.
    pub ai_chats: crate::ai_chat::ChatsPanel,
    /// The project's tests and their coverage.
    pub tests: crate::tests_page::TestsPage,
    pub runbooks: crate::runbooks::RunbooksPage,
    pub agents: crate::agents::AgentsPage,
    after_open: Option<String>,
    /// A search result to show once the project Git Across Repos asked to open opens.
    after_open_found: Option<crate::search::Go>,
    pub variables: crate::variables::Variables,
    /// The theme category the Theme tool shows.
    pub theme_category: usize,
    /// Where the theme category is kept with the project.
    theme_kept: crate::kept_tab::KeptTab,
    /// The page's alerts, newest first: their text and variant.
    pub alerts: Vec<(String, String)>,
    /// What an alert offers (its text, the button's words, the route it opens), such as a log pattern's runbook.
    pub alert_actions: Vec<(String, String, String)>,
    /// The project `alerts` are for (its id, empty with none open), and the other projects' alerts and their offers,
    /// kept for when each opens again: alerts stay with the project they were made in.
    alerts_for: String,
    other_alerts: std::collections::HashMap<String, ProjectAlerts>,
    pub favorites: crate::favorites::Favorites,
    /// The favorite waiting for trust that Favorites was gone to for (`route_favorite_trust`).
    trust_routed: Option<String>,
    /// The project's pages, drawn natively.
    pub pages: crate::pages::Pages,
    /// The app's home, Settings.
    pub home: crate::home::Home,
    /// The Navigation Manager page.
    pub nav_manager: crate::nav_manager::NavManager,
    /// New Page, Rename, Move and Delete Page, from the page bar and the nav's menus.
    pub page_manage: crate::page_manage::PageManage,
    pub plugin_page: crate::plugin_page::PluginPage,
    pub peer_screen: crate::peer_screen::PeerScreen,
    pub plugin_nav: crate::plugin_page::PluginNav,
    /// What app.js did for the whole app: startup, opening and closing projects, saving.
    pub core: crate::core::Core,
    /// Plugins' notifications, in the Alerts tool.
    pub notifications: crate::notifications::Notifications,
    /// Alerts to pop up over the page: text and variant.
    toasts: Vec<(String, String)>,
    /// Where the Help button was last drawn, for alerts to stay off it.
    help_pill: Option<Rect>,
    /// The project is being closed (it was removed, or the current project cleared).
    closing: bool,
    /// The open project's folder while `app-current-project` was last seen kept for it.
    kept_open: Option<String>,
    /// The Tools drawer's Account tab.
    pub account: crate::account::Account,
    /// The Tools drawer's Plugins tab, and its Languages and Themes beside it (`plugins_tab` 1 and 2).
    pub plugins: crate::plugins::Plugins,
    pub languages: crate::languages::Languages,
    pub themes: crate::theme_packages::ThemePackages,
    pub plugins_tab: usize,
    /// The app's page of text shown (`NativePage::Doc`): its route.
    pub doc: String,
    /// The page's Help is open.
    pub help_open: bool,
    /// The window's size when it's drawn whole (`window_ui`), which the Help bubble moves within.
    window_size: Option<Vec2>,
    /// Help shows in a borderless window of its own (`help_window_ui`), which the window around the app opens while
    /// this is on, rather than in the page.
    pub help_detached: bool,
    /// That window's size, kept with the app.
    pub help_window_size: Vec2,
    /// The window around the app can open help's window under the pointer and hand it a drag going on (X11, Windows,
    /// macOS; never Wayland, where an app can't place a window): dragging the bubble or panel past the window's edge
    /// then detaches it.
    pub help_drag_out_ok: bool,
    /// Help detached by a drag out of the window: where its window is held, from its corner, for the window around
    /// the app to open it under the pointer and carry on the drag (taken when it does).
    pub help_drag_out: Option<Vec2>,
    /// The Help bubble's place, as its distance from the window's right and bottom (Web UI's from the page's), once
    /// moved.
    pub help_at: Option<Vec2>,
    /// The Help panel's place and size in the page, once moved or sized.
    pub help_panel: Option<Rect>,
    /// What's held of the Help bubble or panel: where in it the pointer took it, and whether it has moved yet.
    help_grab: Option<(Vec2, bool)>,
    /// What's held of the Help panel (its header or corner): where the pointer took it, and whether it moved.
    help_panel_grab: Option<(Vec2, bool)>,
    /// The Help panel's corner is what's held (sizing it), not its header (moving it).
    help_panel_sizing: bool,
    help_restored: bool,
    /// The Feedback dialog, while it's open: the message typed, and what sending it said.
    pub feedback: Option<(String, Option<(String, &'static str)>)>,
    feedback_inbox: std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>,
    /// Why a link followed couldn't be opened in the browser, with where it was followed from (and the doc page's
    /// route, for one followed on a doc page), as it lands.
    link_inbox: std::sync::Arc<std::sync::Mutex<Option<(LinkFrom, String, String)>>>,
    /// The warning that Claude Code's sign-in is about to end.
    claude_login: crate::claude_login::ClaudeLogin,
    /// Claude Code's sign-in started from an alert's Sign In: its terminal, or why it couldn't start.
    sign_in_inbox: std::sync::Arc<std::sync::Mutex<Option<Result<String, String>>>>,
    /// Why values kept with the project (a tab last shown, folders left open) couldn't be, to say in the alerts.
    kept_failures: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    /// That failure, said where the link was (Help, a doc page) until closed.
    link_note: Option<(LinkFrom, String)>,
    /// The doc page a doc link's failure belongs to: said only there, and dropped once another doc page shows
    /// (2026-12-09: it showed on every doc page until closed).
    link_note_doc: String,
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
    /// The page drawn natively in the webview's place, when one is shown: the focused pane's (`page_panes`).
    pub native_page: Option<NativePage>,
    /// The page area's panes, and every tab's page but the focused one's.
    pub panes: page_panes::PagePanes,
    /// Whether the nav shows docked beside the page (its close button hides it; while it's hidden the favorites bar's
    /// logo opens the start menu, whose Dock shows it again; it's never open undocked), and on which side the nav and
    /// the Tools drawer are.
    pub nav_open: bool,
    /// The nav's width: its content's (the widest link shown), at least `nav_least` (`nav_ui`).
    pub nav_w: f32,
    /// The start menu's width: as wide as the widest of every link, those in closed folders too, so it's as wide
    /// whichever are open.
    menu_w: f32,
    /// The nav's folders, by their place, as they open and close (`measure_nav`).
    nav_folds: std::collections::HashMap<String, NavFold>,
    /// Where the bar's Tools button was last drawn: a press there toggles the drawer itself, never closing it first.
    tools_button: Option<Rect>,
    /// How wide the bar's buttons were last drawn, for placing them against its right end.
    bar_buttons_w: f32,
    /// The bar's room for its title, favorites and buttons, as last drawn.
    bar_room: f32,
    /// The nav's pages' height and the project picker's, as last drawn, for laying the nav out from the bottom up.
    nav_list_h: f32,
    nav_picker_h: f32,
    /// The project whose pages the nav last scrolled to the bottom of (those nearest the picker show first).
    nav_scrolled_for: Option<String>,
    pub nav_right: bool,
    pub tools_left: bool,
    /// Whether each drawer is docked beside the page or floats over it, as Web UI's drawers are (`docked` in their
    /// saved state): the nav docked unless set otherwise, the Tools drawer floating.
    pub nav_docked: bool,
    pub tools_docked: bool,
    /// The Tools tabs shown as icons (Web UI's tabs' toggle).
    pub tools_icons: bool,
    /// The project Plugins' tab was read back for.
    plugins_tab_for: String,
    /// Closed while docked: it docks again when it next opens (Web UI's drawer's `dock-on-open`).
    pub tools_dock_on_open: bool,
    /// Where a floating drawer was drawn in a window drawn whole (winit's), so a press there isn't one outside it.
    floating: Vec<Rect>,
    /// The Tools drawer's width, as the user sized it by its edge.
    pub tools_w: f32,
    /// While the Tools drawer's edge is dragged: how far into the drawer it was taken hold of, so the edge stays that
    /// far from the pointer.
    tools_grab: Option<f32>,
    /// The floating nav and Tools drawers coming in, where each is drawn in an area of its own (GTK's).
    drawer_motion: [DrawerMotion; 2],
    /// The window is being drawn whole (`window_ui`): floating drawers are popup areas there, which come and go by
    /// themselves.
    whole: bool,
    /// The window is drawn whole and narrower than `PHONE_W`. The drawers' saved places are the computer's: nothing
    /// done on a phone changes them.
    phone: bool,
    /// The height the start menu's buttons and favorites took on a phone, as last drawn.
    phone_menu_h: f32,
    /// The page Tools opened over on a phone.
    phone_tools_over: Option<(String, Option<NativePage>)>,
    /// The drawers' sides and the Tools width were read from the app's data (`app-drawer-nav`, `app-drawer-shared`,
    /// as the web app keeps them).
    drawers_restored: bool,
    /// The nav's project picker.
    pub project_picker: crate::project_picker::ProjectPicker,
    /// The project picker in the favorites bar beside its logo while the nav isn't docked open (a picker of its own:
    /// its icons are given to the bar's context, an area of its own in GTK's window).
    pub bar_picker: crate::project_picker::ProjectPicker,
    /// The nav's folders that are open, by name.
    pub open_groups: std::collections::HashSet<String>,
    /// The project whose folders `open_groups` was read from (`NAV_OPEN_KEY`).
    open_groups_for: Option<String>,
    /// The page (and how many links) the nav last opened folders for.
    nav_opened_for: (String, usize),
    /// The nav's logo, once given to the nav's context (None until then, or when it can't be).
    logo: Option<Option<fabric_ui::TextureId>>,
    /// The logo at the left of the favorites bar while the nav isn't docked open, given to that bar's context (an area
    /// of its own in GTK's window, so a texture of its own).
    bar_logo: Option<Option<fabric_ui::TextureId>>,
    /// The start menu: the nav's links, projects and screens in a panel sized to them over the favorites bar, opened
    /// by the bar's logo while the nav isn't docked open (the nav panel itself only ever shows docked).
    pub start_menu: bool,
}

/// A project's alerts (text and variant, newest first) and what they offer (text, button, route), kept while another
/// project is open.
type ProjectAlerts = (Vec<(String, String)>, Vec<(String, String, String)>);

/// The Stoic Dreams logo with Task Proxy's name, as the web nav's `webui-stoic-dreams-logo` draws it (a picture of it,
/// 256 pixels square).
pub(crate) const LOGO: &[u8] = include_bytes!("../assets/nav-logo.png");

impl Shell {
    /// `wake` draws the window again, from any thread, when something arrives for it.
    pub fn new(app: AppCtx, wake: std::sync::Arc<dyn Fn() + Send + Sync>) -> Shell {
        crate::icons::init(&app, wake.clone());
        crate::webui_md::init(&app, wake.clone());
        Shell {
            window: None,
            tray: None,
            tray_runs: std::sync::Arc::default(),
            terminals: crate::terminals::Terminals::new(app.clone(), wake.clone()),
            processes: crate::processes::Processes::new(app.clone(), wake.clone()),
            files: crate::files::Files::new(app.clone(), wake.clone()),
            git: crate::git::Git::new(app.clone(), wake.clone()),
            repos: crate::repos::Repos::new(app.clone(), wake.clone()),
            logs: crate::logs::Logs::new(app.clone(), wake.clone()),
            parts: crate::parts::PartsPage::new(app.clone(), wake.clone()),
            tasks: crate::tasks::TasksPage::new(app.clone(), wake.clone()),
            servers: crate::servers::ServersPage::new(app.clone(), wake.clone()),
            databases: crate::databases::DatabasesPage::new(app.clone(), wake.clone()),
            vpn: crate::vpn::VpnPage::new(app.clone(), wake.clone()),
            setup: crate::setup::SetupPage::new(app.clone(), wake.clone()),
            services: crate::project_services::ServicesPage::new(app.clone(), wake.clone()),
            triggers: crate::triggers::TriggersPage::new(app.clone(), wake.clone()),
            dependencies: crate::dependencies::DependenciesPage::new(app.clone(), wake.clone()),
            timer: crate::ticket_timer::TimerView::default(),
            search: crate::search::SearchPanel::new(app.clone(), wake.clone()),
            ai_guide: crate::ai_guide::GuidePanel::new(app.clone(), wake.clone()),
            ai_chats: crate::ai_chat::ChatsPanel::new(app.clone(), wake.clone()),
            tests: crate::tests_page::TestsPage::new(app.clone(), wake.clone()),
            runbooks: crate::runbooks::RunbooksPage::new(app.clone(), wake.clone()),
            agents: crate::agents::AgentsPage::new(app.clone(), wake.clone()),
            after_open: None,
            after_open_found: None,
            variables: crate::variables::Variables::new(app.clone(), wake.clone()),
            theme_category: 0,
            theme_kept: crate::kept_tab::KeptTab::new("_themeTab"),
            alerts: Vec::new(),
            alerts_for: String::new(),
            other_alerts: std::collections::HashMap::new(),
            alert_actions: Vec::new(),
            favorites: crate::favorites::Favorites::new(app.clone(), wake.clone()),
            trust_routed: None,
            pages: crate::pages::Pages::new(app.clone(), wake.clone()),
            home: crate::home::Home::new(app.clone(), wake.clone()),
            account: crate::account::Account::new(app.clone(), wake.clone()),
            nav_manager: crate::nav_manager::NavManager::new(app.clone(), wake.clone()),
            page_manage: crate::page_manage::PageManage::new(app.clone(), wake.clone()),
            plugin_page: crate::plugin_page::PluginPage::new(app.clone(), wake.clone()),
            peer_screen: crate::peer_screen::PeerScreen::new(app.clone(), wake.clone()),
            plugin_nav: crate::plugin_page::PluginNav::new(app.clone(), wake.clone()),
            core: crate::core::Core::new(app.clone(), wake.clone()),
            notifications: crate::notifications::Notifications::new(app.clone(), wake.clone()),
            toasts: Vec::new(),
            help_pill: None,
            closing: false,
            kept_open: None,
            plugins: crate::plugins::Plugins::new(app.clone(), wake.clone()),
            languages: crate::languages::Languages::new(app.clone(), wake.clone()),
            themes: crate::theme_packages::ThemePackages::new(app.clone(), wake.clone()),
            plugins_tab: 0,
            doc: String::new(),
            help_open: false,
            window_size: None,
            help_detached: false,
            help_drag_out_ok: false,
            help_drag_out: None,
            help_window_size: HELP_WINDOW_SIZE,
            help_at: None,
            help_panel: None,
            help_grab: None,
            help_panel_grab: None,
            help_panel_sizing: false,
            help_restored: false,
            feedback: None,
            feedback_inbox: std::sync::Arc::default(),
            link_inbox: std::sync::Arc::default(),
            claude_login: crate::claude_login::ClaudeLogin::new(app.clone(), wake.clone()),
            sign_in_inbox: Default::default(),
            kept_failures: std::sync::Arc::default(),
            link_note_doc: String::new(),
            link_note: None,
            wake: wake.clone(),
            native_page: Some(NativePage::Home),
            panes: page_panes::PagePanes::default(),
            nav_open: true,
            nav_w: NAV_W,
            menu_w: 0.0,
            nav_folds: std::collections::HashMap::new(),
            tools_button: None,
            // (Until they're measured: about as wide as eight of them)
            bar_buttons_w: 352.0,
            bar_room: 0.0,
            nav_list_h: 0.0,
            nav_picker_h: 44.0,
            nav_scrolled_for: None,
            nav_right: false,
            tools_left: false,
            nav_docked: true,
            tools_docked: false,
            phone: false,
            phone_menu_h: 92.0,
            phone_tools_over: None,
            tools_icons: false,
            plugins_tab_for: String::new(),
            tools_dock_on_open: false,
            floating: Vec::new(),
            tools_w: PANEL_W,
            tools_grab: None,
            drawer_motion: Default::default(),
            whole: false,
            drawers_restored: false,
            open_groups: std::collections::HashSet::new(),
            open_groups_for: None,
            nav_opened_for: (String::new(), 0),
            project_picker: crate::project_picker::ProjectPicker::new(app.clone(), wake.clone()),
            bar_picker: crate::project_picker::ProjectPicker::new(app.clone(), wake.clone()),
            logo: None,
            bar_logo: None,
            start_menu: false,
            panel: None,
            app,
            page: PageInfo {
                path: String::from("/"),
                ..PageInfo::default()
            },
        }
    }

    /// A remote browser's screen opening (`remote_screens`): on the open project's page last shown, else Home.
    pub fn open_remote(&mut self) {
        self.core.follow_project();
        let page = taskproxy::shell_view::project_page(&self.app).filter(|p| p.starts_with('/')).unwrap_or_else(|| String::from("/"));
        self.go(&page);
    }

    /// Shows a page, as a link to it in the app does: in the tab holding it when one does (`page_panes`), else in a new
    /// tab of the focused pane once the page area is split, or in place of the focused pane's page while it isn't.
    pub fn go(&mut self, path: &str) {
        if !self.panes_follow_project() && !self.panes.drawing {
            self.sync_held();
        }
        if self.go_to_tab(path) || self.open_tab_here(path) {
            return;
        }
        self.go_here(path);
        if !self.panes.drawing {
            self.sync_held();
        }
    }

    /// Shows a page in the tab the shell holds.
    fn go_here(&mut self, path: &str) {
        // Leaving a project's page with unsaved changes asks first (the page's Unsaved Changes), which goes on from there
        if self.native_page == Some(NativePage::Page) && path != self.page.path && self.pages.ask_to_leave(path) {
            return;
        }
        // Its tab closing, once its Unsaved Changes are answered
        if path == page_panes::CLOSE_TAB {
            self.close_held();
            return;
        }
        self.panes.held_before = false;
        // Home: Settings, or the security key and first project before them, drawn natively
        if path == "/" {
            self.native_page = Some(NativePage::Home);
            self.page.path = String::from("/");
            self.home.refresh();
            return;
        }
        // The app's pages of text are drawn natively
        if path != "/" && crate::app_pages::doc_title(path).is_some() {
            self.native_page = Some(NativePage::Doc);
            self.doc = path.to_string();
            self.page.path = path.to_string();
            return;
        }
        // A project's page is drawn natively
        if is_page_path(path) {
            self.native_page = Some(NativePage::Page);
            self.page.path = path.to_string();
            self.pages.open(&path[1..]);
            return;
        }
        // A plugin's page is drawn natively
        if let Some((plugin, page, params)) = crate::plugin_page::parse_url(path) {
            self.native_page = Some(NativePage::Plugin);
            self.page.path = path.to_string();
            self.plugin_page.open(&plugin, &page, params);
            return;
        }
        // Another computer's screen, which a remote screen can't show (no command goes on from it)
        if let Some(desktop_id) = crate::peer_screen::PeerScreen::parse(path) {
            self.native_page = Some(NativePage::Peer);
            self.page.path = path.to_string();
            let name = self.account.remote.peer_name(desktop_id);
            self.peer_screen.open(desktop_id, &name);
            return;
        }
        // A link to log lines: the Logs page at them
        if let Some((source, line, count)) = crate::logs::parse_link(path) {
            self.native_page = Some(NativePage::Logs);
            self.logs.open_link(&source, &line, count);
            return;
        }
        if let Some(page) = SCREENS.iter().copied().find(|page| page.path() == path) {
            self.native_page = Some(page);
            return;
        }
        // A route with no page
        self.native_page = Some(NativePage::NotFound);
        self.page.path = path.to_string();
    }

    /// What the core did, acted on: the app's data read, a project opened (shown on its last page) or closed, and
    /// what to say; a project closed when it's no longer the current one; and the page shown kept as the project's.
    pub fn tick(&mut self) {
        // (Every window draws the header, which ticks: GTK's draws no `window_ui`)
        self.restore_drawers();
        self.notifications.tick();
        for unread in self.notifications.take_unread() {
            self.alert(unread, String::from("warning"));
        }
        for n in std::mem::take(&mut self.notifications.popups) {
            self.toasts.push((n.title.clone(), n.theme.to_string()));
        }
        for done in self.core.take() {
            match done {
                crate::core::Done::Started => self.home.refresh(),
                crate::core::Done::Opened { page, .. } => {
                    self.home.refresh();
                    // (Git Across Repos opened it for a page of its own, such as its Git Controller)
                    let page = self.after_open.take().unwrap_or(page);
                    self.go(&page);
                    if let Some(go) = self.after_open_found.take() {
                        self.go_to_found(go);
                    }
                    // Tools, when open, shows the tool last shown in this project
                    if self.panel.is_some()
                        && let Some(tool) = self.kept_tool()
                    {
                        self.set_panel(Some(tool));
                    }
                }
                crate::core::Done::Closed => {
                    self.closing = false;
                    self.go("/");
                }
                crate::core::Done::Alert(text, variant) => self.alert(text, variant.to_string()),
                crate::core::Done::Failed => {}
            }
        }
        // AI commit messages kept for a project that wasn't open go into it once it is
        if !self.core.busy() {
            self.git.take_ai();
            for note in crate::git::apply_pending_drafts(&self.app) {
                self.alert(note, String::from("info"));
            }
        }
        // (Closed by letting go of `app-current-project`, as the header's Close does. It's also missing for a moment
        // while another window opens one, before that's kept, so only one it was kept for closes: 2027-01-01)
        let open = shell_view::open_project_path(&self.app);
        let kept = !shell_view::app_value(&self.app, "app-current-project").is_null();
        if kept {
            self.kept_open = open.clone();
        }
        if !self.closing && !kept && !self.core.busy() && shell_view::app_data_loaded(&self.app) && open.is_some() && self.kept_open == open {
            self.closing = true;
            self.flush_for_close();
            self.core.close_project();
        }
        let route = match self.native_page {
            Some(NativePage::Page | NativePage::Plugin | NativePage::Doc) => Some(self.page.path.clone()),
            Some(NativePage::Home) => Some(String::from("/")),
            Some(NativePage::Favorites | NativePage::NotFound | NativePage::Peer) | None => None,
            Some(page) => Some(page.path().to_string()),
        };
        if let Some(route) = route {
            self.core.page_shown(&route);
        }
    }

    /// Opens the saved project at `path`: what the screens have waiting to be kept for the project open now (Files'
    /// and Pages' drafts, kept once typing pauses) is sent first, and the project opens in turn after it, so it lands
    /// in that project (2026-12-10: a draft typed just before switching was sent for a project no longer open, and
    /// dropped).
    fn open_project(&mut self, name: &str, path: &str) {
        self.flush_for_close();
        self.core.open_project(name, path);
    }

    /// Sends what every screen has waiting to be kept (drafts and settings kept once typing pauses), as the window
    /// closes or another project opens, before everything is saved.
    pub fn flush_for_close(&mut self) {
        self.pages.keep_draft();
        for pages in self.other_pages() {
            pages.keep_draft();
        }
        self.files.flush();
        self.git.keep_message();
        self.home.ai.flush_instructions(true);
        // (What was typed in an Instructions for AI dialog, saved before the window closes)
        self.home.import_ai.instructions.flush();
        self.terminals.ai.instructions.flush();
    }

    /// The isolated web views the native page wants this frame, what was asked of them, addresses to open in the
    /// browser, and where the web views tell what they did. None wanted while no native page with sites shows.
    pub fn take_sites(&mut self) -> SiteFrame {
        // (Each screen's sites; only the one shown wants its web views)
        // (Every pane's page shares one place for what its websites did)
        let mut frame = SiteFrame { requests: Vec::new(), commands: Vec::new(), open: Vec::new(), events: self.pages.sites.events.clone() };
        let (files, git) = (self.pane_shows(NativePage::Files), self.pane_shows(NativePage::Git));
        let held = self.native_page;
        let mut all: Vec<(bool, &mut crate::site_view::Sites)> = vec![(held == Some(NativePage::Page), &mut self.pages.sites), (files, &mut self.files.sites), (git, &mut self.git.sites)];
        let mut kept: Vec<(bool, &mut crate::site_view::Sites)> = Vec::new();
        for (page, pages) in self.panes.shown_pages() {
            kept.push((page == Some(NativePage::Page), &mut pages.sites));
        }
        all.append(&mut kept);
        for (shown, sites) in all {
            let (mut requests, commands) = sites.take();
            frame.open.append(&mut sites.open);
            frame.commands.extend(commands);
            if shown {
                frame.requests.append(&mut requests);
            }
        }
        frame
    }


    /// The whole window of `size` points, for a window drawn whole (winit's): the nav down one side, the Tools
    /// drawer down the other when open, and between them the header, the page (left for the webview, `page_rect`,
    /// unless a native page shows) and the favorites bar.
    pub fn window_ui(&mut self, ui: &mut Ui, size: Vec2) {
        // (The app's theme and accessibility settings, as the page has them)
        crate::look::apply(ui, &self.app);
        self.alerts_follow_project();
        self.phone = size.x < PHONE_W;
        self.restore_drawers();
        let top = title_bar_top(&self.app);
        if self.phone {
            self.phone_ui(ui, size, top);
            return;
        }
        let laid = |shell: &Self| {
            let l = layout_docked(size, shell.nav_open.then_some(shell.nav_w), shell.panel.is_some().then_some(shell.tools_w), shell.nav_right, shell.tools_left, shell.nav_docked, shell.tools_docked);
            if top { bar_on_top(l) } else { l }
        };
        let mut l = laid(self);
        // The Tools drawer being sized is drawn at the pointer of this frame, not where it was last frame
        if let Some(w) = self.tools_w_dragged(ui, l.tools)
            && w != self.tools_w
        {
            self.tools_w = w;
            l = laid(self);
        }
        self.whole = true;
        self.window_size = Some(size);
        // (A floating drawer is drawn last, over the page, and takes the pointer where it is)
        self.floating = [(l.nav, self.nav_docked), (l.tools, self.tools_docked)].into_iter().filter_map(|(r, docked)| r.filter(|_| !docked)).collect();
        if let Some(nav) = l.nav.filter(|_| self.nav_docked) {
            self.nav_ui(&mut ui.child_ui(nav, Direction::Vertical));
        }
        if self.shows_native() {
            self.native_page_ui(&mut ui.child_ui(l.page, Direction::Vertical));
        }
        self.favorites_ui(&mut ui.child_ui(l.favorites, Direction::Vertical));
        if let Some(tools) = l.tools {
            if self.tools_docked {
                self.panel_ui(&mut ui.child_ui(tools, Direction::Vertical));
            } else {
                // (Sliding in from its edge as it opens, and back out as it closes)
                let out = if self.tools_left { -tools.width() } else { tools.width() };
                ui.floating_area("tools-floating", tools, |ui| {
                    self.panel_ui(ui);
                    ui.area_motion(Motion::slide(vec2(out, 0.0)));
                });
            }
        }
        if let Some(nav) = l.nav.filter(|_| !self.nav_docked) {
            let out = if self.nav_right { nav.width() } else { -nav.width() };
            ui.floating_area("nav-floating", nav, |ui| {
                self.nav_ui(ui);
                ui.area_motion(Motion::slide(vec2(out, 0.0)));
            });
        }
        self.whole = false;
    }

    /// `window_ui` on a phone: the page across the whole window with the bar under it (or over it, `top`), and Tools
    /// over the page while it's open. The nav is the start menu, whatever it is on the computer.
    fn phone_ui(&mut self, ui: &mut Ui, size: Vec2, top: bool) {
        let l = layout_docked(size, None, None, false, false, true, true);
        let l = if top { bar_on_top(l) } else { l };
        self.whole = true;
        self.window_size = Some(size);
        self.floating = if self.panel.is_some() { vec![l.page] } else { Vec::new() };
        if self.shows_native() {
            self.native_page_ui(&mut ui.child_ui(l.page, Direction::Vertical));
        }
        self.favorites_ui(&mut ui.child_ui(l.favorites, Direction::Vertical));
        if self.panel.is_some() {
            let shown = (self.page.path.clone(), self.native_page);
            // (A page gone to since it opened, from it or by a key, is under it)
            if self.phone_tools_over.get_or_insert_with(|| shown.clone()) != &shown {
                self.set_panel(None);
            }
        }
        if self.panel.is_none() {
            self.phone_tools_over = None;
        } else {
            ui.floating_area("tools-floating", l.page, |ui| {
                self.panel_ui(ui);
                ui.area_motion(Motion::slide(vec2(0.0, l.page.height())));
            });
            // (Gone somewhere from it: closed in the next frame)
            if self.phone_tools_over.as_ref().is_some_and(|over| *over != (self.page.path.clone(), self.native_page)) {
                ui.request_repaint();
            }
        }
        self.whole = false;
    }

    /// While the Tools drawer's edge is held (laid out at `tools`): the width the pointer gives it now, as `panel_ui`
    /// works it out once drawn, so it's drawn sized this frame rather than the next.
    fn tools_w_dragged(&self, ui: &mut Ui, tools: Option<Rect>) -> Option<f32> {
        let (grab, tools) = (self.tools_grab?, tools?);
        let input = ui.ctx().input();
        let p = input.pointer.filter(|_| input.primary.down)?;
        let reach = if self.tools_left { p.x - tools.min.x } else { tools.max.x - p.x };
        Some((reach - grab).clamp(TOOLS_MIN_W, TOOLS_MAX_W))
    }

    /// How far in a floating drawer (`which`: 0 the nav, 1 Tools) drawn in an area of its own (GTK's) has come, eased:
    /// it slides in from its edge as it opens (`ENTER`), asking for frames meanwhile. 1 when docked, closed, drawn in
    /// a window drawn whole (its popup area moves it there, `area_motion`), or with motion reduced.
    fn drawer_shown(&mut self, ui: &mut Ui, which: usize) -> f32 {
        self.watch_drawers();
        let floating_open = if which == 0 { self.nav_open && !self.nav_docked } else { self.panel.is_some() && !self.tools_docked };
        let reduced = ui.theme().reduce_motion;
        let m = &mut self.drawer_motion[which];
        // Closed while floating: it slides back out, its area shown until it's out (`drawer_leaving`)
        if m.leaving {
            let now = ui.ctx().input().time;
            let since = *m.out_since.get_or_insert(now);
            let t = ((now - since).max(0.0) / fabric_ui::widgets::animate::EXIT) as f32;
            if reduced || t >= 1.0 {
                (m.leaving, m.out_since) = (false, None);
                return 0.0;
            }
            ui.request_repaint();
            return 1.0 - fabric_ui::widgets::animate::ease_out(t);
        }
        let still = self.whole || !floating_open || reduced;
        if still {
            (m.fresh, m.since) = (false, None);
            return 1.0;
        }
        let now = ui.ctx().input().time;
        // (Timed by the clock of the area it's drawn in)
        if std::mem::take(&mut m.fresh) {
            m.since = Some(now);
        }
        let Some(since) = m.since else { return 1.0 };
        let t = ((now - since).max(0.0) / fabric_ui::widgets::animate::ENTER) as f32;
        if t >= 1.0 {
            m.since = None;
            return 1.0;
        }
        ui.request_repaint();
        fabric_ui::widgets::animate::ease_out(t)
    }

    /// Notes each floating drawer opening (seen closed, then open), whichever area's frame sees it first: the drawer
    /// starts to come in its own area's next frame.
    fn watch_drawers(&mut self) {
        let open = [self.nav_open && !self.nav_docked, self.panel.is_some() && !self.tools_docked];
        let floating = [!self.nav_docked, !self.tools_docked];
        let whole = self.whole;
        for ((m, open), floating) in self.drawer_motion.iter_mut().zip(open).zip(floating) {
            if open && !m.seen {
                (m.fresh, m.leaving, m.out_since) = (true, false, None);
            }
            // (Closed, not docked: in an area of its own it slides out; a window drawn whole slides its popup out)
            if !open && m.seen && floating && !whole {
                (m.leaving, m.out_since, m.since) = (true, None, None);
            }
            m.seen = open;
        }
    }

    /// Whether floating drawer `which` (0 the nav, 1 Tools), drawn in an area of its own (GTK's), is closed but still
    /// sliding out, so its area stays shown until it's out. It closed in any area's frame: the drawer's own area sees
    /// it on its next.
    pub fn drawer_leaving(&self, which: usize) -> bool {
        let m = &self.drawer_motion[which];
        let (open, floating) = if which == 0 { (self.nav_open, !self.nav_docked) } else { (self.panel.is_some(), !self.tools_docked) };
        floating && !open && (m.leaving || m.seen)
    }

    /// Closes the floating drawers when the pointer is pressed in `ui` outside them, as Web UI's app closes a drawer
    /// on a click anywhere else: called by the areas a floating drawer isn't drawn in (the header, the page, the
    /// favorites bar, and the other drawer).
    pub fn close_floating_on_press(&mut self, ui: &mut Ui, own: Option<&str>) {
        self.close_floating_on_press_except(ui, own, None);
    }

    /// `close_floating_on_press`, a press in `except` not counted (a button that toggles a drawer itself).
    fn close_floating_on_press_except(&mut self, ui: &mut Ui, own: Option<&str>, except: Option<Rect>) {
        let input = ui.ctx().input();
        let (pressed, at) = (input.primary.pressed || input.secondary.pressed, input.pointer);
        let Some(at) = at.filter(|_| pressed) else { return };
        // (A popup counts only where it takes the pointer: the Help bubble floats over the whole page, taking it only
        // on itself)
        if !ui.max_rect().contains(at) || except.is_some_and(|r| r.contains(at)) || self.floating.iter().any(|r| r.contains(at)) || ui.ctx().on_popup(at) {
            return;
        }
        if self.tools_over_page() && own != Some("tools") && self.panel.is_some() {
            self.set_panel(None);
        }
        if !self.nav_docked && !self.phone && own != Some("nav") && self.nav_open {
            self.nav_open = false;
        }
        if own != Some("menu") {
            self.start_menu = false;
        }
    }

    /// Whether Tools, while open, is over the page rather than beside it: floating, or on a phone.
    fn tools_over_page(&self) -> bool {
        self.phone || !self.tools_docked
    }

    fn set_panel(&mut self, panel: Option<Panel>) {
        // Processes reads the computer's processes only while it shows.
        if self.panel == Some(Panel::Processes) && panel != Some(Panel::Processes) {
            self.processes.close();
        }
        // As Web UI's drawer: a docked drawer is always shown, so closing it undocks it, marked to dock again when it
        // next opens (kept with the app, so that holds after a restart too)
        let (was_open, opens) = (self.panel.is_some(), panel.is_some());
        let mut changed = false;
        if self.phone {
            // (The computer's drawer stays as it is there)
        } else if was_open && !opens && self.tools_docked {
            (self.tools_docked, self.tools_dock_on_open, changed) = (false, true, true);
        } else if !was_open && opens && self.tools_dock_on_open {
            (self.tools_docked, self.tools_dock_on_open, changed) = (true, false, true);
        }
        // (Opened over the page, it takes the start menu's place: the menu would stay open under it)
        if !was_open && opens && self.tools_over_page() {
            self.start_menu = false;
        }
        let switched = panel.is_some() && panel != self.panel;
        self.panel = panel;
        if changed {
            self.save_drawer("app-drawer-shared", if self.tools_left { "left" } else { "right" }, Some(self.tools_w));
        }
        // The tool shown is kept with the open project, so Tools opens on it again there (after a restart too)
        if switched && let Some(panel) = panel {
            self.remember_tool(panel);
        }
    }

    /// Keeps the tool shown with the open project (`_toolsTab`, its Tools id).
    fn remember_tool(&self, panel: Panel) {
        if let Some(tool) = TOOLS.iter().find(|t| t.3 == Some(panel)).map(|t| t.0) {
            self.keep_project_value(TOOL_KEY, serde_json::json!(tool));
        }
    }

    /// Sets `key` in the open project's data to `value`. Sent every time, even when the project has it already: a
    /// save of another value may still be on its way, and would otherwise be the last to land (a tool, another, then
    /// the first again before the second's save landed kept the second).
    fn keep_project_value(&self, key: &str, value: serde_json::Value) {
        let Some((id, _)) = shell_view::project_variables(&self.app) else { return };
        self.keep_value_in(&id, key, value);
    }

    /// Keeps `key` as `value` in the project `id`'s data, saying in the alerts when it couldn't be.
    fn keep_value_in(&self, id: &str, key: &str, value: serde_json::Value) {
        let args = serde_json::json!({ "id": id, "patch": { "set": { key: value } }, "screen": "native-shell" });
        let (app, failures, wake) = (self.app.clone(), self.kept_failures.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let kept = match taskproxy::commands::Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            // (Said in the alerts: 2026-12-11, its failure was dropped, and the place left wasn't the one shown next
            // time)
            if let Err(err) = kept {
                if let Ok(mut failures) = failures.lock() {
                    failures.push(err);
                }
                wake();
            }
        });
    }

    /// Says in the alerts why values kept with the project couldn't be.
    fn take_kept_failures(&mut self) {
        let failures = self.kept_failures.lock().map(|mut f| std::mem::take(&mut *f)).unwrap_or_default();
        for err in failures {
            self.alert(format!("Where you left off couldn't be kept with the project: {err}"), String::from("warning"));
        }
    }

    /// Shows `page` in the saved project at `path`, opening the project first when it isn't the open one.
    pub fn open_in_project(&mut self, name: &str, path: &str, page: &str) {
        let open = shell_view::open_project(&self.app).is_some_and(|p| p.path.replace('\\', "/") == path.replace('\\', "/"));
        if open {
            self.go(page);
        } else {
            self.after_open = Some(page.to_string());
            self.open_project(name, path);
        }
    }

    /// Shows a run started on another computer in Terminals, which follows it from there.
    fn follow_remote(&mut self, run: &crate::run_on::RemoteRun) {
        self.terminals.follow_remote(run);
        let project = crate::terminals::peer_project(&run.peer, &run.project_id);
        self.open_screen("terminals", Some(&run.terminal_id), Some(&project));
    }

    /// The tool last shown in the open project, when one was.
    fn kept_tool(&self) -> Option<Panel> {
        let (_, kept) = shell_view::project_value(&self.app, TOOL_KEY)?;
        TOOLS.iter().find(|t| kept.as_str().map(tool_id) == Some(t.0)).and_then(|t| t.3)
    }

    /// The native page's Help, as the web page has it: its heading, and its parts (a heading and an app file each).
    pub fn help_of(&self) -> Option<(&'static str, Vec<(&'static str, &'static str)>)> {
        Some(match self.native_page? {
            NativePage::Files => ("Files Help", vec![("", "d/help/files.md")]),
            NativePage::Git => ("Git Controller Help", vec![("", "d/help/git_controller.md")]),
            NativePage::Repos => ("Git Across Repos Help", vec![("", "d/help/git_across_repos.md")]),
            NativePage::Logs => ("Logs Help", vec![("", "d/help/logs.md")]),
            NativePage::Parts => ("Parts Help", vec![("", "d/help/parts.md")]),
            NativePage::Tasks => ("Tasks Help", vec![("", "d/help/tasks.md")]),
            NativePage::Tests => ("Tests Help", vec![("", "d/help/tests.md")]),
            NativePage::Servers => ("Servers Help", vec![("", "d/help/servers.md")]),
            NativePage::Databases => ("Databases Help", vec![("", "d/help/databases.md")]),
            NativePage::Vpn => ("VPN Help", vec![("", "d/help/vpn.md")]),
            NativePage::Setup => ("Setup Help", vec![("", "d/help/setup.md")]),
            NativePage::Services => ("Services Help", vec![("", "d/help/services.md")]),
            NativePage::Triggers => ("Triggers Help", vec![("", "d/help/triggers.md")]),
            NativePage::Dependencies => ("Dependencies Help", vec![("", "d/help/dependencies.md")]),
            NativePage::Runbooks => ("Runbooks Help", vec![("", "d/help/runbooks.md")]),
            NativePage::Agents => ("Agents Help", vec![("", "d/help/agents.md")]),
            NativePage::Page => ("Page Help", vec![("", "d/help/page_guide.md")]),
            NativePage::Nav => ("Documentation & Navigation Help", vec![("", "d/help/docs_nav.md")]),
            NativePage::Home => ("Settings Help", vec![("Project Management", "d/help/project_management.md"), ("Utilities & Settings", "d/help/utilities_settings.md"), ("AI", "d/help/ai.md")]),
            _ => return None,
        })
    }

    /// The Help bubble, at the page's bottom right until it's dragged elsewhere, and the Help panel it opens, as Web UI's
    /// `webui-page-help`: both dragged anywhere in the page (the panel by its header), the panel sized from its corner,
    /// leaving the page usable, so it can stay open beside it. Where they were left is kept with the app.
    fn help_ui(&mut self, ui: &mut Ui) {
        let Some((heading, parts)) = self.help_of() else {
            self.help_open = false;
            return;
        };
        self.restore_help();
        self.help_pill = None;
        // (Detached, it shows in its own window, `help_window_ui`)
        if self.help_detached && !self.phone {
            self.help_grab = None;
            return;
        }
        // Moved anywhere in the window, over its header, nav and Tools too, as the web app's: the window drawn whole
        // (winit), or the window the page's surface is part of (GTK, whose floating layers come out over the rest of
        // it). Where it starts is the page's corner.
        let page = ui.max_rect();
        let area = match (self.window_size, ui.ctx().host_window_rect()) {
            (_, Some(window)) => window,
            (Some(size), None) => Rect::from_min_size(vec2(0.0, 0.0), size),
            (None, None) => page,
        };
        let theme = ui.theme().clone();
        let (bg, _) = Self::help_colors(ui);
        let label = ui.layout_text("Help", theme.text_size * 1.1, None);
        let h = crate::layout::help_bubble_height(ui);
        let w = label.size.x + h + 24.0;
        let off = self.help_at.unwrap_or(area.max - page.max + vec2(crate::layout::HELP_MARGIN, crate::layout::HELP_MARGIN));
        let x = (area.max.x - w - off.x).clamp(area.min.x, (area.max.x - w).max(area.min.x));
        let y = (area.max.y - h - off.y).clamp(area.min.y, (area.max.y - h).max(area.min.y));
        let pill = Rect::from_min_size(vec2(x, y), vec2(w, h));
        // The button and the panel are one, as Web UI's: opened, the button grows into the panel, and closed, the
        // panel shrinks back into it (no button meanwhile)
        let open = ui.animate_bool_timed("page-help-open", self.help_open, fabric_ui::widgets::animate::ENTER, fabric_ui::widgets::animate::EXIT);
        if open > 0.0 {
            self.help_grab = None;
            self.help_panel_ui(ui, (area, page), heading, &parts, open, pill);
            return;
        }
        if self.phone {
            return;
        }
        self.help_pill = Some(pill);
        // On a floating layer over the page, taking the pointer only where it is: drawn after the page, it's still the
        // one pressed when something on the page under it takes presses too (2026-12-07: on the Git Controller it
        // neither opened nor moved)
        ui.floating_parts("page-help-bubble", area, |ui| {
            let id = ui.make_id("page-help");
            let r = ui.interact(pill, id, Sense::DRAG);
            let pointer = ui.pointer();
            // Dragged past a few points it moves (and the release isn't a click); less, it's a click that opens the panel
            if r.pressed {
                self.help_grab = pointer.map(|p| (p - pill.min, false));
            }
            let mut moved = false;
            if r.is_pointer_down
                && let (Some(p), Some((grab, was))) = (pointer, self.help_grab)
            {
                let to = p - grab;
                if self.help_drag_out_ok && !area.contains(p) && !crate::remote_screens::is_remote() {
                    // (Past the window's edge: help opens in a window of its own, held by its header)
                    self.help_open = true;
                    self.help_detached = true;
                    self.help_drag_out = Some(vec2(48.0, 22.0));
                    self.help_grab = None;
                    self.save_help();
                } else if was || (to - pill.min).length() >= 4.0 {
                    self.help_grab = Some((grab, true));
                    // (Never past the window's far edge, nor its near one when the window is narrower than it)
                    let to = vec2(to.x.min(area.max.x - w).max(area.min.x), to.y.min(area.max.y - h).max(area.min.y));
                    self.help_at = Some(vec2(area.max.x - w - to.x, area.max.y - h - to.y));
                    moved = true;
                }
            }
            let dragged = self.help_grab.is_some_and(|(_, m)| m);
            if r.drag_released || (!r.is_pointer_down && self.help_grab.is_some()) {
                if dragged {
                    self.save_help();
                }
                self.help_grab = None;
            }
            let pill = if moved { Rect::from_min_size(vec2(area.max.x - w - self.help_at.unwrap_or(off).x, area.max.y - h - self.help_at.unwrap_or(off).y), pill.size()) } else { pill };
            ui.paint_rect(pill, if r.hovered { fabric_ui::widgets::mix(bg, Color::WHITE, 0.85) } else { bg }, h / 2.0);
            Self::help_face(ui, pill);
            if r.hovered {
                ui.set_cursor_icon(if dragged { fabric_ui::CursorIcon::Grabbing } else { fabric_ui::CursorIcon::PointingHand });
            }
            ui.access(&r, Role::Button, "Help");
            if r.clicked() && !dragged {
                self.help_open = true;
            }
            ((), vec![pill])
        });
    }

    /// The Help button's colours: its background (the theme's info colour, as Web UI's Help button), and its text's.
    fn help_colors(ui: &Ui) -> (Color, Color) {
        let bg = crate::widgets::color(ui, "info").unwrap_or(ui.theme().accent);
        (bg, crate::widgets::text_on(bg))
    }

    /// The Help button's icon and text, in `pill`.
    fn help_face(ui: &mut Ui, pill: Rect) {
        let (_, ink) = Self::help_colors(ui);
        let label = ui.layout_text("Help", ui.theme().text_size * 1.1, None);
        let side = pill.height() * 0.55;
        crate::icons::paint(ui, "question", Rect::from_min_size(vec2(pill.min.x + 12.0, pill.center().y - side / 2.0), vec2(side, side)), ink);
        ui.paint_galley(vec2(pill.min.x + 18.0 + side, pill.center().y - label.size.y / 2.0), &label, ink);
    }

    /// The Help panel (moved within `area`, starting in `page`'s corner), `open` of the way grown from the Help button
    /// at `pill` (1: open): its header (dragged to move it,
    /// with its close button), its help, and its corner to size it. Growing, its box goes from the button's to its
    /// own, the button's face fading out and the help fading in.
    fn help_panel_ui(&mut self, ui: &mut Ui, (area, page): (Rect, Rect), heading: &str, parts: &[(&str, &str)], open: f32, pill: Rect) {
        let theme = ui.theme().clone();
        let (pill_bg, _) = Self::help_colors(ui);
        let (min_w, min_h): (f32, f32) = (240.0, 120.0);
        let default = {
            // (In the page's top right corner until moved)
            let w = (page.width() * 0.45).clamp(min_w.min(page.width()), 640.0);
            let h = (page.height() * 0.7).max(min_h.min(page.height()));
            Rect::from_min_size(vec2(page.max.x - w - 16.0, page.min.y + 16.0), vec2(w, h))
        };
        // (Over all of a phone's page, never moved or sized)
        let mut kept = if self.phone { page } else { self.help_panel.map(|r| r.translate(area.min)).unwrap_or(default) };
        // Held by its header or corner, it's drawn where the pointer is this frame, never a frame behind it
        let input = ui.ctx().input();
        if open >= 1.0
            && !self.phone
            && let (Some(p), true, Some((g, _))) = (input.pointer, input.primary.down, self.help_panel_grab)
        {
            kept = if self.help_panel_sizing {
                let max = p + g;
                Rect::from_min_max(kept.min, vec2(max.x.max(kept.min.x + min_w), max.y.max(kept.min.y + min_h)))
            } else {
                Rect::from_min_size(p - g, kept.size())
            };
        }
        // (Kept in the page as it's sized)
        let size = vec2(kept.width().clamp(min_w.min(area.width()), area.width()), kept.height().clamp(min_h.min(area.height()), area.height()));
        let at = vec2(kept.min.x.min(area.max.x - size.x).max(area.min.x), kept.min.y.min(area.max.y - size.y).max(area.min.y));
        let rect = Rect::from_min_size(at, size);
        let mut close = false;
        let mut detach = false;
        let mut place: Option<Rect> = None;
        let mut done = false;
        // (The grab is this drag's, taken when it was pressed: one left from a drag whose release wasn't seen, the
        // panel closed while it was held, would move it away from the pointer)
        let mut new_grab = self.help_panel_grab;
        // Moved and sized only once it's open
        let whole = open >= 1.0;
        let lerp = |a: f32, b: f32| a + (b - a) * open;
        let shown = Rect::from_min_max(
            vec2(lerp(pill.min.x, rect.min.x), lerp(pill.min.y, rect.min.y)),
            vec2(lerp(pill.max.x, rect.max.x), lerp(pill.max.y, rect.max.y)),
        );
        ui.floating_area("page-help-panel", shown, |ui| {
            let edge = crate::widgets::color(ui, "info").unwrap_or(theme.accent);
            let radius = lerp(pill.height() / 2.0, theme.radius * 2.0);
            ui.paint_rect(shown, pill_bg.lerp(theme.popup_bg, open), radius);
            ui.paint_stroke(shown, edge.alpha(edge.0[3] * open), radius, 1.0);
            if !whole {
                ui.with_opacity(1.0 - open * 3.0, |ui| Self::help_face(ui, pill));
            }
            ui.with_opacity((open - 0.35) / 0.65, |ui| {
            let header = Rect::from_min_size(rect.min, vec2(rect.width(), 44.0));
            let close_rect = Rect::from_min_size(vec2(header.max.x - 40.0, header.min.y + 6.0), vec2(32.0, 32.0));
            // (A browser's remote screen can't open a window on this computer's desktop for it)
            let detachable = !crate::remote_screens::is_remote();
            let detach_rect = Rect::from_min_size(vec2(close_rect.min.x - 36.0, close_rect.min.y), vec2(32.0, 32.0));
            // The header moves the panel
            let handle = Rect::from_min_max(header.min, vec2(if detachable { detach_rect.min.x } else { close_rect.min.x } - 4.0, header.max.y));
            let hid = ui.make_id("page-help-move");
            let hr = ui.interact(handle, hid, Sense::DRAG);
            let pointer = ui.pointer();
            if hr.pressed {
                new_grab = pointer.map(|p| (p - rect.min, false));
                self.help_panel_sizing = false;
            }
            if whole
                && (hr.is_pointer_down || hr.drag_released)
                && let (Some(p), Some((g, _))) = (pointer, new_grab)
            {
                place = Some(Rect::from_min_size(p - g, rect.size()));
                new_grab = Some((g, true));
                // (Past the window's edge, where the system can carry the drag on: a window of its own)
                if self.help_drag_out_ok && hr.is_pointer_down && !area.contains(p) && detachable {
                    detach = true;
                    self.help_drag_out = Some(g);
                }
            }
            if hr.hovered {
                ui.set_cursor_icon(if hr.is_pointer_down { fabric_ui::CursorIcon::Grabbing } else { fabric_ui::CursorIcon::Grab });
            }
            ui.access(&hr, Role::Button, "Move help");
            ui.tooltip(&hr, "Drag to move");
            let font = theme.heading_size;
            let (title, _) = ui.layout_text_fitted(heading, font, handle.width() - 32.0);
            ui.paint_galley(vec2(header.min.x + 16.0, header.center().y - title.size.y / 2.0), &title, theme.strong_text);
            let mut row = ui.child_ui(close_rect, fabric_ui::Direction::Horizontal { wrap: false });
            if crate::icons::button_tip(&mut row, "xmark", 28.0, "Close help", "Close help").clicked() {
                close = true;
            }
            drop(row);
            if detachable {
                let mut row = ui.child_ui(detach_rect, fabric_ui::Direction::Horizontal { wrap: false });
                if crate::icons::button_tip(&mut row, "window", 28.0, "Detach help", "Detach: help in a window of its own, anywhere on the desktop").clicked() {
                    detach = true;
                }
            }
            // The help, scrolling in the rest of the panel
            let body = Rect::from_min_max(vec2(rect.min.x + 16.0, header.max.y), vec2(rect.max.x - 16.0, rect.max.y - 16.0));
            let mut content = ui.child_ui_clipped(body, fabric_ui::Direction::Vertical);
            let app = self.app.clone();
            let mut link = None;
            let note = &mut self.link_note;
            content.scroll_area(("help", heading), body.height(), |ui| {
                link_note_ui(ui, note, LinkFrom::Help);
                for (part, file) in parts {
                    if let Some(url) = crate::app_pages::help_ui(ui, &app, file, !part.is_empty()) {
                        link = Some(url);
                    }
                }
            });
            drop(content);
            if let Some(url) = link {
                self.follow_link(&url, LinkFrom::Help);
            }
            // Its corner sizes it
            let corner = Rect::from_min_size(rect.max - vec2(16.0, 16.0), vec2(16.0, 16.0));
            let cid = ui.make_id("page-help-size");
            let cr = ui.interact(corner, cid, Sense::DRAG);
            for i in 0..3 {
                let d = 4.0 + i as f32 * 4.0;
                let a = corner.max - vec2(d, 2.0);
                let b = corner.max - vec2(2.0, d);
                let n = vec2(0.7, 0.7);
                ui.paint_corners([a - n, a + n, b + n, b - n], theme.weak_text);
            }
            if cr.pressed {
                new_grab = pointer.map(|p| (rect.max - p, false));
                self.help_panel_sizing = true;
            }
            if whole
                && (cr.is_pointer_down || cr.drag_released)
                && let (Some(p), Some((g, _))) = (pointer, new_grab)
            {
                let max = p + g;
                place = Some(Rect::from_min_max(rect.min, vec2(max.x.max(rect.min.x + min_w), max.y.max(rect.min.y + min_h))));
                new_grab = Some((g, true));
            }
            // Let go (or never held): kept where it was left
            if !(hr.is_pointer_down || cr.is_pointer_down) {
                done = new_grab.is_some_and(|(_, moved)| moved);
                new_grab = None;
            }
            if cr.hovered || cr.is_pointer_down {
                ui.set_cursor_icon(fabric_ui::CursorIcon::ResizeNwSe);
            }
            ui.access(&cr, Role::Splitter, "Resize help");
            // Escape closes it, as Web UI's
            if ui.pointer().is_some_and(|p| rect.contains(p)) && ui.consume_plain_key(fabric_ui::Key::Escape) {
                close = true;
            }
            });
        });
        self.help_panel_grab = new_grab;
        if detach {
            self.help_detached = true;
            self.help_panel_grab = None;
            self.save_help();
        }
        if let Some(r) = place.filter(|_| !self.phone) {
            let r = r.translate(vec2(-area.min.x, -area.min.y));
            // (Drawn where it went at once, not when the pointer next moves)
            if self.help_panel != Some(r) {
                ui.request_repaint();
            }
            self.help_panel = Some(r);
        }
        if done && !self.phone {
            self.save_help();
        }
        if close {
            self.help_open = false;
        }
    }

    /// Reads back where the Help bubble and panel were left (once, when the app's data is read).
    fn restore_help(&mut self) {
        if self.help_restored || !shell_view::app_data_loaded(&self.app) {
            return;
        }
        self.help_restored = true;
        let kept = shell_view::app_value(&self.app, HELP_KEY);
        let num = |v: &serde_json::Value| v.as_f64().map(|n| n as f32);
        if let (Some(right), Some(bottom)) = (num(&kept["right"]), num(&kept["bottom"])) {
            self.help_at = Some(vec2(right, bottom));
        }
        let p = &kept["panel"];
        if let (Some(l), Some(t), Some(w), Some(h)) = (num(&p["left"]), num(&p["top"]), num(&p["width"]), num(&p["height"])) {
            self.help_panel = Some(Rect::from_min_size(vec2(l, t), vec2(w, h)));
        }
        let w = &kept["window"];
        if let (Some(width), Some(height)) = (num(&w["width"]), num(&w["height"])) {
            self.help_window_size = vec2(width.max(240.0), height.max(160.0));
        }
        // (Detached and open when the app closed: it opens detached again)
        if kept["detached"] == true && !crate::remote_screens::is_remote() {
            self.help_detached = true;
            self.help_open = true;
        }
    }

    /// Keeps where the Help bubble and panel are, with the app (as Web UI keeps them in the browser).
    fn save_help(&self) {
        let mut kept = serde_json::json!({});
        if let Some(at) = self.help_at {
            kept["right"] = serde_json::json!(at.x.round());
            kept["bottom"] = serde_json::json!(at.y.round());
        }
        if let Some(r) = self.help_panel {
            kept["panel"] = serde_json::json!({ "left": r.min.x.round(), "top": r.min.y.round(), "width": r.width().round(), "height": r.height().round() });
        }
        kept["window"] = serde_json::json!({ "width": self.help_window_size.x.round(), "height": self.help_window_size.y.round() });
        kept["detached"] = serde_json::json!(self.help_detached && self.help_open);
        let args = serde_json::json!({ "patch": { "set": { HELP_KEY: kept } }, "screen": "native-shell" });
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = taskproxy::commands::Args::new(args) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
            }
        });
    }

    /// The detached Help window's content, filling it: its header (dragged by the system to move the window, see
    /// `help_window_grab`) with the help's title, Attach (back in the page, open) and Close, the help of the page shown
    /// (following it as pages change), and its corner (sizing the window). Escape closes it.
    pub fn help_window_ui(&mut self, ui: &mut Ui) {
        crate::look::apply(ui, &self.app);
        let rect = ui.max_rect();
        let theme = ui.theme().clone();
        let edge = crate::widgets::color(ui, "info").unwrap_or(theme.accent);
        ui.paint_rect(rect, theme.popup_bg, 0.0);
        ui.paint_stroke(rect, edge, 0.0, 1.0);
        let help = self.help_of();
        let heading = help.as_ref().map_or("Help", |h| h.0);
        let header = Rect::from_min_size(rect.min, vec2(rect.width(), HELP_HEADER_H));
        let handle = Rect::from_min_max(header.min, vec2(header.max.x - HELP_BUTTONS_W, header.max.y));
        let (title, cut) = ui.layout_text_fitted(heading, theme.heading_size, handle.width() - 24.0);
        ui.paint_galley(vec2(header.min.x + 16.0, header.center().y - title.size.y / 2.0), &title, theme.strong_text);
        let hr = ui.interact(handle, ui.make_id("help-window-move"), Sense::HOVER);
        ui.access(&hr, Role::Heading, heading);
        if cut {
            ui.tooltip(&hr, heading);
        }
        if hr.hovered {
            ui.set_cursor_icon(fabric_ui::CursorIcon::Grab);
        }
        let buttons = Rect::from_min_size(vec2(header.max.x - HELP_BUTTONS_W + 8.0, header.min.y + 6.0), vec2(HELP_BUTTONS_W - 12.0, 32.0));
        let mut row = ui.child_ui(buttons, fabric_ui::Direction::Horizontal { wrap: false });
        let attach = crate::icons::button_tip(&mut row, "compress", 28.0, "Attach help", "Attach: help back in Task Proxy's window").clicked();
        let close = crate::icons::button_tip(&mut row, "xmark", 28.0, "Close help", "Close help").clicked();
        drop(row);
        let body = Rect::from_min_max(vec2(rect.min.x + 16.0, header.max.y), vec2(rect.max.x - 16.0, rect.max.y - 16.0));
        let mut content = ui.child_ui_clipped(body, fabric_ui::Direction::Vertical);
        let app = self.app.clone();
        let mut link = None;
        self.take_link_failure();
        self.take_kept_failures();
        let note = &mut self.link_note;
        content.scroll_area(("help-window", heading), body.height(), |ui| match &help {
            Some((_, parts)) => {
                link_note_ui(ui, note, LinkFrom::Help);
                for (part, file) in parts {
                    if let Some(url) = crate::app_pages::help_ui(ui, &app, file, !part.is_empty()) {
                        link = Some(url);
                    }
                }
            }
            None => {
                ui.wrapped_label("This page has no help.");
            }
        });
        drop(content);
        if let Some(url) = link {
            self.follow_link(&url, LinkFrom::Help);
        }
        let corner = Rect::from_min_size(rect.max - vec2(HELP_CORNER, HELP_CORNER), vec2(HELP_CORNER, HELP_CORNER));
        for i in 0..3 {
            let d = 4.0 + i as f32 * 4.0;
            let (a, b, n) = (corner.max - vec2(d, 2.0), corner.max - vec2(2.0, d), vec2(0.7, 0.7));
            ui.paint_corners([a - n, a + n, b + n, b - n], theme.weak_text);
        }
        if ui.pointer().is_some_and(|p| corner.contains(p)) {
            ui.set_cursor_icon(fabric_ui::CursorIcon::ResizeNwSe);
        }
        let escape = ui.consume_plain_key(fabric_ui::Key::Escape);
        if attach || close || escape {
            self.help_detached = false;
            self.help_open = attach;
            self.save_help();
        }
    }

    /// The detached Help window dropped over the app's window, its corner at `at` from the window's: help back in the
    /// page, open where it was dropped, at its window's size.
    pub fn attach_help_at(&mut self, at: Vec2) {
        if !self.help_detached {
            return;
        }
        self.help_detached = false;
        self.help_open = true;
        self.help_drag_out = None;
        self.help_panel = Some(Rect::from_min_size(at, self.help_window_size));
        self.save_help();
    }

    /// Whether help's window, at `rect` on the desktop, was dropped on the app's window at `window`: its middle over
    /// it.
    pub fn help_dropped_on(rect: Rect, window: Rect) -> bool {
        window.contains(rect.center())
    }

    /// Where help's window, at `rect` on the desktop, goes back into the page when let go over the app's window, whose
    /// inside (what the app draws, not the system's frame round it) is at `inside` on the desktop: its place from that
    /// corner, which `attach_help_at` takes. None when it wasn't let go over it.
    pub fn help_drop_place(rect: Rect, inside: Rect) -> Option<Vec2> {
        Self::help_dropped_on(rect, inside).then(|| rect.min - inside.min)
    }

    /// The detached Help window closed by the system (its window menu, Alt+F4): help closes, kept so.
    pub fn close_help_window(&mut self) {
        if self.help_detached {
            self.help_detached = false;
            self.help_open = false;
            self.save_help();
        }
    }

    /// Whether the native page area shows, in the webview's place: a native page, or a dialog over the page.
    pub fn shows_native(&self) -> bool {
        self.native_page.is_some() || self.feedback.is_some() || self.home.settings.ask.is_some()
    }

    /// Sends the feedback typed, as the web dialog does.
    fn send_feedback(&mut self, message: String) {
        let (app, inbox, wake) = (self.app.clone(), self.feedback_inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let result = match taskproxy::commands::Args::new(serde_json::json!({ "message": message })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "send_feedback", args).await.map(|v| v.as_str().unwrap_or_default().to_string()),
                Err(err) => Err(err),
            };
            if let Ok(mut slot) = inbox.lock() {
                *slot = Some(result);
            }
            wake();
        });
    }

    /// The Feedback dialog, as the web header's: a note on where else to talk, the message, Cancel and Send Feedback.
    fn feedback_ui(&mut self, ui: &mut Ui) {
        if let Some(result) = self.feedback_inbox.lock().ok().and_then(|mut slot| slot.take()) {
            match result {
                Ok(thanks) => {
                    self.feedback = None;
                    self.alert(if thanks.is_empty() { String::from("Thank you for your feedback!") } else { thanks }, String::from("success"));
                }
                Err(err) => {
                    if let Some((_, note)) = self.feedback.as_mut() {
                        *note = Some((err, "danger"));
                    }
                }
            }
        }
        let Some((mut text, note)) = self.feedback.clone() else { return };
        let mut open = true;
        let ready = !text.trim().is_empty();
        let width = (ui.max_rect().width() * 0.8).max(320.0);
        let answer = crate::layout::DialogForm::new("Give us your Feedback!", &[crate::widgets::Action::icon("Send Feedback", "envelope", "primary").enabled(ready)])
            .width(width)
            .hint((!ready).then_some("Write a message to send it."))
            .alert(note.as_ref().map(|(text, variant)| (text.as_str(), *variant)))
            .show(ui, &mut open, |ui| {
                let link = "https://discord.com/channels/972856291909332993/1025781071608037466";
                let rich = fabric_ui::widgets::markdown(&format!("You can also come [chat with us on the Stoic Dreams discord server.]({link})"));
                if ui.rich_label(&rich).clicked_link.is_some() {
                    self.open_url(link, LinkFrom::Feedback);
                }
                ui.text_edit_multiline(&mut text, "Enter your feedback here!", 6);
            });
        if answer.cancelled {
            self.feedback = None;
            return;
        }
        if let Some((kept, kept_note)) = self.feedback.as_mut() {
            *kept = text.clone();
            if answer.alert_closed {
                *kept_note = None;
            }
        }
        if answer.pressed == Some(0) && ready {
            self.send_feedback(text);
        }
    }

    /// The page, with alerts popping up over it in its corner as they come.
    pub fn native_page_ui(&mut self, ui: &mut Ui) {
        self.close_floating_on_press(ui, None);
        self.take_link_failure();
        self.take_kept_failures();
        for (text, variant) in std::mem::take(&mut self.toasts) {
            let variant = match variant.as_str() {
                "success" => fabric_ui::Variant::Success,
                "warning" => fabric_ui::Variant::Warning,
                "danger" => fabric_ui::Variant::Error,
                _ => fabric_ui::Variant::Info,
            };
            ui.ctx().toast(fabric_ui::widgets::Toast::new(text).variant(variant));
        }
        // (The background stays while the page changes, as Web UI's body does behind its main)
        crate::look::apply(ui, &self.app);
        let page = ui.max_rect();
        ui.paint_background(page);
        // The panes, each page in its own, padded on every side as Tools' panel is, so no button or text sits on the
        // page's edge; a page shown fades out and the next fades in, as Web UI's do, so a change to a page much like the
        // last is seen (`page_panes`)
        let mut area = ui.child_ui(page, Direction::Vertical);
        // (The favorites bar's logo stands up over the page's bottom corner while the nav isn't docked open: what's at
        // the bottom of the page's scroll areas scrolls up clear of it)
        area.ctx().set_covered_below((!self.nav_open && !self.phone).then_some(page.max.y - (LOGO_SIDE + 4.0 - FAVORITES_H)));
        self.panes_ui(&mut area);
        area.ctx().set_covered_below(None);
        // (Another computer's screen with focus is sent every key)
        if !self.peer_has_keys() {
            self.area_key_actions(ui);
        }
        // What shows over the page, for the focused pane's
        let mut padded = ui.child_ui(page_inner(page), Direction::Vertical);
        self.over_page_ui(&mut padded);
        // In the page's bottom right corner, wherever the title bar is, never over the bars around it (2026-12-11, one
        // covered the Tools button) nor the page's own buttons at its top right (2026-12-21, one covered Add Trigger),
        // and above the Help button and the logo when they're in that corner
        let logo = (!self.nav_open && !self.phone && self.nav_right && !title_bar_top(&self.app)).then(|| {
            let side = vec2(LOGO_SIDE, LOGO_SIDE + 4.0 - FAVORITES_H);
            Rect::from_min_size(page.max - side, side)
        });
        let corner: Vec<Rect> = self.help_pill.into_iter().chain(logo).collect();
        // (With no room beside the drawers they wait, their time not counting, until one closes; Alerts lists them)
        // (Nor over a phone's start menu, which has no room beside it)
        if let Some(area) = toast_area(page, &self.floating, &corner).filter(|_| !(self.phone && self.start_menu)) {
            ui.show_toasts_in(area, false);
        }
        self.take_sign_in();
    }

    /// The page the shell holds (a pane's), drawn.
    pub(crate) fn screen_ui(&mut self, ui: &mut Ui) {
        // (The app's theme and accessibility settings, as the page has them)
        crate::look::apply(ui, &self.app);
        // Every page scrolls: one taller than its pane is drawn in a scroll area of the shell's, kept for each page
        // shown, unless it fills its pane and scrolls itself (Erik kept finding pages whose end couldn't be reached,
        // one at a time, 2026-12-11)
        match self.native_page {
            Some(page) if !page.scrolls_itself() => {
                let key = page_key(self.native_page, &self.page.path);
                crate::layout::whole_page_scroll_area(ui, ("page", key), |ui| self.page_ui(ui));
            }
            _ => self.page_ui(ui),
        }
    }

    /// The page shown, and what it asked of the shell.
    fn page_ui(&mut self, ui: &mut Ui) {
        if self.native_page != Some(NativePage::Files) {
            self.files.out_of_view();
        }
        match self.native_page {
            Some(NativePage::Files) => {
                self.files.ui(ui);
                // A script Files ran shows in Terminals, as the web Files opens them on it.
                if let Some(path) = self.files.started.take() {
                    self.open_screen("terminals", Some(&path), None);
                }
                // Language packs are installed from Tools' Plugins, on its Languages tab
                if std::mem::take(&mut self.files.open_languages) {
                    self.plugins_tab = 1;
                    self.set_panel(Some(Panel::Plugins));
                }
            }
            Some(NativePage::Git) => {
                self.git.ui(ui);
                // A commit's Run Before Commit script shows in Terminals, as the web Git Controller opened it
                if let Some((run, project)) = self.git.started.take() {
                    self.open_screen("terminals", Some(&run), Some(&project));
                }
                // Open in Files: Files opens the file `_explorer` names
                if std::mem::take(&mut self.git.open_files) {
                    self.go(NativePage::Files.path());
                }
                // A line of the diff clicked: its file in Files, at the line
                if let Some((path, line)) = self.git.open_line.take() {
                    self.go(NativePage::Files.path());
                    self.files.go_to_line_centered(&path, line);
                }
                // What a plugin's branch card asked for
                for (text, variant) in std::mem::take(&mut self.git.alerts) {
                    self.alert(text, variant);
                }
                if let Some(url) = self.git.navigate.take() {
                    self.go(&url);
                }
            }
            Some(NativePage::Logs) => {
                self.logs.ui(ui);
                for (text, variant) in std::mem::take(&mut self.logs.alerts) {
                    self.alert(text, variant);
                }
                self.alert_actions.append(&mut self.logs.alert_actions);
                // (Kept only while their alerts are)
                let alerts = &self.alerts;
                self.alert_actions.retain(|(text, _, _)| alerts.iter().any(|(t, _)| t == text));
                // A file an entry named, or the formats file: Files opens the file `_explorer` names
                if self.logs.open_file.take().is_some() {
                    self.go("/files");
                }
                if let Some(to) = self.logs.follow.take() {
                    self.go(&to);
                }
                if let Some(id) = self.logs.open_part.take() {
                    self.parts.show(&id);
                    self.go("/parts");
                }
            }
            Some(NativePage::Agents) => {
                self.agents.ui(ui);
                if self.agents.open_file.take().is_some() {
                    self.go("/files");
                }
            }
            Some(NativePage::Runbooks) => {
                self.runbooks.ui(ui);
                if let Some(to) = self.runbooks.follow.take() {
                    self.go(&to);
                }
            }
            Some(NativePage::Dependencies) => {
                self.dependencies.ui(ui);
                if let Some(terminal) = self.dependencies.started.take() {
                    self.open_screen("terminals", Some(&terminal), None);
                }
            }
            Some(NativePage::Triggers) => {
                self.triggers.ui(ui);
                if let Some(terminal) = self.triggers.show.take() {
                    self.open_screen("terminals", Some(&terminal), None);
                }
                if self.triggers.open_file.take().is_some() {
                    self.go("/files");
                }
            }
            Some(NativePage::Services) => {
                self.services.ui(ui);
                if let Some(terminal) = self.services.show.take() {
                    self.open_screen("terminals", Some(&terminal), None);
                }
                if self.services.open_file.take().is_some() {
                    self.go("/files");
                }
            }
            Some(NativePage::Setup) => {
                self.setup.ui(ui);
                if let Some(run) = self.setup.started.take() {
                    self.open_screen("terminals", Some(&run), None);
                }
                if self.setup.open_file.take().is_some() {
                    self.go("/files");
                }
                // (A configure step's Open Variables: where its values go)
                if std::mem::take(&mut self.setup.open_variables) {
                    self.open_screen("variables", None, None);
                }
            }
            Some(NativePage::Databases) => self.databases.ui(ui),
            Some(NativePage::Tasks) => {
                self.tasks.ui(ui);
                if let Some(url) = self.tasks.open_page.take() {
                    self.go(&url);
                }
            }
            Some(NativePage::Tests) => {
                self.tests.ui(ui);
                // A file's line (a failure's, or the first a file's coverage missed) opened in Files
                if let Some((path, line)) = self.tests.open_place.take() {
                    self.go("/files");
                    self.files.go_to_place(crate::files::Place { path, line, ch: 0, end_line: line, end_ch: 0, text: String::new() });
                }
                if let Some(terminal) = self.tests.show.take() {
                    self.open_screen("terminals", Some(&terminal), None);
                }
            }
            Some(NativePage::Vpn) => self.vpn.ui(ui),
            Some(NativePage::Servers) => {
                self.servers.ui(ui);
                if let Some(run) = self.servers.started.take() {
                    self.open_screen("terminals", Some(&run), None);
                }
            }
            Some(NativePage::Parts) => {
                self.parts.ui(ui);
                for asked in std::mem::take(&mut self.parts.asked) {
                    match asked {
                        crate::parts::Asked::Go(to) => self.go(&to),
                        crate::parts::Asked::Logs(search) => {
                            self.logs.show_search(&search);
                            self.go("/logs");
                        }
                        crate::parts::Asked::Started(terminal) => self.open_screen("terminals", Some(&terminal), None),
                    }
                }
            }
            Some(NativePage::Repos) => {
                self.repos.ui(ui);
                if std::mem::take(&mut self.repos.started) {
                    self.open_screen("terminals", None, None);
                }
                if let Some((name, path, page)) = self.repos.open.take() {
                    self.open_in_project(&name, &path, &page);
                }
                // (A search result in another project: that project opened first, then the result shown in its Files)
                if let Some((name, path, go)) = self.repos.open_found.take() {
                    let open = shell_view::open_project(&self.app).is_some_and(|p| p.path.replace('\\', "/") == path.replace('\\', "/"));
                    if open {
                        self.go_to_found(go);
                    } else {
                        self.after_open_found = Some(go);
                        self.open_in_project(&name, &path, "/files");
                    }
                }
            }
            Some(NativePage::Favorites) => {
                let page = self.page_values();
                let path = self.page.path.clone();
                self.favorites.panel_ui(ui, &path, &page);
                // (Back to the page it was opened over)
                if ui.button("Close").clicked() {
                    self.go(&path);
                }
            }
            Some(NativePage::Home) => {
                self.home.ui(ui);
                if let Some(path) = self.home.follow.take() {
                    self.go(&path);
                }
                if let Some(tool) = self.home.open_tool.take() {
                    self.open_screen(tool, None, None);
                }
                if let Some(run) = self.home.ai.started.take() {
                    self.open_screen("terminals", Some(&run), None);
                }
                if let Some(run) = self.home.local_models.started.take() {
                    self.open_screen("terminals", Some(&run), None);
                }
            }
            Some(NativePage::Peer) => {
                self.peer_screen.ui(ui);
                // Closed, back to Settings
                if self.peer_screen.desktop_id.is_empty() {
                    self.go("/");
                }
            }
            Some(NativePage::Nav) => self.nav_manager.ui(ui),
            Some(NativePage::Plugin) => {
                if let Some(plugin) = self.plugin_nav.take_synced() {
                    self.plugin_page.synced(&plugin);
                }
                let asks = self.plugin_page.ui(ui, &mut self.plugins);
                for (text, variant) in asks.alerts {
                    self.alert(text, variant);
                }
                if let Some(id) = asks.open_settings {
                    self.open_screen("plugins", Some(&id), None);
                }
                if let Some(url) = asks.navigate {
                    self.go(&url);
                }
            }
            Some(NativePage::NotFound) => {
                ui.add_space(16.0);
                ui.heading("Page Not Found");
                ui.wrapped_label(&format!("Task Proxy has no page at {}.", self.page.path));
                if crate::widgets::link(ui, "Go to the home page").clicked() {
                    self.go("/");
                }
            }
            Some(NativePage::Doc) => {
                let route = self.doc.clone();
                if self.link_note.as_ref().is_some_and(|(from, _)| *from == LinkFrom::Doc) && self.link_note_doc != route {
                    self.link_note = None;
                }
                // (Scrolled in the shell's page scroll area)
                ui.add_space(8.0);
                link_note_ui(ui, &mut self.link_note, LinkFrom::Doc);
                if let Some(url) = crate::app_pages::doc_ui(ui, &self.app, &route) {
                    self.follow_link(&url, LinkFrom::Doc);
                }
            }
            Some(NativePage::Page) => {
                self.pages.ui(ui);
                if let Some((run, project)) = self.pages.started.take() {
                    self.open_screen("terminals", Some(&run), Some(&project));
                }
                if let Some(run) = self.pages.started_remote.take() {
                    self.follow_remote(&run);
                }
                if let Some(path) = self.pages.follow.take() {
                    self.go(&path);
                }
                if let Some(action) = self.pages.page_action.take() {
                    self.page_action(action);
                }
            }
            None => {}
        }
    }

    /// What shows over the page: page management's questions, Search, the AI Guide, Help, Feedback and updates.
    fn over_page_ui(&mut self, ui: &mut Ui) {
        crate::look::apply(ui, &self.app);
        self.take_link_failure();
        self.take_kept_failures();
        self.page_manage_ui(ui);
        self.search_ui(ui);
        self.help_ui(ui);
        self.feedback_ui(ui);
        if let Some(url) = self.home.settings.update_dialog_ui(ui) {
            self.open_url(&url, LinkFrom::Elsewhere);
        }
    }

    /// The header's Search over the page (Files' Search Every File opening it too), and the place a result opens.
    fn search_ui(&mut self, ui: &mut Ui) {
        if let Some(text) = self.files.open_search.take() {
            self.search.toggle(Some(text), &["files"]);
        }
        if shell_view::open_project(&self.app).is_none() {
            self.search.open = false;
            return;
        }
        let here = crate::search::Here {
            page: (self.native_page == Some(NativePage::Page)).then(|| self.pages.loaded_id()).flatten(),
            file: (self.native_page == Some(NativePage::Files)).then(|| self.files.shown_file()).flatten(),
        };
        let page = ui.max_rect();
        let area = match (self.window_size, ui.ctx().host_window_rect()) {
            (_, Some(window)) => window,
            (Some(size), None) => Rect::from_min_size(vec2(0.0, 0.0), size),
            (None, None) => page,
        };
        let go = self.search.ui(ui, area, &here);
        // Search Across Projects: Git Across Repos' Search & Replace tab, with the text and how it searched files
        if let Some((text, choices)) = self.search.across.take() {
            self.repos.show_search(&text, &choices);
            self.search.open = false;
            self.go("/repos");
        }
        // Escape, with Search closed, takes away what a result marked in the screen shown (an editor's own Escape
        // takes its marks first)
        if go.is_none() && !self.search.open && self.has_found() && ui.consume_plain_key(fabric_ui::Key::Escape) {
            self.clear_found();
        }
        let Some(go) = go else { return };
        self.go_to_found(go);
    }

    /// Shows a search result where it was found, marked.
    fn go_to_found(&mut self, go: crate::search::Go) {
        // (One result's marks at a time)
        self.clear_found();
        match go {
            crate::search::Go::Page { id, segment, found } => {
                // (In the tab showing it, once gone to)
                self.go(&format!("/{id}"));
                self.pages.show_found(&id, segment, found);
            }
            crate::search::Go::File { path, line, ch, end_ch, found } => {
                self.go("/files");
                self.files.go_to_found(crate::files::Place { text: String::new(), path, line, ch, end_line: line, end_ch }, found);
            }
            crate::search::Go::Change { path, line, found } => {
                self.go("/git-controller");
                self.git.select(&path);
                self.git.show_found(&path, line, found);
            }
        }
    }

    /// The AI Guide in Tools, given where you are: the screen's route, title, help and guided actions; and what it
    /// asks: a guided action run, a link followed, or Settings' AI tab.
    fn ai_guide_ui(&mut self, ui: &mut Ui) {
        let route = match self.native_page {
            Some(NativePage::Page | NativePage::Plugin | NativePage::Doc | NativePage::Peer | NativePage::NotFound) | None => self.page.path.clone(),
            Some(page) => page.path().to_string(),
        };
        let title = match self.native_page {
            Some(NativePage::Page) => self.pages.title().map(|(t, _)| t).unwrap_or_default(),
            Some(NativePage::Plugin) => self.plugin_page.title().0,
            Some(NativePage::Doc) => crate::app_pages::doc_title(&self.doc).map(|(t, _)| t).unwrap_or_default(),
            Some(NativePage::Home) => String::from("Settings"),
            Some(page) => page.title().to_string(),
            None => self.page.title.clone(),
        };
        let help = self.help_of().map(|(_, parts)| parts.into_iter().map(|(_, path)| path).collect()).unwrap_or_default();
        let here = crate::ai_guide::Here { route, title, help, actions: self.guide_actions() };
        // (The Guide is the AI tab's first tab, beside the chats)
        let mut asked = None;
        let guide = &mut self.ai_guide;
        self.ai_chats.ui(ui, |ui| asked = guide.tool_ui(ui, &here));
        match asked {
            Some(crate::ai_guide::Asked::Run(id)) => self.guide_run(&id),
            Some(crate::ai_guide::Asked::Go(link)) => self.follow_link(&link, LinkFrom::Elsewhere),
            Some(crate::ai_guide::Asked::Settings) => {
                self.home.show_tab("AI");
                self.go("/");
            }
            None => {}
        }
    }

    /// The guided actions of the screen shown, for the AI Guide (none on a screen that has none).
    pub fn guide_actions(&self) -> Vec<crate::ai_guide::GuideAction> {
        match self.native_page {
            Some(NativePage::Setup) => self.setup.guide_actions(),
            Some(NativePage::Services) => self.services.guide_actions(),
            Some(NativePage::Parts) => self.parts.guide_actions(),
            Some(NativePage::Triggers) => self.triggers.guide_actions(),
            Some(NativePage::Runbooks) => self.runbooks.guide_actions(),
            Some(NativePage::Agents) => self.agents.guide_actions(),
            Some(NativePage::Logs) => self.logs.guide_actions(),
            _ => Vec::new(),
        }
    }

    /// Runs the screen's guided action `id`.
    pub fn guide_run(&mut self, id: &str) {
        match self.native_page {
            Some(NativePage::Setup) => self.setup.guide_run(id),
            Some(NativePage::Services) => self.services.guide_run(id),
            Some(NativePage::Parts) => self.parts.guide_run(id),
            Some(NativePage::Triggers) => self.triggers.guide_run(id),
            Some(NativePage::Runbooks) => self.runbooks.guide_run(id),
            Some(NativePage::Agents) => self.agents.guide_run(id),
            Some(NativePage::Logs) => self.logs.guide_run(id),
            _ => {}
        }
    }

    /// Whether a screen marks what a search result found.
    fn has_found(&mut self) -> bool {
        self.pages.found.is_some() || self.other_pages().any(|p| p.found.is_some()) || self.files.has_found() || self.git.found.is_some()
    }

    /// Takes away what search results marked, in every screen.
    fn clear_found(&mut self) {
        self.pages.found = None;
        for pages in self.other_pages() {
            pages.found = None;
        }
        self.files.clear_found();
        self.git.found = None;
    }

    /// What the page bar's Page menu chose, for the page shown.
    fn page_action(&mut self, action: crate::pages::PageAction) {
        use crate::page_manage::Target;
        use crate::pages::PageAction;
        let url = self.page.path.split('?').next().unwrap_or_default().to_string();
        match action {
            PageAction::New => self.page_manage.ask_new(Some(&url), None),
            PageAction::Rename => self.page_manage.ask_rename(Target::Page(url)),
            PageAction::Delete => self.page_manage.ask_delete(&url),
            PageAction::ManageNavigation => self.go(NativePage::Nav.path()),
        }
    }

    /// Page management's questions, over whatever page shows, and what it did: a page made is gone to, a page renamed
    /// takes its title, and a page deleted while shown is left for home.
    fn page_manage_ui(&mut self, ui: &mut Ui) {
        self.page_manage.ui(ui);
        for (text, variant) in std::mem::take(&mut self.page_manage.notes) {
            self.alert(text, variant.to_string());
        }
        if let Some((id, title, text)) = self.page_manage.renamed.take() {
            self.pages.renamed(&id, &title, &text);
            for pages in self.other_pages() {
                pages.renamed(&id, &title, &text);
            }
        }
        if let Some(url) = self.page_manage.deleted.take() {
            let id = url.trim_start_matches('/').to_string();
            self.pages.discard(&id);
            for pages in self.other_pages() {
                pages.discard(&id);
            }
            if self.native_page == Some(NativePage::Page) && self.page.path.split('?').next() == Some(url.as_str()) {
                self.go("/");
            }
            // (Its tabs in other panes close)
            if self.panes.tree.find(&url).is_some() {
                self.forget_route(&url);
            }
        }
        if let Some(url) = self.page_manage.follow.take() {
            self.pages.start_writing = Some(url.trim_start_matches('/').to_string());
            self.go(&url);
        }
    }

    /// Opens a website (a link in one of the app's pages) in the browser.
    /// Follows a link clicked in one of the app's pages or its help: an app route here, anything else in the browser.
    fn follow_link(&mut self, url: &str, from: LinkFrom) {
        if url.starts_with('/') {
            self.go(url);
        } else {
            self.open_url(url, from);
        }
    }

    /// Opens a website in the browser; if it can't be, why is said where the link was (`take_link_failure`), as Pages
    /// does (2026-12-09: the failure was dropped, and a link clicked did nothing without a word).
    fn open_url(&self, url: &str, from: LinkFrom) {
        if !(url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:")) {
            return;
        }
        let (app, url, inbox, wake) = (self.app.clone(), url.to_string(), self.link_inbox.clone(), self.wake.clone());
        let doc = if from == LinkFrom::Doc { self.doc.clone() } else { String::new() };
        taskproxy::app::spawn(async move {
            let opened = match taskproxy::commands::Args::new(serde_json::json!({ "url": url })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "open_url", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let Err(err) = opened {
                if let Ok(mut slot) = inbox.lock() {
                    *slot = Some((from, err, doc));
                }
                wake();
            }
        });
    }

    /// An alert's Sign In, clicked in what was just drawn: Claude Code's sign-in runs in Terminals, which shows it
    /// once it starts.
    fn take_sign_in(&mut self) {
        if let Some(started) = self.sign_in_inbox.lock().ok().and_then(|mut slot| slot.take()) {
            match started {
                Ok(terminal) => {
                    self.claude_login.signing_in();
                    self.open_screen("terminals", Some(&terminal), None);
                }
                Err(err) => self.alert(err, String::from("danger")),
            }
        }
        if !crate::widgets::take_sign_in() {
            return;
        }
        let (app, inbox, wake) = (self.app.clone(), self.sign_in_inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let (name, command) = crate::ai_presets::claude_sign_in();
            let args = serde_json::json!({ "terminalId": name, "scriptContent": command, "args": [], "inSeparateWindow": false, "queue": false, "isPageScript": false });
            let started = match taskproxy::commands::Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "run_script", args).await.map(|_| name.to_string()),
                Err(err) => Err(err),
            };
            if let Ok(mut slot) = inbox.lock() {
                *slot = Some(started);
            }
            wake();
        });
    }

    /// Takes in a link's failure to open: said in the Feedback dialog's alert, or kept to show in Help or the doc
    /// page it was followed from; where there's no place by the link (an update's notes, the AI Guide), in the alerts.
    fn take_link_failure(&mut self) {
        let Some((from, err, doc)) = self.link_inbox.lock().ok().and_then(|mut slot| slot.take()) else { return };
        match from {
            LinkFrom::Feedback if self.feedback.is_some() => {
                if let Some((_, note)) = self.feedback.as_mut() {
                    *note = Some((err, "danger"));
                }
            }
            LinkFrom::Help | LinkFrom::Doc => {
                self.link_note = Some((from, err));
                self.link_note_doc = doc;
            }
            LinkFrom::Feedback | LinkFrom::Elsewhere => self.alert(err, String::from("danger")),
        }
    }

    /// Another project opened: the alerts made in the one before are kept for it, and this one's shown (2026-12-20: a
    /// file's deleted alert stayed for the next project).
    fn alerts_follow_project(&mut self) {
        let open = taskproxy::shell_view::open_project(&self.app).map(|p| p.id).unwrap_or_default();
        if open == self.alerts_for {
            return;
        }
        let left = (std::mem::take(&mut self.alerts), std::mem::take(&mut self.alert_actions));
        let before = std::mem::replace(&mut self.alerts_for, open.clone());
        if !left.0.is_empty() {
            self.other_alerts.insert(before, left);
        }
        (self.alerts, self.alert_actions) = self.other_alerts.remove(&open).unwrap_or_default();
    }

    /// An alert the page made, newest first, at most a hundred kept.
    pub fn alert(&mut self, text: String, variant: String) {
        if text.is_empty() {
            return;
        }
        self.toasts.push((text.clone(), variant.clone()));
        self.alerts.insert(0, (text, variant));
        self.alerts.truncate(MOST_ALERTS);
    }

    /// The Alerts tool, as the web one is: Clear All above the page's alerts, newest first, each closed on its own.
    fn alerts_ui(&mut self, ui: &mut Ui) {
        // The header: Clear All at the right
        let any = !self.alerts.is_empty() || !self.notifications.shown.is_empty();
        let pressed = crate::layout::screen_header(ui, "Alerts", None, &[crate::widgets::Action::icon("Clear All", "xmark", "").enabled(any)]);
        ui.tooltip(&pressed[0], "Close every alert");
        if pressed[0].clicked() && any {
            self.alerts.clear();
            self.notifications.clear();
        }
        if !any {
            crate::layout::empty_state(ui, "No alerts", "What Task Proxy's screens and your plugins say shows here, newest first, until you close it.", None);
            return;
        }
        let mut closed = None;
        let mut read = None;
        let mut follow = None;
        ui.scroll_area("alerts", f32::INFINITY, |ui| {
            // Plugins' notifications: the title and text linking to the plugin's pages they name
            for (key, n) in &self.notifications.shown {
                ui.push_id(("notification", key.as_str()), |ui| {
                    let bg = crate::widgets::color(ui, n.theme).unwrap_or(ui.theme().accent).alpha(0.12);
                    ui.frame(bg, 8.0, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (part, link) in crate::notifications::linked(&n.title, &n.links) {
                                match link {
                                    Some((_, page, params)) if crate::widgets::link(ui, part).clicked() => {
                                        follow = Some(crate::plugin_page::page_url(&n.plugin, page, params));
                                    }
                                    Some(_) => {}
                                    None => {
                                        crate::widgets::term(ui, part, "");
                                    }
                                }
                            }
                            if crate::icons::button(ui, "xmark", 22.0, "Close").clicked() {
                                read = Some(key.clone());
                            }
                        });
                        ui.small(&n.meta);
                        if !n.text.is_empty() {
                            ui.horizontal_wrapped(|ui| {
                                for (part, link) in crate::notifications::linked(&n.text, &n.links) {
                                    match link {
                                        Some((_, page, params)) if crate::widgets::link(ui, part).clicked() => {
                                            follow = Some(crate::plugin_page::page_url(&n.plugin, page, params));
                                        }
                                        Some(_) => {}
                                        None => {
                                            ui.label(part);
                                        }
                                    }
                                }
                            });
                        }
                    });
                });
            }
            for (at, (text, variant)) in self.alerts.iter().enumerate() {
                if ui.push_id(at, |ui| crate::widgets::alert(ui, text, variant, true)) {
                    closed = Some(at);
                }
                for (k, (_, label, route)) in self.alert_actions.iter().enumerate().filter(|(_, (t, _, _))| t == text) {
                    if ui.push_id(("alert-action", at, k), |ui| crate::widgets::button(ui, label, "primary")).clicked() {
                        follow = Some(route.clone());
                    }
                }
            }
        });
        if let Some(at) = closed {
            self.alerts.remove(at);
        }
        if let Some(key) = read {
            self.notifications.close(&key);
        }
        if let Some(url) = follow {
            // (A floating drawer moves out of the page's way; a docked one stays as it is, 2026-12-08)
            if !self.tools_docked {
                self.set_panel(None);
            }
            self.go(&url);
        }
    }

    /// How many scripts are running, for the Tools icon's count and the Terminals tab's.
    pub fn running(&self) -> usize {
        self.terminals.runs.iter().filter(|run| run.running).count()
    }

    /// The Tools drawer, as the web one is: "Tools" and a tab of icons for each tool (with its count), the tool
    /// shown, and the drawer's own controls at the bottom.
    /// Reads the drawers' sides and the Tools width once the app's data has them, as the web app restores its drawers.
    pub fn restore_drawers(&mut self) {
        if self.drawers_restored {
            return;
        }
        let (nav, tools) = (shell_view::app_value(&self.app, "app-drawer-nav"), shell_view::app_value(&self.app, "app-drawer-shared"));
        if !shell_view::app_data_loaded(&self.app) {
            return;
        }
        self.drawers_restored = true;
        self.nav_right = nav["slot"] == "right";
        self.tools_left = tools["slot"] == "left";
        // (Saved state names `docked` while docked; none saved keeps the drawers' own)
        if nav.as_object().is_some_and(|n| !n.is_empty()) {
            self.nav_docked = is_docked(&nav);
        }
        // (The nav panel only shows docked: undocked, it's the favorites bar's start menu)
        if !self.nav_docked {
            self.nav_open = false;
        }
        if tools.as_object().is_some_and(|t| !t.is_empty()) {
            self.tools_docked = is_docked(&tools);
            self.tools_dock_on_open = !self.tools_docked && tools["dock-on-open"] == "true";
        }
        if let Some(w) = tools["width"].as_str().and_then(drawer_width) {
            self.tools_w = w;
        }
        // A docked drawer is always shown: it opens docked, on its first tool, as the web app started with it
        // (On a phone it would cover the page)
        if self.tools_docked && self.panel.is_none() && !self.phone {
            self.panel = Some(self.kept_tool().unwrap_or(Panel::Terminals));
        }
        // (The window places the drawers as they are now)
        if let Some(window) = &self.window {
            window.send(crate::ui::UiMessage::Redraw);
        }
    }

    /// Keeps a drawer's state with the app, as the web app's `watchDrawerState` does, for both apps.
    fn save_drawer(&self, key: &str, slot: &str, width: Option<f32>) {
        let docked = if key == "app-drawer-nav" { self.nav_docked } else { self.tools_docked };
        let mut state = shell_view::app_value(&self.app, key);
        if !state.is_object() {
            state = serde_json::json!({});
        }
        state["slot"] = serde_json::json!(slot);
        // (As Web UI keeps it: `docked` while docked, and nothing while not; `dock-on-open` while closed from docked)
        let dock_on_open = key != "app-drawer-nav" && self.tools_dock_on_open;
        if let Some(state) = state.as_object_mut() {
            if docked {
                state.insert(String::from("docked"), serde_json::json!("true"));
            } else {
                state.remove("docked");
            }
            if dock_on_open {
                state.insert(String::from("dock-on-open"), serde_json::json!("true"));
            } else {
                state.remove("dock-on-open");
            }
        }
        if let Some(w) = width {
            state["width"] = serde_json::json!(format!("{}px", w.round()));
        }
        let args = serde_json::json!({ "patch": { "set": { key: state } }, "screen": "native-shell" });
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = taskproxy::commands::Args::new(args) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
            }
        });
    }

    pub fn panel_ui(&mut self, outer: &mut Ui) {
        // (The app's theme and accessibility settings, as the page has them)
        crate::look::apply(outer, &self.app);
        // (Before a terminal's program is sent them)
        self.area_key_actions(outer);
        // Floating in an area of its own, it slides in from its edge as it opens
        let shown = self.drawer_shown(outer, 1);
        let out = if self.tools_left { -outer.max_rect().width() } else { outer.max_rect().width() };
        outer.transformed(Motion::slide(vec2(out, 0.0)), shown, |outer| self.panel_body(outer));
    }

    fn panel_body(&mut self, outer: &mut Ui) {
        self.close_floating_on_press(outer, Some("tools"));
        let full = outer.max_rect();
        let bg = outer.theme().panel_bg;
        outer.paint_rect(full, bg, 0.0);
        // Its inner edge sizes it, dragged (kept with the app once let go)
        if !self.phone {
            self.tools_edge_ui(outer, full, bg);
        }
        let controls_h = if self.phone { 0.0 } else { 36.0 };
        // (Web UI's padding on both sides, inside the drag bar on its side)
        let (pad_l, pad_r) = if self.phone { (PAGE_PAD_PHONE.0, PAGE_PAD_PHONE.0) } else if self.tools_left { (12.0, 6.0 + 12.0) } else { (6.0 + 12.0, 12.0) };
        let body = Rect::from_min_max(full.min + vec2(pad_l, 6.0), vec2(full.max.x - pad_r, full.max.y - controls_h));
        let mut inner = outer.child_ui_clipped(body, Direction::Vertical);
        let ui = &mut inner;
        ui.horizontal_wrapped(|ui| {
            if !self.phone {
                ui.heading("Tools");
            }
            for (id, label, icon, panel) in TOOLS {
                let shown = panel.is_some() && *panel == self.panel;
                let count = match *id {
                    "terminals" => self.running(),
                    "alerts" => self.alerts.len() + self.notifications.shown.len(),
                    _ => 0,
                };
                let spec = if count > 0 { format!("{icon}|count:{count}") } else { icon.to_string() };
                // (Shown as icons, each a square; with names, wider, as Web UI's tab buttons are)
                let rect = ui.allocate(vec2(if self.tools_icons { 36.0 } else { 44.0 }, 34.0));
                let rid = ui.next_id();
                let r = ui.interact(rect, rid, Sense::CLICK);
                let theme = ui.theme().clone();
                // As the web Tools' tabs (`theme="secondary"`): the secondary colour, the one shown in the active one
                let secondary = crate::widgets::color(ui, "secondary").unwrap_or(theme.tab.idle.bg);
                let bg = if shown { crate::widgets::active(ui).0 } else if r.hovered { secondary.lerp(fabric_ui::Color::WHITE, 0.12) } else { secondary };
                ui.paint_rect(rect, bg, theme.radius * 2.0);
                let side = 22.0;
                let icon_rect = Rect::from_min_size(rect.center() - vec2(side, side) * 0.5, vec2(side, side));
                crate::icons::paint(ui, &spec, icon_rect, crate::widgets::text_on(bg));
                ui.access(&r, Role::ToggleButton, label).selected = Some(shown);
                ui.tooltip(&r, label);
                if r.clicked() && panel.is_some() && !shown {
                    self.open_screen(id, None, None);
                }
            }
            // Web UI's tabs' toggle at the row's end: their names, or just their icons
            let (spec, label) = if self.tools_icons { ("expand", "Show tab names") } else { ("compress", "Show tabs as icons") };
            // (A phone's has no row of controls: its Close is here)
            let ends = if self.phone { 34.0 + 30.0 + ui.theme().item_spacing.x } else { 34.0 };
            ui.add_space((ui.available_width() - ends).max(0.0));
            let r = crate::icons::button(ui, spec, 30.0, label);
            ui.access(&r, Role::ToggleButton, label).selected = Some(self.tools_icons);
            if r.clicked() {
                self.tools_icons = !self.tools_icons;
            }
            if self.phone && crate::icons::button(ui, "xmark", 30.0, "Close Tools").clicked() {
                self.set_panel(None);
            }
        });
        ui.add_space(6.0);
        match self.panel {
            Some(Panel::Terminals) => self.terminals_ui(ui),
            Some(Panel::Processes) => self.processes.ui(ui),
            Some(Panel::Variables) => {
                // A native page's variables are its own; the webview's page reports its own
                let native = self.native_page == Some(NativePage::Page);
                if native {
                    self.variables.page = self.pages.variables();
                }
                self.variables.ui(ui);
                for (key, value) in std::mem::take(&mut self.variables.page_sets) {
                    if native {
                        self.pages.set_value(&key, &value);
                    }
                }
            }
            Some(Panel::Alerts) => self.alerts_ui(ui),
            Some(Panel::AiGuide) => self.ai_guide_ui(ui),
            Some(Panel::Settings) => {
                self.home.settings_tool_ui(ui);
                if let Some(path) = self.home.follow.take() {
                    self.go(&path);
                }
                if let Some(tool) = self.home.open_tool.take() {
                    self.open_screen(tool, None, None);
                }
            }
            Some(Panel::Theme) => {
                // Get More Themes: theme packages are installed from Tools' Plugins, on its Themes tab
                // (Scrolled: a short window, or a category with many themes, left its last ones and Adjust Colors out
                // of reach below it, 2026-12-22)
                if ui.scroll_area("theme", f32::INFINITY, |ui| crate::look::theme_ui(ui, &self.app, &mut self.theme_category, &mut self.theme_kept)) {
                    self.plugins_tab = 2;
                    self.keep_project_value(PLUGINS_TAB_KEY, serde_json::json!("themes"));
                    self.set_panel(Some(Panel::Plugins));
                }
            }
            Some(Panel::Accessibility) => ui.scroll_area("accessibility", f32::INFINITY, |ui| crate::look::accessibility_ui(ui, &self.app)),
            Some(Panel::Account) => {
                self.account.ui(ui);
                if let Some(desktop_id) = self.account.remote.open_screen.take() {
                    self.go(&crate::peer_screen::PeerScreen::path(&desktop_id));
                }
            }
            Some(Panel::Plugins) => {
                // Plugins, Languages and Themes
                // (The tab last shown in this project, kept with it)
                let project = shell_view::project_variables(&self.app).map(|(id, _)| id).unwrap_or_default();
                if project != self.plugins_tab_for {
                    self.plugins_tab_for = project;
                    if let Some((_, v)) = shell_view::project_value(&self.app, PLUGINS_TAB_KEY) {
                        self.plugins_tab = match v.as_str() {
                            Some("languages") => 1,
                            Some("themes") => 2,
                            _ => 0,
                        };
                    }
                }
                // (Web UI's tabs, with their icons and the names/icons toggle the Tools row has)
                if crate::widgets::web_tabs(ui, &mut self.plugins_tab, &[("Plugins", "cloud_puzzle-piece"), ("Languages", "code"), ("Themes", "palette")], &mut self.tools_icons, "secondary") {
                    let name = ["plugins", "languages", "themes"].get(self.plugins_tab).copied().unwrap_or("plugins");
                    self.keep_project_value(PLUGINS_TAB_KEY, serde_json::json!(name));
                }
                if self.plugins_tab == 2 {
                    ui.scroll_area("themes", f32::INFINITY, |ui| self.themes.ui(ui));
                } else if self.plugins_tab == 1 {
                    ui.scroll_area("languages", f32::INFINITY, |ui| self.languages.ui(ui));
                    if let Some(run) = self.languages.started.take() {
                        self.open_screen("terminals", Some(&run), None);
                    }
                } else {
                    ui.scroll_area("plugins", f32::INFINITY, |ui| self.plugins.ui(ui));
                }
            }
            None => {}
        }
        drop(inner);
        self.take_sign_in();
        if self.phone {
            return;
        }
        let controls = Rect::from_min_max(vec2(full.min.x, full.max.y - controls_h), full.max);
        let mut row = outer.child_ui(controls, Direction::Horizontal { wrap: false });
        let to = if self.tools_left { ("Set Tools to right", "drawer|rotate:-90") } else { ("Set Tools to left", "drawer|rotate:90") };
        row.add_space((controls.width() - 3.0 * 30.0 - 16.0).max(0.0) / 2.0);
        // Web UI's dock toggle: docked, it hides the drawer (floating, closed); floating, it docks it beside the page
        // As Web UI's drawer footer: move it to the other side, dock or hide it, then close it
        if crate::icons::button(&mut row, to.1, 30.0, to.0).clicked() {
            self.tools_left = !self.tools_left;
            self.save_drawer("app-drawer-shared", if self.tools_left { "left" } else { "right" }, Some(self.tools_w));
        }
        let (dock_icon, dock_label) = dock_toggle(self.tools_docked, !self.tools_left, "Tools");
        if crate::icons::button(&mut row, dock_icon, 30.0, &dock_label).clicked() {
            self.tools_docked = !self.tools_docked;
            if !self.tools_docked {
                self.set_panel(None);
            }
            self.save_drawer("app-drawer-shared", if self.tools_left { "left" } else { "right" }, Some(self.tools_w));
        }
        if crate::icons::button(&mut row, "xmark", 30.0, "Close Tools").clicked() {
            self.set_panel(None);
        }
    }

    /// The Tools drawer's inner edge (the drawer drawn at `full`, on `bg`), which sizes it.
    fn tools_edge_ui(&mut self, outer: &mut Ui, full: Rect, bg: Color) {
        // (Web UI's handle: 6px on the inner edge. Its line always shows, so it reads as something to drag)
        let edge_x = if self.tools_left { full.max.x - 6.0 } else { full.min.x };
        let edge = Rect::from_min_size(vec2(edge_x, full.min.y), vec2(6.0, full.height()));
        let id = outer.make_id("tools-edge");
        let drag = outer.interact(edge, id, Sense::DRAG);
        // (The whole bar in a colour of its own, the theme's primary softened into the drawer's background, so it
        // stands apart from what can't be dragged; full while hovered or held)
        let primary = crate::widgets::color(outer, "primary").unwrap_or(outer.theme().accent);
        let held = drag.hovered || drag.is_pointer_down;
        let bar = if held { primary } else { bg.lerp(primary, 0.55) };
        outer.paint_rect(edge, bar, 0.0);
        if held {
            outer.set_cursor_icon(fabric_ui::CursorIcon::ResizeHorizontal);
        }
        // The width is where the pointer is from the drawer's outer edge, which stays put as it's sized, never the
        // pointer's movement: the drawer's own area moves with its inner edge (GTK's), so movement in it isn't the
        // pointer's, and a width past what the window has room for is drawn narrower than it's kept
        let reach = outer.pointer().map(|p| if self.tools_left { p.x - full.min.x } else { full.max.x - p.x });
        if drag.pressed {
            self.tools_grab = reach.map(|reach| reach - full.width());
        }
        if let (Some(reach), Some(grab), false) = (reach, self.tools_grab, drag.pressed)
            && (drag.is_pointer_down || drag.drag_released)
        {
            self.tools_w = (reach - grab).clamp(TOOLS_MIN_W, TOOLS_MAX_W);
        }
        if !drag.is_pointer_down {
            self.tools_grab = None;
        }
        if drag.drag_released {
            self.save_drawer("app-drawer-shared", if self.tools_left { "left" } else { "right" }, Some(self.tools_w));
        }
        outer.access(&drag, Role::Splitter, "Resize Tools");
    }

    /// Opens the native screen the page asked for by its Tools id: Terminals on the terminal `id` of `project`
    /// when one is named, as a script just started.
    pub fn open_screen(&mut self, screen: &str, id: Option<&str>, project: Option<&str>) {
        match tool_id(screen) {
            "terminals" => {
                self.set_panel(Some(Panel::Terminals));
                self.terminals.show(id, project);
            }
            "processes" => self.set_panel(Some(Panel::Processes)),
            "theme" => self.set_panel(Some(Panel::Theme)),
            "alerts" => self.set_panel(Some(Panel::Alerts)),
            "accessibility" => self.set_panel(Some(Panel::Accessibility)),
            "account" => self.set_panel(Some(Panel::Account)),
            "ai-guide" => self.set_panel(Some(Panel::AiGuide)),
            "settings" => self.set_panel(Some(Panel::Settings)),
            "plugins" => {
                self.plugins_tab = 0;
                // A plugin named: its settings shown
                if let Some(id) = id {
                    self.plugins.chosen_installed = Some(id.to_string());
                }
                self.set_panel(Some(Panel::Plugins));
            }
            "languages" => {
                self.plugins_tab = 1;
                self.set_panel(Some(Panel::Plugins));
            }
            "themes" => {
                self.plugins_tab = 2;
                self.set_panel(Some(Panel::Plugins));
            }
            "variables" => {
                self.set_panel(Some(Panel::Variables));
            }
            "files" => self.go(NativePage::Files.path()),
            "git" => self.go(NativePage::Git.path()),
            "nav" => self.go(NativePage::Nav.path()),
            page if page.starts_with("page:") => self.go(&format!("/{}", &page[5..])),
            page if page.starts_with("plugin:") => self.go(&page[7..]),
            _ => {}
        }
    }

    /// The Terminals panel.
    pub fn terminals_ui(&mut self, ui: &mut Ui) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|time| time.as_millis() as u64)
            .unwrap_or_default();
        self.terminals.text_pages = self.plugin_nav.text_pages.clone();
        self.terminals.ui(ui, now);
        // A plugin's page chosen for the selected text
        if let Some(url) = self.terminals.open_page.take() {
            self.go(&url);
        }
    }

    /// The header, as the web one is: the menu button when the nav is closed, the page's title and subtitle on the
    /// title colour, and on the right the Updates, Save, Feedback and Tools icons (Tools counting what's running and
    /// the alerts).
    /// Shows, keeps current, or removes the tray icon as `app-tray` says, its menu the open project's favorites; and
    /// runs the favorites its menu asked for, as the bar does.
    fn sync_tray(&mut self) {
        let Some(window) = self.window.clone() else { return };
        let runs = self.tray_runs.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
        for id in runs {
            self.favorites.run(&id);
        }
        let on = crate::tray::supported() && taskproxy::shell_view::app_value(&self.app, crate::tray::KEY) == serde_json::Value::Bool(true);
        let favorites: Vec<(String, String)> = self
            .favorites
            .shown()
            .iter()
            .filter_map(|f| Some((f["id"].as_str()?.to_string(), f["name"].as_str().unwrap_or("Favorite").to_string())))
            .collect();
        match (&mut self.tray, on) {
            (Some(tray), true) => tray.set_favorites(&favorites),
            (Some(_), false) => {
                self.tray = None;
                crate::tray::set_problem(None);
            }
            (None, true) if crate::tray::problem().is_none() => {
                let (runs, wake) = (self.tray_runs.clone(), self.wake.clone());
                let on_action: crate::tray::OnAction = std::sync::Arc::new(move |action| match action {
                    crate::tray::TrayAction::Show => window.send(crate::ui::UiMessage::Show),
                    crate::tray::TrayAction::Quit => window.send(crate::ui::UiMessage::CloseRequested),
                    crate::tray::TrayAction::Run(id) => {
                        if let Ok(mut runs) = runs.lock() {
                            runs.push(id);
                        }
                        wake();
                    }
                });
                // (Shown from a thread of its own; why it couldn't goes to `tray::problem`, then the window wakes)
                self.tray = Some(crate::tray::Tray::start(&favorites, on_action, self.wake.clone()));
            }
            // (Turned off after it couldn't start: it may be tried again)
            (None, false) => crate::tray::set_problem(None),
            _ => {}
        }
    }

    /// What the window's bar does every frame, wherever it's drawn: the screens that watch on their own, their
    /// alerts, and the clock (the header's, until the header went into the footer, 2026-12-10).
    fn bar_watch(&mut self) {
        self.watch_drawers();
        self.sync_tray();
        // A project opened is checked for what it needs, and what's missing said (not on another's screen)
        if !crate::remote_screens::is_remote() {
            self.services.watch();
            self.triggers.watch();
            // (A run a trigger started on its own is what Terminals shows, as any script's that starts is)
            if let Some((terminal, project)) = self.triggers.started.take() {
                self.terminals.show(Some(&terminal), project.as_deref());
            }
            self.setup.watch();
            self.dependencies.watch();
            if let Some(change) = self.claude_login.watch() {
                // (Whichever project's alerts it's among: it's for them all)
                for alerts in self.other_alerts.values_mut().map(|(alerts, _)| alerts).chain([&mut self.alerts]) {
                    alerts.retain(|(text, _)| !crate::claude_login::is_warning(text));
                }
                if let crate::claude_login::Change::Warn(text, variant) = change {
                    self.alert(text, variant.to_string());
                }
            }
            // (Through `alert`: newest first, a toast, and the most kept)
            let said: Vec<(String, String)> = self.triggers.alerts.drain(..).chain(self.setup.alerts.drain(..)).chain(self.dependencies.alerts.drain(..)).collect();
            for (text, variant) in said {
                self.alert(text, variant);
            }
        }
        // Agents' jobs waiting for an answer count on Tools on a remote screen too, where they can be approved
        self.agents.watch();
        // Remote Connections' notices (a browser asking to connect) reach the alerts whether or not Account shows
        self.account.remote.take_incoming();
        for (text, variant) in std::mem::take(&mut self.account.remote.notices) {
            self.alert(text, variant);
        }
        self.tick();
    }

    /// The page's title and subtitle, as the bar shows them.
    fn page_titles(&self) -> (String, String) {
        match self.native_page {
            Some(NativePage::Page) => self.pages.title().unwrap_or_default(),
            Some(NativePage::Doc) => crate::app_pages::doc_title(&self.doc).unwrap_or_default(),
            Some(NativePage::Nav) => (String::from("Project Navigation"), String::from("Manage pages for this project")),
            Some(NativePage::Home) => self.home.title(),
            Some(NativePage::Plugin) => self.plugin_page.title(),
            Some(NativePage::Peer) => (String::from("Another Computer"), self.peer_screen.name.clone()),
            Some(page) => (page.title().to_string(), String::new()),
            None => (self.page.title.clone(), self.page.subtitle.clone()),
        }
    }

    /// The page's title in the middle of the bar (`rect`, in `ink`): cut short with "…" and its whole text its tooltip
    /// when it's wider than the room it has, a project page's edited by clicking it.
    fn bar_title_ui(&mut self, ui: &mut Ui, rect: Rect, ink: Color) {
        let (title, subtitle) = self.page_titles();
        let title = if title.is_empty() { String::from("Task Proxy") } else { title };
        let shown = if subtitle.is_empty() { title.clone() } else { format!("{title} : {subtitle}") };
        let size = ui.theme().heading_size;
        let (galley, cut) = ui.layout_text_fitted(&shown, size, rect.width().max(0.0));
        let at = vec2(rect.center().x - galley.size.x / 2.0, rect.center().y - galley.size.y / 2.0);
        let drawn = Rect::from_min_size(at, galley.size);
        ui.paint_galley(at, &galley, ink);
        let id = ui.make_id("page-title");
        let editable = (self.page.editable && self.native_page.is_none()) || self.native_page == Some(NativePage::Page);
        let r = ui.interact(drawn, id, if editable { Sense::CLICK } else { Sense::HOVER });
        ui.access(&r, Role::Heading, &title).level = Some(1);
        if cut {
            ui.tooltip(&r, &shown);
        }
        // A project's page has its title edited by clicking it, as the page's header does
        if editable {
            let edit = ui.make_id(("edit-title", id));
            ui.access_node(edit, drawn, Role::Button, "Edit Title");
            ui.tooltip(&r, "Edit Title");
            if r.clicked() && self.native_page == Some(NativePage::Page) {
                self.pages.editing_title = true;
            }
        }
    }

    /// What the keymap's keys for everywhere do: Search, the AI Guide, Open Terminals, and Open or Close Tools. Each
    /// area drawn on its own (GTK's) hears only the keys pressed while it has focus, so each asks for them; a window
    /// drawn whole asks once, in the bar (2026-12-14: only the bar asked, so on Linux they did nothing until the bar
    /// was clicked).
    fn key_actions(&mut self, ui: &mut Ui) {
        // (In a window drawn whole, every key goes to another computer's screen while that has focus)
        if self.whole && self.peer_has_keys() {
            return;
        }
        // Search, wherever focus is, by the keymap: the editor's selection searched in Files. All Pages and All Files
        // come on with it (2027-01-02: with All Files left off, what was typed was never found in the files)
        if ui.action("search.open") && shell_view::open_project(&self.app).is_some() {
            let selection = (self.native_page == Some(NativePage::Files)).then(|| self.files.selection_text()).flatten();
            self.search.toggle(selection, &["pages", "files"]);
        }
        // The AI Guide's Tools tab, wherever focus is, by the keymap: opened, or closed when it shows
        if ui.action("ai.guide") {
            if self.panel == Some(Panel::AiGuide) {
                self.set_panel(None);
            } else {
                self.open_screen("ai-guide", None, None);
            }
        }
        // Open or Close Tools, and Open Terminals, wherever focus is, by the keymap
        if ui.action("tools.terminals") {
            self.open_screen("terminals", None, None);
        }
        if ui.action("tools.toggle") {
            match self.panel {
                Some(_) => self.set_panel(None),
                None => self.open_screen(TOOLS.first().map_or("terminals", |t| t.0), None, None),
            }
        }
    }

    /// Whether another computer's screen shows and is sent the keys pressed on the page.
    fn peer_has_keys(&self) -> bool {
        self.native_page == Some(NativePage::Peer) && self.peer_screen.takes_keys()
    }

    /// `key_actions` in an area other than the bar, which asks for them itself in a window drawn whole.
    fn area_key_actions(&mut self, ui: &mut Ui) {
        if !self.whole {
            self.key_actions(ui);
        }
    }

    /// The bar's buttons, left to right in `ui`: a ticket's timer, Even Out Panes, Search, the environment and the
    /// VPN while a project is open, then Check for Updates, Save, the screen saver, Feedback and Tools; and the keys
    /// the keymap gives them, wherever focus is.
    fn bar_buttons_ui(&mut self, ui: &mut Ui, which: BarButtons) {
        let (most, rest) = (which != BarButtons::Rest, which != BarButtons::Most);
        let project_open = shell_view::open_project(&self.app).is_some();
        let timing = crate::ticket_timer::kept(&self.app).is_some() || !crate::ticket_timer::entries(&self.app).is_empty();
        let split = project_open && self.panes.tree.panes().len() > 1;
        if timing && rest {
            let app = self.app.clone();
            self.timer.header_ui(ui, &app);
        }
        if let Some((text, variant)) = self.timer.said.take() {
            self.alert(text, variant);
        }
        // Search, to the left of the environment's choice, while a project is open
        if split && which == BarButtons::All && crate::icons::button_tip(ui, EVEN_OUT_ICON, 38.0, EVEN_OUT, "Even out the widths and heights of the page's panes").clicked() {
            self.panes.tree.even_out();
        }
        if project_open && most {
            let tip = crate::keys::tip(ui, "Search the project", "search.open");
            let icon = "magnifying-glass|theme:info|fill|backing|bordered";
            let r = if self.phone { crate::icons::button_tip(ui, icon, 38.0, "Search", &tip) } else { crate::icons::labeled_button(ui, icon, 38.0, "Search", &tip) };
            if r.clicked() {
                self.search.toggle(None, &[]);
            }
        }
        if project_open && rest {
            self.environment_ui(ui);
            // The project's VPN, while it's connected or connecting
            if self.vpn.header_ui(ui) {
                self.go("/vpn");
            }
        }
        // (Only the computer updates Task Proxy: a remote browser's screen shows it, off)
        let remote = crate::remote_screens::is_remote();
        // (Checking every 6 hours when that's on: what's found shows on the icon, with how many)
        self.home.settings.auto_check(ui);
        let found = self.home.settings.updates_found();
        let (icon, label) = if found > 0 { (UPDATES_FOUND_ICON, format!("{found} update{} available", if found == 1 { "" } else { "s" })) } else { (UPDATE_ICON, String::from("Check for Updates")) };
        if rest {
            let r = ui.add_enabled(!remote, |ui| crate::icons::button(ui, icon, 38.0, &label));
            if found > 0 {
                ui.badge(&r, found as u32);
            }
            if r.clicked() {
                // (In a dialog over the page shown, offering what it found: 2026-12-07, it went to Settings instead)
                self.home.settings.ask_for_updates();
                self.start_menu &= !self.phone;
            }
        }
        // (No newer version, or no answer, is said in an alert: only an update found opens the dialog)
        if self.home.settings.ask.is_some() {
            self.home.settings.take_incoming();
        }
        if let Some((text, variant)) = self.home.settings.said.take() {
            self.alert(text, variant.to_string());
        }
        // (Its tooltip says its keys as they're bound now)
        let save_tip = crate::keys::tip(ui, "Save", "save");
        if most && crate::icons::button_tip(ui, SAVE_ICON, 38.0, "Save", &save_tip).clicked() {
            self.core.save();
        }
        // The screen saver chosen in Settings, started now (on this computer, from a remote screen too)
        let saver = crate::screen_saver::Config::read(&shell_view::app_value(&self.app, crate::screen_saver::KEY)).saver;
        if rest && crate::icons::button_tip(ui, SAVER_ICON, 38.0, SAVER_BUTTON, &format!("Start the screen saver ({}) now", saver.label())).clicked() && !crate::screen_saver::start_now() {
            self.alert(String::from("The screen saver can't show from here."), String::from("danger"));
        }
        if most {
            self.key_actions(ui);
        }
        // (Its conversation is read again for the screen shown each time its tab shows)
        if self.panel != Some(Panel::AiGuide) && self.ai_guide.open {
            self.ai_guide.hidden();
        }
        if rest && crate::icons::button(ui, FEEDBACK_ICON, 38.0, "Provide us your feedback").clicked() {
            self.feedback = Some((String::new(), None));
            // (Its dialog is over the page, which a phone's menu covers)
            self.start_menu = false;
        }
        if !most {
            // (On a phone the Help bubble would cover the page: its button is here)
            if self.help_of().is_some() && crate::icons::button(ui, "question|theme:info|fill|backing|bordered", 38.0, "Help").clicked() {
                self.help_open = true;
                self.start_menu = false;
            }
            return;
        }
        let count = self.running() + self.alerts.len() + self.notifications.shown.len() + self.services.failing() + self.agents.waiting() + self.dependencies.vulnerable();
        let tools = if count > 0 { format!("{TOOLS_ICON}|count:{count}") } else { TOOLS_ICON.to_string() };
        let r = crate::icons::button(ui, &tools, 38.0, "Tools");
        self.tools_button = Some(r.rect);
        if r.clicked() {
            if self.panel.is_some() {
                self.set_panel(None);
            } else {
                // On the tool last shown in this project
                match self.kept_tool() {
                    Some(tool) => self.set_panel(Some(tool)),
                    None => self.open_screen("terminals", None, None),
                }
            }
        }
    }

    /// The open project's environment, chosen in the header: each in its colour (Variables, Manage), a protected one
    /// saying so. While another computer's screen is shown, which has a bar and an environment of its own, this one says
    /// it's this computer's (2026-12-22: it was taken for the other's, missing its environments).
    fn environment_ui(&mut self, ui: &mut Ui) {
        let (environments, active) = self.variables.environments();
        let names: Vec<String> = environments.iter().filter_map(|e| e["name"].as_str().map(String::from)).collect();
        let icons = crate::variables::env_icons(&environments);
        let titles: Vec<String> = environments
            .iter()
            .map(|e| {
                let name = e["name"].as_str().unwrap_or_default();
                if e["protected"] == true { format!("{name} (protected: running there asks first)") } else { name.to_string() }
            })
            .collect();
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        let icons: Vec<&str> = icons.iter().map(String::as_str).collect();
        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        let mut at = names.iter().position(|n| *n == active).unwrap_or(0);
        let look = fabric_ui::TileSelect { item_size: Some(ui.theme().text_size * 6.0), titles: Some(&titles), width_chars: Some(8.0), ..Default::default() };
        let ours = !self.peer_screen.desktop_id.is_empty();
        // (In a narrow bar only its tooltip and name say so, so the buttons after it keep their room)
        let label = if ours && self.bar_room >= OURS_LABEL_ROOM { "This computer:" } else { "" };
        let r = ui.push_id("environment", |ui| crate::widgets::select_with(ui, label, &mut at, &labels, &icons, look));
        let name = if ours { "This computer's environment" } else { "Environment" };
        ui.access(&r, Role::ComboBox, name);
        let shown = titles.get(at).copied().unwrap_or(active.as_str());
        let more = if ours { ". The other computer's is in its own title bar" } else { "" };
        ui.tooltip(&r, &format!("{name}: {shown}{more}"));
        if r.changed()
            && let Some(name) = names.get(at)
        {
            self.variables.choose_environment(name);
        }
    }

    /// The favorites bar along the bottom, as the web one is: the pencil that manages them, then an icon for each
    /// favorite the open project shows.
    /// A favorite asking to trust its project asks where favorites are managed, going there as a link does: a page
    /// with unsaved changes asks first, once. Staying on the page drops the favorite.
    fn route_favorite_trust(&mut self) {
        let Some(id) = self.favorites.trust.clone() else {
            self.trust_routed = None;
            return;
        };
        if self.native_page == Some(NativePage::Favorites) {
            self.trust_routed = None;
        } else if self.trust_routed.as_deref() != Some(id.as_str()) {
            self.trust_routed = Some(id);
            self.go(NativePage::Favorites.path());
        } else if self.pages.leave.is_none() {
            // (Asked and stayed)
            self.favorites.trust = None;
            self.trust_routed = None;
        }
    }

    /// The values the project page shown has, for a favorite's page scope (none over any other page).
    fn page_values(&self) -> Vec<(String, String)> {
        match self.page.path.strip_prefix('/') {
            Some(id) if is_page_path(&self.page.path) => self.pages.set_values(id),
            _ => Vec::new(),
        }
    }

    /// The window's bar along its bottom: the logo and project picker on the nav's side, the favorite scripts, the
    /// page's title in the middle and the app's buttons at the right (2026-12-10: the title and buttons were a header
    /// over the page).
    pub fn favorites_ui(&mut self, ui: &mut Ui) {
        crate::look::apply(ui, &self.app);
        self.bar_watch();
        let full = ui.max_rect();
        // (Not the Tools button, which opens and closes the drawer itself)
        let tools_button = self.tools_button.unwrap_or_else(|| Rect::from_min_max(vec2(full.max.x - 56.0, full.min.y), full.max));
        self.close_floating_on_press_except(ui, None, Some(tools_button));
        let ink = crate::widgets::title_bar(ui, full);
        // (Runs are counted from what Terminals has been told)
        self.terminals.take_incoming();
        let page = self.page_values();
        self.favorites.receive(&page);
        if let Some((run, project)) = self.favorites.started.take() {
            self.open_screen("terminals", Some(&run), Some(&project));
        }
        if let Some(run) = self.favorites.started_remote.take() {
            self.follow_remote(&run);
        }
        self.route_favorite_trust();
        // The nav not docked open: the logo at the bar's left, as tall as the nav's (over the page above the bar),
        // opening the start menu
        let logo_shown = !self.nav_open || self.phone;
        if !logo_shown {
            self.start_menu = false;
        }
        // (On the nav's side: the logo in the corner, the project picker beside it, toward the favorites)
        // (On a phone within the bar, so it covers nothing of the page, and the picker is in the start menu)
        let right = self.nav_right && !self.phone;
        let logo_side = if self.phone { FAVORITES_H - 8.0 } else { LOGO_SIDE };
        let logo_x = if right { full.max.x - 4.0 - logo_side } else { full.min.x + 4.0 };
        // (Over the page beyond the bar: above it along the bottom, below it along the top)
        let top = title_bar_top(&self.app);
        let logo_y = if top { full.min.y + 4.0 } else { full.max.y - 4.0 - logo_side };
        let logo_at = Rect::from_min_size(vec2(logo_x, logo_y), vec2(logo_side, logo_side));
        let projects = shell_view::projects(&self.app);
        let picker_w = if logo_shown && !self.phone && !projects.is_empty() { BAR_PICKER_W.min((full.width() - LOGO_SIDE - 16.0) / 2.0).max(0.0) } else { 0.0 };
        let taken = if logo_shown { logo_side + 4.0 + picker_w + if picker_w > 0.0 { 8.0 } else { 0.0 } } else { 0.0 };
        let inner = full.expand(-4.0);
        let bar_rect = if right { Rect::from_min_max(inner.min, vec2(inner.max.x - taken, inner.max.y)) } else { Rect::from_min_max(vec2(inner.min.x + taken, inner.min.y), inner.max) };
        if picker_w > 0.0 {
            let x = if right { logo_at.min.x - 8.0 - picker_w } else { logo_at.max.x + 8.0 };
            let mut p = ui.child_ui(Rect::from_min_size(vec2(x, inner.min.y), vec2(picker_w, inner.height())), Direction::Vertical);
            if std::mem::take(&mut self.home.icons_changed) {
                self.project_picker.read_icons();
                self.bar_picker.read_icons();
            }
            let open = shell_view::open_project(&self.app);
            if let Some(project) = self.bar_picker.ui(&mut p, &projects, open.as_ref().map(|o| o.path.as_str())).and_then(|at| projects.get(at)) {
                let (name, path) = (project.name.clone(), project.path.clone());
                self.open_project(&name, &path);
            }
        }
        // The buttons against the bar's right end (where they were last measured), the title in the bar's middle
        // between the favorites and them, and the favorites in what's left
        self.bar_room = bar_rect.width();
        let buttons_w = self.bar_buttons_w.min(bar_rect.width());
        let buttons_rect = Rect::from_min_max(vec2(bar_rect.max.x - buttons_w, bar_rect.min.y), bar_rect.max);
        let mut buttons = ui.child_ui(buttons_rect, Direction::Horizontal { wrap: false });
        let started = buttons.cursor().x;
        self.bar_buttons_ui(&mut buttons, if self.phone { BarButtons::Most } else { BarButtons::All });
        let used = buttons.cursor().x - started;
        drop(buttons);
        if (used - self.bar_buttons_w).abs() > 0.5 {
            self.bar_buttons_w = used;
            ui.ctx().request_repaint_after(0.0);
        }
        let gap = 12.0;
        let (left, right) = (bar_rect.min.x, buttons_rect.min.x - gap);
        let size = ui.theme().heading_size;
        let (title, subtitle) = self.page_titles();
        let shown = if subtitle.is_empty() { title } else { format!("{title} : {subtitle}") };
        let want = ui.layout_text(if shown.is_empty() { "Task Proxy" } else { &shown }, size, None).size.x;
        let title_w = want.min((right - left).max(0.0));
        let centre = full.center().x.clamp(left + title_w / 2.0, (right - title_w / 2.0).max(left + title_w / 2.0));
        let title_rect = Rect::from_min_max(vec2(centre - title_w / 2.0, bar_rect.min.y), vec2(centre + title_w / 2.0, bar_rect.max.y));
        self.bar_title_ui(ui, title_rect, ink);
        let favorites_rect = Rect::from_min_max(bar_rect.min, vec2((title_rect.min.x - gap).max(left), bar_rect.max.y));
        if !self.phone {
            let mut row = ui.child_ui(favorites_rect, Direction::Horizontal { wrap: false });
            self.favorites_row_ui(&mut row);
        }
        if logo_shown {
            self.start_menu_ui(ui, full, logo_at);
        }
    }

    /// The favorite scripts, and the pencil that goes to where they're managed (and back).
    fn favorites_row_ui(&mut self, ui: &mut Ui) {
        if self.favorites.bar_ui(ui) {
            if self.native_page == Some(NativePage::Favorites) {
                let back = self.page.path.clone();
                self.go(&back);
            } else {
                self.go(NativePage::Favorites.path());
            }
        }
    }

    /// The start menu over the favorites bar (`bar`) while it's open, then the logo (`logo_at`) that opens and closes
    /// it, over the menu's bottom left corner as the nav's logo is in the nav. Going anywhere from it closes it, as do
    /// Escape and a press anywhere else.
    fn start_menu_ui(&mut self, ui: &mut Ui, bar: Rect, logo_at: Rect) {
        let logo = *self.bar_logo.get_or_insert_with(|| fabric_ui::images::decode(LOGO).ok().and_then(|image| ui.ctx().load_image(image.width, image.height, image.rgba)));
        if self.start_menu {
            // As tall as what it holds, up to the window's top
            let open = shell_view::open_project(&self.app);
            let screens = if open.is_some() { PROJECT_LINKS.len() } else { 0 };
            let least = nav_least(ui);
            if let Some(open) = &open {
                let (links, plugin_links) = self.nav_links(open);
                self.measure_nav(ui, &links, &plugin_links);
            }
            let width = if open.is_some() { self.menu_w.min((bar.width() * 2.0 / 3.0).floor()).max(least) } else { least }.ceil();
            // (Across a phone's whole width, with its project picker and the bar's other buttons)
            let width = if self.phone { bar.width() } else { width };
            let laid = if self.phone { bottom_rows(width, screens + 1) } else { bottom_layout(width, screens + 1) };
            let list_h = if open.is_some() { self.nav_list_h } else { 0.0 };
            let head = if self.phone { self.phone_menu_h + self.nav_picker_h } else { 36.0 };
            let want = head + list_h + 4.0 + laid.height + 4.0;
            let window = ui.ctx().host_window_rect().or(ui.ctx().window_rect()).unwrap_or(bar);
            // (Up from the bar along the bottom, over its logo; down from under the logo along the top)
            let top = title_bar_top(&self.app);
            // (A phone's is beside its bar, never over it)
            let (above, below) = if self.phone { (bar.min.y, bar.max.y) } else { (bar.max.y, logo_at.max.y) };
            let room = if top { window.max.y - 8.0 - below } else { above - (window.min.y + 8.0) }.max(LOGO_SIDE + 80.0).floor();
            let height = want.min(room).ceil();
            let x = if self.nav_right && !self.phone { bar.max.x - width } else { bar.min.x };
            let at = |height: f32| Rect::from_min_size(vec2(x, if top { below } else { above - height }), vec2(width, height));
            // Its popup is all the room there is, the menu drawn at its end by the bar: a popup of its own (GTK's) moved
            // and sized as the folders open and close would show a frame or more out of place, its bottom off the bar
            let (area, rect) = (at(room), at(height));
            let (before, before_page) = (self.page.path.clone(), self.native_page);
            let before_project = open.map(|o| o.path);
            ui.floating_parts("start-menu", area, |ui| {
                self.nav_body(&mut ui.child_ui_clipped(rect, Direction::Vertical), true);
                let line = ui.theme().text.alpha(0.25);
                ui.paint_stroke(rect, line, 1.0, 0.0);
                if ui.consume_plain_key(fabric_ui::Key::Escape) {
                    self.start_menu = false;
                }
                ui.area_motion(Motion::grow(logo_at.center()));
                ((), vec![rect])
            });
            // (Going anywhere from it closes it: a page, a screen, another project)
            if self.page.path != before || self.native_page != before_page || shell_view::open_project(&self.app).map(|o| o.path) != before_project {
                self.start_menu = false;
            }
        } else {
            // (Opened again, its folders show as they are, none of them moving)
            self.nav_folds.clear();
        }
        let opened = ui.floating_area("start-logo", logo_at, |ui| {
            let id = ui.make_id("start-logo");
            let r = ui.interact(logo_at, id, Sense::CLICK);
            match logo {
                Some(logo) => ui.paint_image(logo, logo_at.expand(if self.phone { 0.0 } else { -4.0 }), Color::WHITE),
                None => crate::icons::paint(ui, "hamburger", logo_at.expand(if self.phone { -8.0 } else { -20.0 }), ui.theme().text),
            }
            if r.hovered {
                ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
            }
            ui.access(&r, Role::Button, if self.start_menu { "Close the start menu" } else { "Open the start menu" });
            ui.tooltip(&r, "Task Proxy: projects, pages and screens");
            r.clicked()
        });
        if opened {
            self.start_menu = !self.start_menu;
            // (Tools over the page would cover the menu, and the logo's own press doesn't close it: the logo is a popup.
            // 2027-01-01: on a phone with Tools open, the menu showed for a frame and was then under it)
            if self.start_menu && self.tools_over_page() && self.panel.is_some() {
                self.set_panel(None);
            }
        }
    }

    /// The nav, as the web one is: the logo and Dashboard, the project picker, the open project's pages (folders
    /// opening in place), then at the bottom its own screens as icons and the nav's controls.
    pub fn nav_ui(&mut self, ui: &mut Ui) {
        // (The app's theme and accessibility settings, as the page has them)
        crate::look::apply(ui, &self.app);
        self.area_key_actions(ui);
        // Floating in an area of its own, it slides in from its edge as it opens
        let shown = self.drawer_shown(ui, 0);
        let out = if self.nav_right { ui.max_rect().width() } else { -ui.max_rect().width() };
        ui.transformed(Motion::slide(vec2(out, 0.0)), shown, |ui| self.nav_body(ui, false));
    }

    /// The nav's content: down the window's side, or as the start menu (`menu`), its controls at its top and no logo
    /// of its own (the favorites bar's is under it).
    fn nav_body(&mut self, ui: &mut Ui, menu: bool) {
        if !menu {
            self.close_floating_on_press(ui, Some("nav"));
        }
        // (A link dragged says so again below, while it's dragged; one let go of waits for the page area to take it)
        if self.panes.nav_drag.as_ref().is_some_and(|d| !d.dropped) {
            self.panes.nav_drag = None;
        }
        let full = ui.max_rect();
        let bg = ui.theme().panel_bg;
        ui.paint_rect(full, bg, 0.0);
        let open = shell_view::open_project(&self.app);
        let projects = shell_view::projects(&self.app);
        // (Settings, and the project's screens while one is open, above the controls, beside and over the logo)
        let screens: &[(&str, &str, &str)] = if open.is_some() { PROJECT_LINKS } else { &[] };
        let phone = menu && self.phone;
        let mut laid = if phone { bottom_rows(full.width(), screens.len() + 1) } else { bottom_layout(full.width(), screens.len() + 1) };
        // (The start menu on the right has its logo in its bottom right corner, over the bar's, the buttons mirrored)
        if menu && self.nav_right && !phone {
            laid = laid.mirrored(full.width());
        }
        let controls_h = if phone { self.phone_menu_h } else { 36.0 };
        let bottom_h = 4.0 + laid.height + 4.0 + if menu { 0.0 } else { controls_h };
        // (Its links and project picker end Web UI's padding short of its edge, so none looks cut off by it)
        // (and start as far in from the other side, so both sides match)
        let top = Rect::from_min_max(full.min + vec2(NAV_PAD, if menu { controls_h } else { 0.0 }), vec2(full.max.x - NAV_PAD, full.max.y - bottom_h));
        let mut top_ui = ui.child_ui(top, Direction::Vertical);
        let t = &mut top_ui;
        // (The logo and Settings, the home page, are at the bottom, with the project's screens)
        let home = self.page.path == "/" && matches!(self.native_page, None | Some(NativePage::Home));
        // (The start menu's is the favorites bar's, given to that bar's context, not the nav's: drawn in the menu too, as
        // a popup opened after the bar's logo covers it where each popup is a surface of its own)
        let logo = if phone {
            None
        } else if menu {
            self.bar_logo.flatten()
        } else {
            *self.logo.get_or_insert_with(|| fabric_ui::images::decode(LOGO).ok().and_then(|image| t.ctx().load_image(image.width, image.height, image.rgba)))
        };
        // From the bottom up: the project picker right above the project's screens, and its pages above that, kept
        // to the bottom while they're fewer than there's room for, in the Navigation Manager's order
        // (The start menu's projects are picked in the favorites bar beside the logo, except on a phone)
        let picks = !menu || phone;
        let picker_h = if projects.is_empty() || !picks { 0.0 } else { self.nav_picker_h };
        let list = Rect::from_min_max(top.min, vec2(top.max.x, (top.max.y - picker_h).max(top.min.y)));
        let picker = Rect::from_min_max(vec2(top.min.x, list.max.y), top.max);
        if !projects.is_empty() && picks {
            let mut p = t.child_ui(picker, Direction::Vertical);
            let start = p.cursor().y;
            p.add_space(2.0);
            // (An icon chosen in Settings shows here too)
            if std::mem::take(&mut self.home.icons_changed) {
                self.project_picker.read_icons();
                self.bar_picker.read_icons();
            }
            if let Some(project) = self.project_picker.ui(&mut p, &projects, open.as_ref().map(|o| o.path.as_str())).and_then(|at| projects.get(at)) {
                let (name, path) = (project.name.clone(), project.path.clone());
                self.open_project(&name, &path);
            }
            p.add_space(2.0);
            let used = (p.cursor().y - start).ceil();
            if (used - self.nav_picker_h).abs() >= 1.0 {
                self.nav_picker_h = used;
                p.request_repaint();
            }
        }
        if let Some(open) = &open {
            let (links, plugin_links) = self.nav_links(open);
            // (The start menu was sized to them before it was drawn)
            if !menu {
                let before = self.nav_w;
                self.measure_nav(t, &links, &plugin_links);
                if self.nav_w != before {
                    t.request_repaint();
                }
            }
            let room = list.height();
            let mut l = t.child_ui(list, Direction::Vertical);
            let scroll_down = self.nav_scrolled_for.as_deref() != Some(open.path.as_str());
            let list_h = self.nav_list_h;
            l.scroll_area("nav", room, |t| {
                // (Fewer than there's room for: pushed down against the picker)
                let scrolled = list.min.y - t.cursor().y;
                t.add_space((room - list_h).max(0.0));
                // (Scrolled past the end of a list getting shorter, which the scroll area learns only once it's drawn:
                // drawn that much lower, its end stays where it was)
                let start = t.cursor();
                let past = (scrolled - (list_h - room).max(0.0)).max(0.0);
                let mut rows = t.child_ui(Rect::from_min_size(start + vec2(0.0, past), vec2(t.available_width(), list_h)), Direction::Vertical);
                for (index, link) in links.iter().enumerate() {
                    self.link_ui(&mut rows, link, 0.0, "", Some(vec![index]));
                }
                if !plugin_links.is_empty() {
                    let line = Rect::from_min_size(rows.cursor(), vec2(rows.available_width(), NAV_LINE_H));
                    rows.child_ui(line, Direction::Vertical).separator();
                    rows.add_space(NAV_LINE_H);
                    for link in &plugin_links {
                        self.link_ui(&mut rows, link, 0.0, "", None);
                    }
                }
                drop(rows);
                t.reserve(Rect::from_min_size(start, vec2(t.available_width(), list_h)));
                // (More than there's room for: opened at the bottom, nearest the picker)
                if scroll_down && list_h > room {
                    t.scroll_to_rect(Rect::from_min_size(start + vec2(0.0, list_h - 1.0), vec2(1.0, 1.0)));
                }
            });
            if scroll_down && list_h > 0.0 {
                self.nav_scrolled_for = Some(open.path.clone());
            }
        }
        drop(top_ui);
        let bottom = Rect::from_min_max(vec2(full.min.x, full.max.y - bottom_h), full.max);
        let mut b = ui.child_ui(bottom, Direction::Vertical);
        let origin = bottom.min + vec2(0.0, 4.0);
        // The logo, at the bottom left: home too
        if let Some(logo) = logo {
            let at = Rect::from_min_size(origin + laid.logo, vec2(LOGO_SIDE, LOGO_SIDE));
            let id = b.make_id("nav-logo");
            let r = b.interact(at, id, Sense::CLICK);
            b.paint_image(logo, at.expand(-4.0), Color::WHITE);
            if r.hovered {
                b.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
            }
            b.access(&r, Role::Button, if menu { "Close the start menu" } else { "Task Proxy" });
            if r.clicked() {
                if menu {
                    self.start_menu = false;
                } else {
                    self.go("/");
                }
            }
        }
        // Settings (named as home is now: Security Key or First Project before there are projects), then the
        // project's screens
        let label = self.home.nav_name();
        let buttons = std::iter::once((label, "/", "gear|fill|bordered|theme:secondary|backing")).chain(screens.iter().copied());
        for ((name, path, icon), at) in buttons.zip(laid.buttons.iter()) {
            let place = Rect::from_min_size(origin + *at, vec2(LINK_CELL, LINK_CELL));
            // (The page shown has its icon marked, as the web nav's current link is)
            let shown = if path == "/" {
                home
            } else {
                match self.native_page {
                    Some(page) => page.path() == path,
                    None => self.page.path == path,
                }
            };
            if shown {
                let (bg, _) = crate::widgets::active(&b);
                b.paint_rect(place, bg.alpha(0.6), 2.0);
            }
            let mut cell = b.child_ui(place, Direction::Horizontal { wrap: false });
            // (Tests counts the tests that failed when last run)
            let failing = if path == NativePage::Tests.path() { self.tests.failing() } else { 0 };
            let icon = if failing > 0 { format!("{icon}|count:{failing}") } else { icon.to_string() };
            let r = crate::icons::button(&mut cell, &icon, LINK_CELL, name);
            if r.clicked() {
                self.go(path);
            }
            // (Dragged onto the page, it opens in a pane of its own there)
            self.nav_drag_source(&mut cell, &r, path);
        }
        drop(b);
        if phone {
            self.phone_menu_ui(ui, Rect::from_min_size(full.min, vec2(full.width(), controls_h)));
            return;
        }
        if menu {
            // The start menu's controls, at its top: dock the nav down the window's side (on the side chosen), or close
            let controls = Rect::from_min_size(full.min, vec2(full.width(), controls_h));
            let theme_bg = ui.theme().header_bg;
            ui.paint_rect(controls, theme_bg, 0.0);
            let mut row = ui.child_ui(controls.expand(-3.0), Direction::Horizontal { wrap: false });
            row.add_space((controls.width() - 3.0 * 30.0 - 16.0).max(0.0) / 2.0);
            let to = if self.nav_right { ("Set navigation to left", "drawer|rotate:90") } else { ("Set navigation to right", "drawer|rotate:-90") };
            if crate::icons::button(&mut row, to.1, 30.0, to.0).clicked() {
                self.nav_right = !self.nav_right;
                self.save_drawer("app-drawer-nav", if self.nav_right { "right" } else { "left" }, None);
            }
            let (dock_icon, dock_label) = dock_toggle(false, self.nav_right, "navigation");
            if crate::icons::button(&mut row, dock_icon, 30.0, &dock_label).clicked() {
                self.nav_docked = true;
                self.nav_open = true;
                self.start_menu = false;
                self.save_drawer("app-drawer-nav", if self.nav_right { "right" } else { "left" }, None);
            }
            if crate::icons::button(&mut row, "xmark", 30.0, "Close menu").clicked() {
                self.start_menu = false;
            }
            return;
        }
        let mut b = ui.child_ui(bottom, Direction::Vertical);
        let controls = Rect::from_min_max(vec2(bottom.min.x, bottom.max.y - 36.0), bottom.max);
        let theme_bg = b.theme().header_bg;
        b.paint_rect(controls, theme_bg, 0.0);
        let mut row = b.child_ui(controls.expand(-3.0), Direction::Horizontal { wrap: false });
        row.add_space((controls.width() - 3.0 * 30.0 - 16.0).max(0.0) / 2.0);
        // As Web UI's drawer footer: move it to the other side, dock or hide it, then close it
        let to = if self.nav_right { ("Set navigation to left", "drawer|rotate:90") } else { ("Set navigation to right", "drawer|rotate:-90") };
        if crate::icons::button(&mut row, to.1, 30.0, to.0).clicked() {
            self.nav_right = !self.nav_right;
            self.save_drawer("app-drawer-nav", if self.nav_right { "right" } else { "left" }, None);
        }
        let (dock_icon, dock_label) = dock_toggle(self.nav_docked, self.nav_right, "navigation");
        if crate::icons::button(&mut row, dock_icon, 30.0, &dock_label).clicked() {
            self.nav_docked = !self.nav_docked;
            if !self.nav_docked {
                self.nav_open = false;
            }
            self.save_drawer("app-drawer-nav", if self.nav_right { "right" } else { "left" }, None);
        }
        if crate::icons::button(&mut row, "xmark", 30.0, "Close navigation").clicked() {
            self.nav_open = false;
        }
    }

    /// The top of a phone's start menu, at `at`: the bar's buttons its bar has no room for, with the menu's Close at the
    /// right, then the favorite scripts.
    fn phone_menu_ui(&mut self, ui: &mut Ui, at: Rect) {
        let theme_bg = ui.theme().header_bg;
        ui.paint_rect(at, theme_bg, 0.0);
        let close = Rect::from_min_size(vec2(at.max.x - 4.0 - 38.0, at.min.y + 4.0), vec2(38.0, 38.0));
        if crate::icons::button(&mut ui.child_ui(close, Direction::Horizontal { wrap: false }), "xmark", 38.0, "Close menu").clicked() {
            self.start_menu = false;
        }
        let mut column = ui.child_ui(Rect::from_min_max(at.min + vec2(4.0, 4.0), vec2(close.min.x - 4.0, at.max.y)), Direction::Vertical);
        column.horizontal_wrapped(|ui| self.bar_buttons_ui(ui, BarButtons::Rest));
        let start = column.cursor().y;
        drop(column);
        let mut column = ui.child_ui(Rect::from_min_max(vec2(at.min.x + 4.0, start), vec2(at.max.x - 4.0, at.max.y)), Direction::Vertical);
        column.horizontal_wrapped(|ui| self.favorites_row_ui(ui));
        let used = (column.cursor().y - at.min.y).ceil();
        if (used - self.phone_menu_h).abs() >= 1.0 {
            self.phone_menu_h = used;
            column.request_repaint();
        }
    }

    /// The open project's links and the plugins', the folders open that were left so, and those holding the page shown.
    fn nav_links(&mut self, open: &shell_view::OpenProject) -> (Vec<NavLink>, Vec<NavLink>) {
        let links = open.navigation.clone();
        // The folders left open in this project, as it was last left (2026-12-08: the Jira folder closed again
        // every time the project opened)
        if self.open_groups_for.as_deref() != Some(open.path.as_str()) {
            self.open_groups_for = Some(open.path.clone());
            self.nav_folds.clear();
            self.open_groups = shell_view::project_value(&self.app, NAV_OPEN_KEY)
                .and_then(|(_, v)| v.as_array().map(|keys| keys.iter().filter_map(|k| k.as_str().map(String::from)).collect()))
                .unwrap_or_default();
        }
        // The plugins' pages, below the project's own, as the web nav's second part
        if std::mem::take(&mut self.plugins.changed) {
            self.plugin_nav.refresh();
        }
        let plugin_links = self.plugin_nav.links().to_vec();
        // The folders holding the page shown open as it shows, as Web UI's nav groups do (`openForPage`); closing
        // one after stays as the user leaves it
        let shown = self.page.path.split('?').next().unwrap_or_default().to_string();
        let listed = links.len() + plugin_links.len();
        if self.nav_opened_for != (shown.clone(), listed) {
            self.nav_opened_for = (shown.clone(), listed);
            for key in groups_holding(&links, &shown, "").into_iter().chain(groups_holding(&plugin_links, &shown, "")) {
                self.open_groups.insert(key);
            }
        }
        (links, plugin_links)
    }

    /// How tall the nav's list is and how wide it and the start menu are, worked out before they're drawn, so what's
    /// drawn is never placed by the frame before's: each folder moved on as it opens or closes (`NavFold`).
    fn measure_nav(&mut self, ui: &mut Ui, links: &[NavLink], plugin_links: &[NavLink]) {
        let mut widest = (0.0, 0.0);
        self.nav_list_h = self.measure_links(ui, links, 0.0, "", true, &mut widest);
        if !plugin_links.is_empty() {
            self.nav_list_h += NAV_LINE_H + self.measure_links(ui, plugin_links, 0.0, "", true, &mut widest);
        }
        // As wide as its widest link (and room for the scroll bar), at least 36 characters (half again Web UI's 24, so
        // the project's name in the picker isn't cut short);
        // the window's layout keeps it to two thirds of the window
        let least = nav_least(ui);
        let wide = |link: f32| (link + NAV_PAD * 2.0 + 12.0).max(least).ceil();
        (self.nav_w, self.menu_w) = (wide(widest.0), wide(widest.1));
    }

    /// How tall `links` are in the nav, at `parent`; `widest` grows to the widest of those that show (while `seen`),
    /// and of them all.
    fn measure_links(&mut self, ui: &mut Ui, links: &[NavLink], indent: f32, parent: &str, seen: bool, widest: &mut (f32, f32)) -> f32 {
        let row = crate::widgets::LINK_H + ui.theme().item_spacing.y;
        let mut height = 0.0;
        for link in links {
            let want = crate::widgets::nav_item_width(ui, &link.icon, &link.name, indent, !link.children.is_empty());
            widest.1 = widest.1.max(want);
            if seen {
                widest.0 = widest.0.max(want);
            }
            height += row;
            if link.children.is_empty() {
                continue;
            }
            let key = format!("{parent}/{}", link.name);
            let (now, open) = (ui.ctx().input().time, self.open_groups.contains(&key));
            let rest = if open { 1.0 } else { 0.0 };
            let mut fold = self.nav_folds.get(&key).copied().unwrap_or(NavFold { at: rest, time: now, height: 0.0 });
            fold.step(open, now);
            if ui.theme().reduce_motion {
                fold.at = rest;
            }
            if fold.at != rest {
                ui.request_repaint();
            }
            fold.height = self.measure_links(ui, &link.children, indent + 16.0, &key, seen && fold.at > 0.0, widest);
            height += fold.shown();
            self.nav_folds.insert(key, fold);
        }
        height
    }

    /// A nav link, or a folder of them at `parent` (the names of the folders it's in), opened in place; one of the
    /// project's own (at `at` in its navigation) has a menu to make, rename, move and delete pages.
    fn link_ui(&mut self, ui: &mut Ui, link: &NavLink, indent: f32, parent: &str, at: Option<Vec<usize>>) {
        let shown = |url: &str| match self.native_page {
            Some(NativePage::Page) | Some(NativePage::Plugin) | None => self.page.path.split('?').next() == Some(url),
            Some(page) => page.path() == url,
        };
        if link.children.is_empty() && link.url.is_some() {
            let selected = link.url.as_deref().is_some_and(shown);
            let r = crate::widgets::nav_link(ui, &link.icon, &link.name, selected, indent);
            if r.clicked()
                && let Some(url) = &link.url
            {
                self.go(url);
            }
            // (Dragged onto the page, it opens in a pane of its own there, or a tab of one)
            if let Some(url) = &link.url {
                self.nav_drag_source(ui, &r, url);
            }
            if let Some(at) = at {
                self.nav_menu_ui(ui, &r, link, &at);
            }
            return;
        }
        // (Kept by its place, so folders of one name in two places open apart)
        let key = format!("{parent}/{}", link.name);
        let mut open = self.open_groups.contains(&key);
        let r = crate::widgets::nav_group(ui, &link.icon, &link.name, &mut open, indent);
        if let Some(at) = &at {
            self.nav_menu_ui(ui, &r, link, at);
        }
        if open {
            self.open_groups.insert(key.clone());
        } else {
            self.open_groups.remove(&key);
        }
        // (Opened or closed by hand: kept with the project)
        if r.clicked() {
            let mut kept: Vec<&String> = self.open_groups.iter().collect();
            kept.sort();
            self.keep_project_value(NAV_OPEN_KEY, serde_json::json!(kept));
            // (It opens or closes from the next frame on)
            ui.request_repaint();
        }
        // As much of what's in it as shows while it opens or closes, from its top. (Its ids are its own, so opening or
        // closing it doesn't move those of the links after it)
        let Some(fold) = self.nav_folds.get(&key).copied().filter(|f| f.at > 0.0) else { return };
        let place = Rect::from_min_size(ui.cursor(), vec2(ui.available_width(), fold.shown()));
        ui.push_id(("nav-folder", &key), |ui| {
            let mut inside = ui.child_ui_clipped(place, Direction::Vertical);
            for (index, child) in link.children.iter().enumerate() {
                let inner = at.as_ref().map(|at| [at.as_slice(), &[index]].concat());
                self.link_ui(&mut inside, child, indent + 16.0, &key, inner);
            }
        });
        ui.add_space(place.height());
    }
}

impl Shell {
    /// A nav link's or folder's menu (right-click): New Page after it (or in it), Rename, Move Up and Down, Delete
    /// Page, and the Navigation Manager.
    fn nav_menu_ui(&mut self, ui: &mut Ui, r: &fabric_ui::Response, link: &NavLink, at: &[usize]) {
        use crate::page_manage::Target;
        let siblings = shell_view::open_project(&self.app).and_then(|o| {
            let parent = &at[..at.len() - 1];
            if parent.is_empty() { Some(o.navigation.len()) } else { crate::nav_manager::get(&o.navigation, parent).map(|p| p.children.len()) }
        });
        let index = at.last().copied().unwrap_or(0);
        let folder = link.url.is_none();
        let chosen = ui.context_menu(r, |ui| {
            let mut chosen = None;
            let items: [(&str, u8, bool); 9] = [
                ("Open", 0, !folder),
                ("Open in a New Tab", 7, !folder),
                ("Open to the Side", 8, !folder),
                (if folder { "New Page in Folder" } else { "New Page After" }, 1, true),
                (if folder { "Rename Folder" } else { "Rename Page" }, 2, true),
                ("Move Up", 3, index > 0),
                ("Move Down", 4, siblings.is_some_and(|n| index + 1 < n)),
                ("Delete Page", 5, !folder),
                ("Manage Navigation", 6, true),
            ];
            for (label, what, on) in items {
                if folder && (label.starts_with("Open") || label == "Delete Page") {
                    continue;
                }
                if ui.add_enabled(on, |ui| ui.menu_item(label)).clicked() {
                    chosen = Some(what);
                }
            }
            chosen
        });
        let url = link.url.clone().unwrap_or_default();
        match chosen.flatten() {
            Some(0) => self.go(&url),
            Some(1) if folder => self.page_manage.ask_new(None, Some(at.to_vec())),
            Some(1) => self.page_manage.ask_new(Some(&url), None),
            Some(2) if folder => self.page_manage.ask_rename(Target::Folder(at.to_vec())),
            Some(2) => self.page_manage.ask_rename(Target::Page(url)),
            Some(3) => self.page_manage.shift(at, true),
            Some(4) => self.page_manage.shift(at, false),
            Some(5) => self.page_manage.ask_delete(&url),
            Some(6) => self.go(NativePage::Nav.path()),
            Some(7) => self.open_in_pane(&url, crate::panes::Zone::Center),
            Some(8) => self.open_in_pane(&url, crate::panes::Zone::Right),
            _ => {}
        }
    }
}

/// The keys (as `link_ui` keeps folders) of the folders holding a link to `path`, outermost first.
fn groups_holding(links: &[NavLink], path: &str, parent: &str) -> Vec<String> {
    for link in links {
        if link.children.is_empty() {
            if link.url.as_deref() == Some(path) {
                return vec![String::new()];
            }
            continue;
        }
        let key = format!("{parent}/{}", link.name);
        let inner = groups_holding(&link.children, path, &key);
        if !inner.is_empty() {
            return std::iter::once(key).chain(inner.into_iter().filter(|k| !k.is_empty())).collect();
        }
    }
    Vec::new()
}

/// How long a nav folder takes to open or close, in seconds.
const FOLD: f64 = 0.3;

/// How tall the line between the project's links and the plugins' is, with the space round it.
const NAV_LINE_H: f32 = 9.0;

/// A folder of the nav, opening or closing.
#[derive(Clone, Copy, Debug, Default)]
struct NavFold {
    /// How far open it is, 0 to 1, at a steady pace, and when that was worked out.
    at: f64,
    time: f64,
    /// How tall what's in it is, whole.
    height: f32,
}

impl NavFold {
    /// Moves it on to `now`, toward `open`. It starts from rest by a frame at most, however long ago it was last
    /// drawn, and a slow frame moves it on by little enough that its way there still shows.
    fn step(&mut self, open: bool, now: f64) {
        let most = if self.at == 0.0 || self.at == 1.0 { 1.0 / 60.0 } else { 0.1 };
        let by = (now - self.time).clamp(0.0, most) / FOLD;
        self.at = if open { (self.at + by).min(1.0) } else { (self.at - by).max(0.0) };
        self.time = now;
    }

    /// How much of what's in it shows, in whole points: slow to start and to stop.
    fn shown(&self) -> f32 {
        let eased = self.at * self.at * (3.0 - 2.0 * self.at);
        (self.height * eased as f32).round()
    }
}

/// The nav's narrowest: 36 characters of its text, half again Web UI's (`min-width: 24ch`), which cut the project's
/// name in the picker to a few letters.
fn nav_least(ui: &mut Ui) -> f32 {
    let size = ui.theme().text_size;
    (ui.layout_text("0", size, None).size.x * 36.0).max(NAV_W)
}

/// Where alerts pop up: the page, beside any floating drawer open over it (the Tools drawer's tabs and buttons stay
/// clickable), and above what's at its bottom right (`corner`: the Help button, the logo). None when a drawer leaves too
/// little room for one (2026-12-21: they covered the drawer then).
fn toast_area(page: Rect, floating: &[Rect], corner: &[Rect]) -> Option<Rect> {
    let mut area = page;
    for drawer in floating {
        if drawer.max.y <= page.min.y || drawer.min.y >= page.max.y {
            continue;
        }
        if drawer.center().x > page.center().x {
            area.max.x = area.max.x.min(drawer.min.x);
        } else {
            area.min.x = area.min.x.max(drawer.max.x);
        }
    }
    // (The narrowest an alert is drawn, with its margins)
    if area.width() < 160.0 && area != page {
        return None;
    }
    // (An alert's width with its margins; one of these moved well up the page leaves the corner free)
    let column = Rect::from_min_max(vec2(area.max.x - 360.0, area.max.y - 160.0), area.max);
    if let Some(top) = corner.iter().filter(|r| r.min.y >= column.min.y && r.intersect(&column).is_positive()).map(|r| r.min.y).reduce(f32::min) {
        area.max.y = top;
    }
    Some(area)
}

/// Where each part of a window of `size` points goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub nav: Option<Rect>,
    /// The webview's place, or a native page's.
    pub page: Rect,
    pub favorites: Rect,
    pub tools: Option<Rect>,
}

/// A floating drawer coming in where it's drawn in an area of its own (`Shell::drawer_shown`).
#[derive(Default, Clone, Copy)]
struct DrawerMotion {
    /// It was open (floating) when last looked at.
    seen: bool,
    /// It has opened since its area last drew it: it starts to come in that area's next frame.
    fresh: bool,
    /// When it started to come in, by its area's clock, while it's coming.
    since: Option<f64>,
    /// It closed while floating, and is sliding out of its area.
    leaving: bool,
    /// When it started to go, by its area's clock.
    out_since: Option<f64>,
}

/// The nav down one side (when open), the Tools drawer down the other (when open), and between them the header, the
/// page and the favorites bar.
#[cfg(test)]
pub fn layout(size: Vec2, nav_open: bool, tools_open: bool, nav_right: bool, tools_left: bool) -> Layout {
    layout_with(size, nav_open, tools_open.then_some(PANEL_W), nav_right, tools_left)
}

/// `layout`, with the Tools drawer `tools` wide while open (as the user sized it).
#[cfg(test)]
pub fn layout_with(size: Vec2, nav_open: bool, tools: Option<f32>, nav_right: bool, tools_left: bool) -> Layout {
    layout_docked(size, nav_open.then_some(NAV_W), tools, nav_right, tools_left, true, true)
}

/// Whether a drawer's saved state (Web UI's `data-state`) has it docked.
fn is_docked(state: &serde_json::Value) -> bool {
    match &state["docked"] {
        serde_json::Value::String(s) => !s.is_empty() && s != "false",
        serde_json::Value::Bool(b) => *b,
        _ => false,
    }
}

/// Web UI's dock toggle for a drawer named `name`: its icon and what it does, docked or not.
/// The dock toggle's icon and name for a drawer on the right (`right`) or left: Hide's arrow points out of the page
/// toward the drawer's own side (2026-12-05: on the right it pointed left, into the page).
fn dock_toggle(docked: bool, right: bool, name: &str) -> (&'static str, String) {
    match (docked, right) {
        (true, false) => ("arrow-side-from-square|rotate:180", format!("Hide {name}")),
        (true, true) => ("arrow-side-from-square", format!("Hide {name}")),
        (false, _) => ("drawer|rotate:90|fill", format!("Dock {name}")),
    }
}

/// `l` with the title bar along the window's top, the page under it (Settings' Title Bar).
pub fn bar_on_top(mut l: Layout) -> Layout {
    let (top, bottom) = (l.page.min.y, l.favorites.max.y);
    l.favorites = Rect::from_min_max(vec2(l.favorites.min.x, top), vec2(l.favorites.max.x, top + FAVORITES_H));
    l.page = Rect::from_min_max(vec2(l.page.min.x, top + FAVORITES_H), vec2(l.page.max.x, bottom));
    l
}

/// `layout_with`, each drawer docked beside the page (taking its room) or floating over it (`nav_docked`,
/// `tools_docked`), where it's placed all the same. `nav` is the nav's width while it's open.
pub fn layout_docked(size: Vec2, nav: Option<f32>, tools: Option<f32>, nav_right: bool, tools_left: bool, nav_docked: bool, tools_docked: bool) -> Layout {
    let min_middle = 200.0;
    let size = size.max(vec2(min_middle, FAVORITES_H + 1.0));
    let tools_open = tools.is_some();
    let nav_open = nav.is_some();
    // (The nav at most two thirds of the window, as Web UI's side drawers are, leaving the page its room)
    let nav_w = if let Some(nav_w) = nav { nav_w.min(size.x * 2.0 / 3.0).min((size.x - min_middle).max(0.0)) } else { 0.0 };
    let tools_w = tools.map_or(0.0, |w| w.min((size.x - nav_w - min_middle).max(0.0)));
    // Each side's width: the nav and Tools on the sides they're set to (both on one side: the nav outside)
    // (The page takes the room of drawers floating over it)
    let (nav_room, tools_room) = (if nav_docked { nav_w } else { 0.0 }, if tools_docked { tools_w } else { 0.0 });
    let (left_w, right_w) = match (nav_right, tools_left) {
        (false, false) => (nav_room, tools_room),
        (true, true) => (tools_room, nav_room),
        (false, true) => (nav_room + tools_room, 0.0),
        (true, false) => (0.0, nav_room + tools_room),
    };
    let nav = nav_open.then(|| {
        let x = if nav_right { size.x - nav_w } else { 0.0 };
        Rect::from_min_size(vec2(x, 0.0), vec2(nav_w, size.y))
    });
    let tools = tools_open.then(|| {
        let x = match (nav_right, tools_left) {
            (_, false) if nav_right => size.x - nav_room - tools_w,
            (_, false) => size.x - tools_w,
            (false, true) => nav_room,
            (true, true) => 0.0,
        };
        Rect::from_min_size(vec2(x, 0.0), vec2(tools_w, size.y))
    });
    let (x0, x1) = (left_w, size.x - right_w);
    Layout {
        nav,
        page: Rect::from_min_max(vec2(x0, 0.0), vec2(x1, size.y - FAVORITES_H)),
        favorites: Rect::from_min_max(vec2(x0, size.y - FAVORITES_H), vec2(x1, size.y)),
        tools,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Going to another project page (or document, or tool page) is a change of page, seen as one; drawing the same
    /// page again isn't.
    #[test]
    fn each_page_shown_is_a_change_of_its_own() {
        let a = page_key(Some(NativePage::Page), "/3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e47");
        assert_eq!(a, page_key(Some(NativePage::Page), "/3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e47"));
        assert_ne!(a, page_key(Some(NativePage::Page), "/606e629f-1c20-49b5-9456-ee672ce34b87"));
        assert_ne!(page_key(Some(NativePage::Doc), "/about"), page_key(Some(NativePage::Doc), "/privacy"));
        assert_ne!(page_key(Some(NativePage::Files), "/x"), page_key(Some(NativePage::Git), "/x"));
        assert_eq!(page_key(Some(NativePage::Files), "/x"), page_key(Some(NativePage::Files), "/y"), "Files is one page");
    }
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// While another computer's screen is shown, the bar's environment says it's this computer's, with the Tools button
    /// still in the window when it's narrow; gone from that screen, it's the environment again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_environment_says_it_is_this_computers_over_anothers_screen() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let args = serde_json::json!({ "project": { "name": "Repo", "path": root.to_string_lossy().replace('\\', "/") } });
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(args).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let header = shell.clone();
        let mut harness = Harness::new(move |ui| header.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1400.0, 48.0)).steps(3);
        // (The label is part of the choice, between it and Search before it)
        let label_room = |h: &Harness, name: &str| h.get(Role::ComboBox, name).rect.min.x - h.get(Role::Button, "Search").rect.max.x;
        let without = label_room(&harness, "Environment");
        shell.borrow_mut().peer_screen.desktop_id = String::from("desk-1");
        harness.steps(3);
        assert!(label_room(&harness, "This computer's environment") > without + 40.0, "labelled");
        for width in [1400.0, 1000.0, 700.0] {
            harness.set_size(vec2(width, 48.0)).steps(3);
            harness.get(Role::ComboBox, "This computer's environment");
            let tools = harness.get(Role::Button, "Tools").rect;
            assert!(tools.max.x <= width, "{width}: {tools:?}");
        }
        shell.borrow_mut().peer_screen.desktop_id.clear();
        harness.set_size(vec2(1400.0, 48.0)).steps(3);
        assert_eq!(label_room(&harness, "Environment"), without);
    }

    /// The header shows the open project's environment, chosen there, which switches the project's values to it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_title_bar_shows_and_switches_the_environment() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", serde_json::json!({ "project": { "name": "Repo", "path": path } })).await;
        let id = shell_view::open_project(&app).unwrap().id;
        let envs = serde_json::json!([{ "name": "dev", "variables": {} }, { "name": "prod", "variables": {}, "protected": true }]);
        call("patch_project_data", serde_json::json!({ "id": id, "patch": { "set": { "_environments": envs, "_activeEnvironment": "dev" } }, "screen": "test" })).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let header = shell.clone();
        let mut harness = Harness::new(move |ui| header.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1200.0, 600.0)).step();
        harness.get(Role::ComboBox, "Environment");
        harness.click(Role::ComboBox, "Environment").steps(2);
        harness.click(Role::ListBoxOption, "prod").steps(2);
        tokio_free_wait(|| {
            harness.step();
            shell_view::project_value(&app, "_activeEnvironment").is_some_and(|(_, v)| v == "prod")
        });
        assert_eq!(shell_view::protected_environment(&app).as_deref(), Some("prod"));
        assert_eq!(crate::variables::env_color(&serde_json::json!({ "name": "Production" })), "danger");
        assert_eq!(crate::variables::env_color(&serde_json::json!({ "name": "staging" })), "warning");
        assert_eq!(crate::variables::env_color(&serde_json::json!({ "name": "dev" })), "info");
        assert_eq!(crate::variables::env_color(&serde_json::json!({ "name": "prod", "color": "success" })), "success");
    }

    fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().to_path_buf()),
            crate::host::TestHost::default(),
        );
        (app, dir)
    }

    /// The AI Guide is a tab of Tools (no longer in the header beside Search), and offers the guided actions
    /// of the screen shown: Setup's, Services', Parts', Triggers', Runbooks', Agents' and Logs', and none elsewhere.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_ai_guide_is_a_tools_tab_with_each_screens_actions() {
        let (app, dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let header = shell.clone();
        let mut harness = Harness::new(move |ui| header.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1400.0, 600.0)).steps(2);
        // Search is in the header; the AI Guide is no longer
        harness.get(Role::Button, "Search");
        assert!(harness.query(Role::Button, crate::ai_guide::BUTTON).is_none());
        // It's a Tools tab, which its keys open and close
        assert!(TOOLS.iter().any(|(id, name, _, panel)| *id == "ai-guide" && *name == crate::ai_chat::TAB && *panel == Some(Panel::AiGuide)));
        shell.borrow_mut().open_screen("ai-guide", None, None);
        assert_eq!(shell.borrow().panel, Some(Panel::AiGuide));
        let tools = shell.clone();
        let mut panel = Harness::new(move |ui| tools.borrow_mut().panel_ui(ui));
        panel.set_size(vec2(600.0, 900.0)).steps(2);
        panel.get(Role::MultilineTextInput, crate::ai_guide::ASK_HINT);
        assert!(shell.borrow().ai_guide.open);
        let ids = |route: &str| {
            shell.borrow_mut().go(route);
            shell.borrow().guide_actions().into_iter().map(|a| a.0).collect::<Vec<_>>()
        };
        assert_eq!(ids("/services"), vec![crate::ai_guide::SERVICES.id]);
        assert_eq!(ids("/parts"), vec![crate::ai_guide::PARTS.id]);
        assert_eq!(ids("/triggers"), vec![crate::ai_guide::TRIGGERS.id]);
        assert_eq!(ids("/agents"), vec![crate::ai_guide::AGENTS.id]);
        assert_eq!(ids("/logs"), vec![crate::ai_guide::LOGS.id]);
        assert_eq!(ids("/runbooks"), vec![crate::runbooks::GUIDE_DRAFT]);
        assert!(!ids("/setup").is_empty());
        assert!(ids("/files").is_empty() && ids("/").is_empty(), "a plain screen has none");
        // Every screen the AI Guide may link to is one of the app's
        for (route, _, _) in taskproxy::services::ai_guide::SCREENS {
            shell.borrow_mut().go(route);
            assert_ne!(shell.borrow().native_page, Some(NativePage::NotFound), "{route}");
        }
        shell.borrow_mut().set_panel(None);
        harness.step();
        assert!(!shell.borrow().ai_guide.open, "its tab closed");
        // Its help is with Settings', which covers the header's tools
        shell.borrow_mut().go("/");
        assert!(shell.borrow().help_of().is_some_and(|(_, parts)| parts.contains(&("AI", "d/help/ai.md"))));
        assert!(crate::assets::page("d/help/ai.md").is_some());
    }

    /// Parts is one of the project's screens, at its own route with its help.
    #[test]
    fn parts_is_a_projects_screen_at_its_own_route() {
        let (app, _dir) = app();
        assert!(PROJECT_LINKS.iter().any(|(name, path, _)| *name == "Parts" && *path == "/parts"));
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        shell.go("/parts");
        assert_eq!(shell.native_page, Some(NativePage::Parts));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Parts Help"));
    }

    /// Servers is one of the project's screens, at its own route with its help, and a link to log lines opens Logs.
    #[test]
    fn servers_is_a_projects_screen_and_a_log_link_opens_logs() {
        let (app, _dir) = app();
        assert!(PROJECT_LINKS.iter().any(|(name, path, _)| *name == "Servers" && *path == "/servers"));
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        shell.go("/servers");
        assert_eq!(shell.native_page, Some(NativePage::Servers));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Servers Help"));
        assert!(crate::assets::page("d/help/servers.md").is_some());
        assert!(PROJECT_LINKS.iter().any(|(name, path, _)| *name == "Databases" && *path == "/databases"));
        shell.go("/databases");
        assert_eq!(shell.native_page, Some(NativePage::Databases));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Databases Help"));
        assert!(crate::assets::page("d/help/databases.md").is_some());
        shell.go("/services");
        assert_eq!(shell.native_page, Some(NativePage::Services));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Services Help"));
        assert!(crate::assets::page("d/help/services.md").is_some());
        shell.go("/triggers");
        assert_eq!(shell.native_page, Some(NativePage::Triggers));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Triggers Help"));
        assert!(crate::assets::page("d/help/triggers.md").is_some());
        shell.go("/dependencies");
        assert_eq!(shell.native_page, Some(NativePage::Dependencies));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Dependencies Help"));
        assert!(crate::assets::page("d/help/dependencies.md").is_some());
        shell.go("/runbooks");
        assert_eq!(shell.native_page, Some(NativePage::Runbooks));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Runbooks Help"));
        assert!(crate::assets::page("d/help/runbooks.md").is_some());
        shell.go("/agents");
        assert_eq!(shell.native_page, Some(NativePage::Agents));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Agents Help"));
        assert!(crate::assets::page("d/help/agents.md").is_some());
        shell.go("/setup");
        assert_eq!(shell.native_page, Some(NativePage::Setup));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Setup Help"));
        assert!(crate::assets::page("d/help/setup.md").is_some());
        shell.go(&crate::logs::link_to("app", "ERROR x", 2));
        assert_eq!(shell.native_page, Some(NativePage::Logs));
        assert_eq!(shell.logs.finding, Some((String::from("ERROR x"), 2)));
    }

    /// Logs is one of the project's screens, at its own route with its help.
    #[test]
    fn logs_is_a_projects_screen_at_its_own_route() {
        let (app, _dir) = app();
        assert!(PROJECT_LINKS.iter().any(|(name, path, _)| *name == "Logs" && *path == "/logs"));
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        shell.go("/logs");
        assert_eq!(shell.native_page, Some(NativePage::Logs));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Logs Help"));
    }

    /// Git Across Repos is its own route, and a row's project opens on the page it asked for (its Git Controller, a
    /// plugin's New pull request), not its last page.
    #[tokio::test(flavor = "multi_thread")]
    async fn git_across_repos_opens_a_rows_project_on_the_page_it_asked_for() {
        let (app, dir) = app();
        let path = dir.path().join("lib");
        std::fs::create_dir_all(&path).unwrap();
        let path = path.to_string_lossy().replace('\\', "/");
        let mut shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        shell.go("/repos");
        assert_eq!(shell.native_page, Some(NativePage::Repos));
        assert_eq!(shell.help_of().map(|h| h.0), Some("Git Across Repos Help"));
        shell.open_in_project("Lib", &path, "/git-controller");
        wait_for("opened", || {
            shell.tick();
            shell.native_page == Some(NativePage::Git)
        })
        .await;
        assert_eq!(shell_view::open_project(&app).map(|p| p.path), Some(path.clone()));
        // Already open, it goes straight there
        shell.open_in_project("Lib", &path, "/plugin/github/new-pull");
        assert_eq!((shell.native_page, shell.page.path.as_str()), (Some(NativePage::Plugin), "/plugin/github/new-pull"));
    }

    /// A page's changes typed just before another project opens (not kept as a draft yet: typing hadn't paused) are
    /// kept in the project they were typed in, and show when it opens again (2026-12-10: the project opened first,
    /// and the draft sent for the project left was dropped).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_draft_typed_just_before_another_project_opens_is_kept_in_its_own() {
        let (app, dir) = app();
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        std::fs::create_dir_all(&two).unwrap();
        open(&app, &one).await;
        let first = shell_view::open_project(&app).unwrap().id;
        let mut shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        shell.pages.show_for_test(vec![String::from("Saved.")], vec![String::from("Typed just now.")]);
        let two = two.to_string_lossy().replace('\\', "/");
        shell.open_in_project("Two", &two, "/");
        wait_for("Two opened", || {
            shell.tick();
            shell_view::open_project(&app).is_some_and(|p| p.path == two)
        })
        .await;
        let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": one.to_string_lossy().replace('\\', "/") } })).unwrap();
        let reopened = taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        assert_eq!(reopened["id"].as_str(), Some(first.as_str()));
        let kept = reopened["data"]["_pageDrafts"]["p"]["segments"][0]["md"].as_str().unwrap_or_default().to_string();
        assert!(kept.contains("Typed just now."), "{}", reopened["data"]);
    }

    /// A run a trigger started on its own (a commit's) is what Terminals shows, wherever the window is, as any
    /// script's that starts is: only Run Now's was, and one a commit started had to be found by hand, 2026-12-10.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_a_trigger_started_on_its_own_is_shown_in_terminals() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().favorites_ui(ui));
        harness.step();
        assert_eq!(shell.borrow().terminals.pending_select, None);
        taskproxy::shell_view::testing::send_event(&app, "triggers-changed", serde_json::json!({ "started": { "terminal": "Trigger: Publish", "projectId": null } }));
        harness.step();
        assert_eq!(shell.borrow().terminals.pending_select, Some((None, String::from("Trigger: Publish"))));
        // (A favorite's, in the project it ran in)
        taskproxy::shell_view::testing::send_event(&app, "triggers-changed", serde_json::json!({ "started": { "terminal": "scripts/Serve.ps1", "projectId": "site" } }));
        harness.step();
        assert_eq!(shell.borrow().terminals.pending_select, Some((Some(String::from("site")), String::from("scripts/Serve.ps1"))));
    }

    #[test]
    fn clear_all_is_last_on_its_row_and_the_text_size_slider_shows_whole() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        shell.borrow_mut().alerts.push((String::from("Saved"), String::from("success")));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().alerts_ui(ui));
        harness.set_size(vec2(500.0, 300.0)).step();
        let clear = harness.get(Role::Button, "Clear All").rect;
        // (In view, and last on its row: nothing beside it)
        assert!(clear.max.x <= 500.5, "in view: {clear:?}");
        let row = |r: &Rect| r.max.y > clear.min.y && r.min.y < clear.max.y;
        let others: Vec<Rect> = [Role::Button, Role::Label].into_iter().flat_map(|role| harness.all(role)).filter(|n| n.label != "Clear All" && row(&n.rect) && n.rect.width() > 0.0).map(|n| n.rect).collect();
        assert!(others.iter().all(|r| r.max.x <= clear.min.x), "nothing beside it: {clear:?} {others:?}");
        let mut harness = Harness::new(move |ui| crate::look::accessibility_ui(ui, &app));
        harness.set_size(vec2(500.0, 300.0)).step();
        let slider = harness.all(Role::Slider).into_iter().find(|n| n.label == "Text size").expect("the slider").rect;
        assert!(slider.min.x >= 0.0 && slider.max.x <= 500.5, "in view: {slider:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_theme_and_accessibility_tools_open_from_tools_and_save_what_the_page_shares() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(
            app.clone(),
            std::sync::Arc::new(|| {}),
        )));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
        shell.borrow_mut().open_screen("accessibility", None, None);
        harness.step();
        harness.click(Role::CheckBox, "Reduce motion").step();
        shell.borrow_mut().open_screen("theme", None, None);
        assert_eq!(shell.borrow().panel, Some(Panel::Theme));
        harness.step();
        harness.click(Role::Tab, "Colors").step();
        harness.click(Role::ToggleButton, "Nocturne").step();
        wait_for("saved", || {
            let theme = taskproxy::shell_view::app_value(&app, "session-theme");
            let motion = taskproxy::shell_view::app_value(&app, "app-accessibility")["reduceMotion"].clone();
            theme == serde_json::json!("nocturne") && motion == serde_json::json!(true)
        })
        .await;
        // And the native areas draw with them
        harness.step();
        assert!(harness.ctx().theme.reduce_motion);
    }

    /// Each Tools tab fits the panel in a short window: every scroll area in it ends above the panel's controls, so
    /// all of what it holds can be scrolled to (2026-12-20: Variables' list ran under the controls, its scroll bar's end
    /// past the panel, and the rest couldn't be reached).
    #[tokio::test(flavor = "multi_thread")]
    async fn every_tools_tab_fits_a_short_panel() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        open_with(&app, &root, "[]").await;
        // (A project with variables enough to scroll)
        let names: Vec<String> = (0..30).map(|n| format!("name_{n}")).collect();
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let args = taskproxy::commands::Args::new(serde_json::json!({ "id": id, "patch": { "fields": { "variables": names } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", args).await.unwrap();
        assert_eq!(taskproxy::shell_view::project_variables(&app).unwrap().1.len(), 30);
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
        let (w, h) = (420.0, 360.0);
        harness.set_size(vec2(w, h));
        // (Its Project tab, whose list is the one that ran under)
        shell.borrow_mut().open_screen("variables", None, None);
        harness.steps(2);
        if let Some(tab) = harness.query(Role::RadioButton, "Project").or_else(|| harness.query(Role::Tab, "Project")) {
            harness.click_at(tab.rect.center()).steps(2);
        }
        for tool in ["variables", "terminals", "processes", "alerts", "ai-guide", "settings", "theme", "accessibility", "account", "plugins", "languages", "themes"] {
            shell.borrow_mut().open_screen(tool, None, None);
            harness.steps(3);
            // (The panel's own controls take its last 36 points)
            let bottom = h - 36.0 + 0.5;
            let over: Vec<String> = harness
                .tree()
                .iter()
                .filter(|n| n.role == Role::ScrollView && n.rect.height() > 0.0 && n.rect.max.y > bottom)
                .map(|n| format!("a scroll area ending at {} (of {bottom})", n.rect.max.y))
                .collect();
            assert!(over.is_empty(), "{tool}: {over:?}");
        }
    }

    #[test]
    fn the_pages_alerts_are_listed_newest_first_and_closed_one_or_all_at_once() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().alert("First".into(), "info".into());
        shell.borrow_mut().alert(String::new(), "info".into());
        shell.borrow_mut().alert("Second".into(), "danger".into());
        shell.borrow_mut().open_screen("alerts", None, None);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
        harness.step();
        assert_eq!(
            shell.borrow().alerts,
            vec![
                ("Second".into(), "danger".into()),
                ("First".into(), "info".into())
            ]
        );
        harness.click(Role::Button, "Close").step();
        assert_eq!(shell.borrow().alerts, vec![("First".into(), "info".into())]);
        harness.click(Role::Button, "Clear All").step();
        assert!(shell.borrow().alerts.is_empty());
        assert!(
            harness
                .query(Role::Label, "No alerts")
                .is_some()
        );
    }

    /// An alert offering a runbook opens it, and the panel closes.
    #[test]
    fn an_alerts_runbook_opens_from_it() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().alert("App: ERROR deadlock".into(), "warning".into());
        shell.borrow_mut().alert_actions.push(("App: ERROR deadlock".into(), "Open Runbook".into(), "/logs".into()));
        shell.borrow_mut().open_screen("alerts", None, None);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
        harness.step();
        harness.click(Role::Button, "Open Runbook").step();
        assert_eq!(shell.borrow().native_page, Some(NativePage::Logs));
        assert!(shell.borrow().panel.is_none());
    }

    /// A link that can't be opened in the browser says why where it was followed from: a doc page or Help keeps it to
    /// show there, the Feedback dialog in its alert (2026-12-09: the failure was dropped without a word).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_that_cannot_open_says_why_where_it_was() {
        let (app, _dir) = app();
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        shell.follow_link("https://", LinkFrom::Doc);
        wait_for("said", || {
            shell.take_link_failure();
            shell.link_note.is_some()
        })
        .await;
        assert_eq!(shell.link_note.as_ref().map(|(from, _)| *from), Some(LinkFrom::Doc));
        shell.feedback = Some((String::new(), None));
        shell.follow_link("https://", LinkFrom::Feedback);
        wait_for("said in the dialog", || {
            shell.take_link_failure();
            shell.feedback.as_ref().is_some_and(|(_, note)| note.is_some())
        })
        .await;
    }

    /// A doc link's failure is said on the doc page it was followed from, and dropped once another doc page shows
    /// (2026-12-09: it showed on every doc page until closed).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_doc_links_failure_shows_only_on_its_doc_page() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go("/about");
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| {
            drawn.borrow_mut().take_link_failure();
            drawn.borrow_mut().native_page_ui(ui);
        });
        harness.set_size(vec2(1000.0, 800.0)).step();
        shell.borrow_mut().follow_link("https://", LinkFrom::Doc);
        crate::ui::settled(&mut harness).await;
        assert!(shell.borrow().link_note.is_some(), "said on its page");
        harness.get(Role::Button, "Close");
        shell.borrow_mut().go("/privacy");
        crate::ui::settled(&mut harness).await;
        assert!(shell.borrow().link_note.is_none(), "not on another doc page");
        assert!(harness.query(Role::Button, "Close").is_none());
    }

    /// A tool shown, another, then the first again before the second's save landed is the one kept (the first's
    /// save was skipped as the project still had it, so the second's landed last). On one thread, so no save lands
    /// until the test waits.
    #[tokio::test]
    async fn the_last_tool_shown_is_kept_over_a_save_still_on_its_way() {
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        let landed = |app: &AppCtx| {
            let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let flag = done.clone();
            taskproxy::app::spawn_ordered(app.turns(), async move { flag.store(true, std::sync::atomic::Ordering::SeqCst) });
            move || done.load(std::sync::atomic::Ordering::SeqCst)
        };
        shell.keep_project_value(TOOL_KEY, serde_json::json!("alerts"));
        wait_for("kept", landed(&app)).await;
        assert_eq!(shell_view::project_value(&app, TOOL_KEY).map(|(_, v)| v), Some(serde_json::json!("alerts")));
        shell.keep_project_value(TOOL_KEY, serde_json::json!("theme"));
        shell.keep_project_value(TOOL_KEY, serde_json::json!("alerts"));
        wait_for("kept", landed(&app)).await;
        assert_eq!(shell_view::project_value(&app, TOOL_KEY).map(|(_, v)| v), Some(serde_json::json!("alerts")));
    }

    /// The Help bubble dragged in a window narrower or shorter than it stays put rather than ending the app (its
    /// place was clamped between the window's near edge and a far bound under it, which panics).
    #[test]
    fn the_help_bubble_dragged_in_a_window_narrower_than_it_stays_put() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go("/files");
        let drawn = shell.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().help_ui(ui));
        h.set_size(vec2(60.0, 30.0)).step();
        h.drag(Role::Button, "Help", vec2(-20.0, -10.0)).steps(2);
        assert!(!shell.borrow().help_open, "moved, not opened");
        assert!(shell.borrow().help_at.is_some_and(|at| at.x.is_finite() && at.y.is_finite()));
    }

    /// Waits on the test's runtime until `done` says so, failing after 60 s (the limit only ends a test that would hang).
    async fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !done() {
            assert!(std::time::Instant::now() < until, "never {what}");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    /// Waits on this thread until `done` says so, failing after 60 s (the limit only ends a test that would hang).
    #[track_caller]
    fn tokio_free_wait(mut done: impl FnMut() -> bool) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !done() {
            assert!(std::time::Instant::now() < until, "it never happened");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A link, a folder of five and a link after it.
    const FOLDERS: &str = r#"[{"name":"Start","icon":"page","url":"/start"},{"name":"Docs","icon":"folder","children":[{"name":"One","icon":"page","url":"/one"},{"name":"Two","icon":"page","url":"/two"},{"name":"Three","icon":"page","url":"/three"},{"name":"Four","icon":"page","url":"/four"},{"name":"A link with a name a good deal longer than the others have","icon":"page","url":"/five"}]},{"name":"Last","icon":"page","url":"/last"}]"#;

    /// Opens `path` as the app does, with one page and a folder of one.
    async fn open(app: &AppCtx, root: &std::path::Path) {
        open_with(app, root, r#"[{"name":"Start","icon":"page","url":"/start"},{"name":"Docs","icon":"folder","children":[{"name":"Install","icon":"page","url":"/install"}]}]"#).await;
    }

    async fn open_with(app: &AppCtx, root: &std::path::Path, nav: &str) {
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), nav)
        .unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let args = |value: serde_json::Value| taskproxy::commands::Args::new(value).unwrap();
        taskproxy::commands::from_window(
            app,
            "taskproxy",
            "get_project_data",
            args(serde_json::json!({ "project": { "name": "Repo", "path": path } })),
        )
        .await
        .unwrap();
    }

    fn nav(shell: Rc<RefCell<Shell>>) -> Harness<'static> {
        let mut h = Harness::new(move |ui| shell.borrow_mut().nav_ui(ui));
        h.set_size(vec2(NAV_W, 700.0));
        h
    }

    /// Beside Save, a button starts the screen saver chosen in Settings, its name in the tooltip, by asking the
    /// window to show it.
    #[test]
    fn the_header_starts_the_screen_saver_beside_save() {
        struct Heard(std::sync::Mutex<Vec<crate::ui::UiMessage>>);
        impl crate::ui::UiSender for Heard {
            fn send(&self, message: crate::ui::UiMessage) {
                self.0.lock().unwrap().push(message);
            }
        }
        let heard = std::sync::Arc::new(Heard(std::sync::Mutex::new(Vec::new())));
        crate::screen_saver::attach_here(heard.clone());
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let header = shell.clone();
        let mut harness = Harness::new(move |ui| header.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1400.0, 600.0)).step();
        let (save, saver) = (harness.get(Role::Button, "Save").rect, harness.get(Role::Button, SAVER_BUTTON).rect);
        // (After Save on its row, nothing between them)
        let row = save.max.y > saver.min.y && save.min.y < saver.max.y;
        assert!(row && saver.min.x >= save.max.x, "after Save: {save:?} {saver:?}");
        let between = harness.all(Role::Button).into_iter().filter(|n| n.rect.min.x >= save.max.x && n.rect.max.x <= saver.min.x && n.rect.width() > 0.0).count();
        assert_eq!(between, 0, "beside Save: {save:?} {saver:?}");
        harness.click(Role::Button, SAVER_BUTTON).step();
        assert!(heard.0.lock().unwrap().iter().any(|m| matches!(m, crate::ui::UiMessage::ScreenSaver(true))));
    }

    /// A folder opened in the nav stays open when the project is opened again (2026-12-08: the Jira plugin's folder
    /// closed every time): kept with the project, and read by a new window.
    #[tokio::test(flavor = "multi_thread")]
    async fn nav_folders_stay_as_left_when_the_project_opens_again() {
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut first = nav(shell.clone());
        first.steps(2);
        assert!(first.query(Role::ToggleButton, "Install").is_none(), "closed at first");
        first.click(Role::Button, "Docs").step();
        first.get(Role::ToggleButton, "Install");
        wait_for("kept", || shell_view::project_value(&app, NAV_OPEN_KEY).is_some_and(|(_, v)| v == serde_json::json!(["/Docs"]))).await;
        // A new window of the app (as after a restart) opens it as left
        let again = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut second = nav(again.clone());
        second.steps(2);
        second.get(Role::ToggleButton, "Install");
        // Closed, it's kept closed
        second.click(Role::Button, "Docs").step();
        wait_for("kept closed", || shell_view::project_value(&app, NAV_OPEN_KEY).is_some_and(|(_, v)| v == serde_json::json!([]))).await;
    }

    /// Whether two places are one, but for how sums of points round.
    fn same_place(a: Rect, b: Rect) -> bool {
        let near = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 0.01 && (a.y - b.y).abs() < 0.01;
        near(a.min, b.min) && near(a.max, b.max)
    }

    /// Every screen's alert stays with the project it was said in: none shows in the next project's screen, and the
    /// Alerts tool lists each project's own, the first project's back once it opens again (2026-12-20: a file's
    /// deleted alert showed in the next project's Files, and every screen but Git, VPN, Tests and Pages kept theirs).
    #[tokio::test(flavor = "multi_thread")]
    async fn alerts_stay_with_the_project_they_were_said_in() {
        let (app, dir) = app();
        let (first, second) = (dir.path().join("first"), dir.path().join("second"));
        let open_at = |root: std::path::PathBuf, name: &'static str| {
            let app = app.clone();
            async move {
                std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
                std::fs::write(root.join(".taskproxy/Navigation.json"), "[]").unwrap();
                let path = root.to_string_lossy().replace('\\', "/");
                let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": name, "path": path } })).unwrap();
                taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
            }
        };
        open_at(first.clone(), "First").await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let size = vec2(1400.0, 900.0);
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size);
        const ROUTES: [&str; 13] = ["/logs", "/parts", "/tasks", "/servers", "/databases", "/setup", "/services", "/triggers", "/dependencies", "/runbooks", "/agents", "/nav-manager", "/files"];
        // Each screen drawn in the first project, then given an alert
        for route in ROUTES {
            shell.borrow_mut().go(route);
            window.steps(2);
        }
        shell.borrow_mut().open_screen("variables", None, None);
        window.steps(2);
        shell.borrow_mut().open_screen("terminals", None, None);
        window.steps(2);
        let said = || (String::from("Said in the first project."), "success");
        {
            let mut s = shell.borrow_mut();
            (s.logs.note, s.parts.note, s.tasks.note, s.servers.note) = (Some(said()), Some(said()), Some(said()), Some(said()));
            (s.databases.note, s.setup.note, s.services.note, s.triggers.note) = (Some(said()), Some(said()), Some(said()), Some(said()));
            (s.dependencies.note, s.runbooks.note, s.agents.note) = (Some(said()), Some(said()), Some(said()));
            (s.parts.guide.note, s.agents.guide.note, s.logs.guide.note, s.services.guide.note, s.triggers.guide.note) = (Some(said()), Some(said()), Some(said()), Some(said()), Some(said()));
            s.nav_manager.say(said());
            s.variables.note = Some((said().0, fabric_ui::Variant::Success));
            s.favorites.note = Some((said().0, fabric_ui::Variant::Success));
            s.terminals.problem = Some(said().0);
            s.files.note = Some(said().0);
            s.alert(String::from("The first project's alert."), String::from("info"));
        }
        window.step();
        // The second project opens, and each screen is drawn in it
        open_at(second, "Second").await;
        window.steps(2);
        assert!(shell.borrow().alerts.is_empty(), "the Alerts tool lists the second project's: {:?}", shell.borrow().alerts);
        shell.borrow_mut().open_screen("variables", None, None);
        window.steps(2);
        shell.borrow_mut().open_screen("terminals", None, None);
        window.steps(2);
        for route in ROUTES {
            shell.borrow_mut().go(route);
            window.steps(2);
        }
        assert!(window.tree().find_label("Said in the first project.").is_none(), "{}", window.tree().dump());
        {
            let s = shell.borrow();
            let left = [
                ("Logs", s.logs.note.is_some()), ("Parts", s.parts.note.is_some()), ("Tasks", s.tasks.note.is_some()),
                ("Servers", s.servers.note.is_some()), ("Databases", s.databases.note.is_some()), ("Setup", s.setup.note.is_some()),
                ("Services", s.services.note.is_some()), ("Triggers", s.triggers.note.is_some()), ("Dependencies", s.dependencies.note.is_some()),
                ("Runbooks", s.runbooks.note.is_some()), ("Agents", s.agents.note.is_some()), ("Nav Manager", s.nav_manager.said().is_some()),
                ("Parts' guide", s.parts.guide.note.is_some()), ("Agents' guide", s.agents.guide.note.is_some()), ("Logs' guide", s.logs.guide.note.is_some()),
                ("Services' guide", s.services.guide.note.is_some()), ("Triggers' guide", s.triggers.guide.note.is_some()),
                ("Variables", s.variables.note.is_some()), ("Favorites", s.favorites.note.is_some()), ("Terminals", s.terminals.problem.is_some()),
                ("Files", s.files.note.is_some()),
            ];
            let kept: Vec<&str> = left.iter().filter(|(_, kept)| *kept).map(|(name, _)| *name).collect();
            assert!(kept.is_empty(), "kept the first project's alert: {kept:?}");
        }
        // The first project again: its alerts are back in the Alerts tool
        open_at(first, "First").await;
        window.steps(2);
        assert_eq!(shell.borrow().alerts, vec![(String::from("The first project's alert."), String::from("info"))]);
    }

    /// The start menu opened in a window 1000 by `height`, with the project `nav` describes.
    async fn start_menu(nav: &str, height: f32) -> (Harness<'static>, Rc<RefCell<Shell>>, tempfile::TempDir) {
        let (app, dir) = app();
        open_with(&app, dir.path(), nav).await;
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let size = vec2(1000.0, height);
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).step();
        window.click(Role::Button, "Close navigation").steps(2);
        window.click(Role::Button, "Open the start menu").steps(30);
        (window, shell, dir)
    }

    /// A project another window just opened, before it's kept as the current one, isn't taken for one being closed; one
    /// kept and then let go of is closed (2027-01-01: this computer's window could close what a phone opened).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_another_window_is_opening_isnt_closed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_app_data", serde_json::json!({})).await;
        let mut shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        shell.tick();
        call("get_project_data", serde_json::json!({ "project": { "name": "Repo", "path": path } })).await;
        shell.tick();
        assert!(!shell.closing);
        call("patch_app_data", serde_json::json!({ "patch": { "set": { "app-current-project": { "display": "Repo", "value": path } } }, "screen": "test" })).await;
        shell.tick();
        assert!(!shell.closing);
        call("patch_app_data", serde_json::json!({ "patch": { "remove": ["app-current-project"] }, "screen": "test" })).await;
        shell.tick();
        assert!(shell.closing);
    }

    /// Opening and closing a folder in the start menu moves what's above it smoothly, over 300 ms, and nothing below
    /// it: the menu's bottom stays on the favorites bar in every frame (2026-12-14: it was placed by its height a frame
    /// before, so it jumped off the bar and back each time).
    #[tokio::test]
    async fn a_folder_opens_and_closes_smoothly_with_the_start_menus_bottom_in_place() {
        let (mut window, _shell, _dir) = start_menu(FOLDERS, 900.0).await;
        let top = |w: &Harness<'static>| w.get(Role::Button, "Close menu").rect.min.y;
        let below = |w: &Harness<'static>| [w.get(Role::ToggleButton, "Last").rect, w.get(Role::Button, "Agents").rect, w.get(Role::Button, "Close the start menu").rect];
        let (closed, still) = (top(&window), below(&window));
        let popup = |w: &mut Harness<'static>| w.ctx().popup_rects().to_vec();
        let popups = popup(&mut window);
        for opening in [true, false] {
            window.click(Role::Button, "Docs");
            let mut tops = vec![top(&window)];
            for frame in 0..24 {
                window.step();
                assert!(below(&window).iter().zip(&still).all(|(now, was)| same_place(*now, *was)), "frame {frame}, opening {opening}: {:?} {still:?}", below(&window));
                assert_eq!(popup(&mut window), popups, "its popup is never moved or sized: frame {frame}, opening {opening}");
                // The links stay one after another: the folder right under the one before it
                let (start, docs) = (window.get(Role::ToggleButton, "Start").rect, window.get(Role::Button, "Docs").rect);
                assert!((docs.min.y - start.max.y).abs() < 8.0, "{start:?} {docs:?}");
                tops.push(top(&window));
            }
            let moves: Vec<f32> = tops.windows(2).map(|t| if opening { t[0] - t[1] } else { t[1] - t[0] }).collect();
            let moved: f32 = moves.iter().sum();
            assert!(moves.iter().all(|m| *m >= 0.0 && *m < moved / 4.0), "a little each frame, one way: {moves:?}");
            let frames = moves.iter().rposition(|m| *m > 0.0).unwrap() + 1;
            assert!((15..=20).contains(&frames), "over about 300 ms (18 frames): {frames} {moves:?}");
            assert_eq!(top(&window) == closed, !opening);
            assert_eq!(window.query(Role::ToggleButton, "Two").is_some(), opening);
        }
    }

    /// With more links than there's room for, scrolled to the end, a folder closing leaves the links after it in place
    /// in every frame.
    #[tokio::test]
    async fn a_folder_closing_in_a_scrolled_start_menu_leaves_the_links_after_it_in_place() {
        let (mut window, shell, _dir) = start_menu(FOLDERS, 450.0).await;
        window.click(Role::Button, "Docs").steps(24);
        // (Opened again, it's scrolled to its end)
        shell.borrow_mut().nav_scrolled_for = None;
        window.steps(3);
        let last = |w: &Harness<'static>| w.get(Role::ToggleButton, "Last").rect;
        let still = last(&window);
        let header = window.get(Role::Button, "Close menu").rect;
        assert!(window.get(Role::ToggleButton, "Start").rect.min.y < header.max.y, "scrolled: its first link is out of sight");
        window.click(Role::Button, "Docs");
        for frame in 0..24 {
            window.step();
            assert!(same_place(last(&window), still), "frame {frame}: {:?} {still:?}", last(&window));
        }
        assert!(window.query(Role::ToggleButton, "Two").is_none());
    }

    /// A folder's opening counts only the time it was drawn in, and turns back from where it got to.
    #[test]
    fn a_nav_fold_goes_from_rest_by_a_frame_and_ends_where_its_going() {
        let mut fold = NavFold { at: 0.0, time: 0.0, height: 100.0 };
        fold.step(true, 60.0);
        assert!(fold.at > 0.0 && fold.at < 0.1, "a minute idle isn't counted: {}", fold.at);
        fold.step(true, 60.15);
        let part = fold.shown();
        assert!(part > 0.0 && part < 100.0);
        // Turned back partway, it goes on from where it was; a clock gone back moves it by nothing
        fold.step(false, 60.15);
        assert_eq!(fold.shown(), part);
        fold.step(false, 10.0);
        assert_eq!(fold.shown(), part);
        for frame in 1..40 {
            fold.step(false, 10.0 + f64::from(frame) / 60.0);
        }
        assert_eq!((fold.at, fold.shown()), (0.0, 0.0));
    }

    /// The keys for everywhere work in each of the window's areas, each drawn on its own as GTK's are, with focus only
    /// there.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_keys_for_everywhere_work_in_every_area_of_the_window() {
        use fabric_ui::{Key, Modifiers};
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().set_panel(Some(Panel::Variables));
        type Draw = fn(&mut Shell, &mut Ui);
        let areas: [(&str, Draw); 4] = [("nav", Shell::nav_ui), ("page", Shell::native_page_ui), ("Tools", Shell::panel_ui), ("bar", Shell::favorites_ui)];
        for (name, draw) in areas {
            let drawn = shell.clone();
            let mut area = Harness::new(move |ui| draw(&mut drawn.borrow_mut(), ui));
            area.set_size(vec2(900.0, 700.0)).steps(2);
            let keys = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };
            assert!(!shell.borrow().search.open);
            area.shortcut(keys, Key::F).step();
            assert!(shell.borrow().search.open, "Search opens from the {name}");
            area.shortcut(keys, Key::F).step();
            assert!(!shell.borrow().search.open, "and closes from the {name}");
            area.shortcut(keys, Key::I).step();
            assert_eq!(shell.borrow().panel, Some(Panel::AiGuide), "the AI Guide opens from the {name}");
            shell.borrow_mut().set_panel(Some(Panel::Variables));
        }
    }

    /// Search's keys turn on All Pages and All Files where they're off, what else is chosen kept; the header's button
    /// opens it as it was left.
    #[tokio::test(flavor = "multi_thread")]
    async fn searchs_keys_turn_on_all_pages_and_all_files() {
        use fabric_ui::{Key, Modifiers};
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        h.set_size(vec2(900.0, 700.0)).steps(2);
        let on = |h: &Harness, name: &str| h.get(Role::ToggleButton, name).selected == Some(true);
        let keys = Modifiers { ctrl: true, command: true, shift: true, ..Modifiers::NONE };
        shell.borrow_mut().search.toggle(None, &[]);
        h.step();
        h.pass_time(1.0).steps(2);
        assert!(on(&h, "All Pages") && on(&h, "All Files"), "both on from the start");
        for name in ["All Pages", "All Files", "Pending Changes"] {
            h.click(Role::ToggleButton, name).step();
        }
        shell.borrow_mut().search.toggle(None, &[]);
        h.steps(2);
        shell.borrow_mut().search.toggle(None, &[]);
        h.step();
        h.pass_time(1.0).steps(2);
        assert!(!on(&h, "All Pages") && !on(&h, "All Files"), "as left, from its button");
        h.shortcut(keys, Key::F).step();
        assert!(!shell.borrow().search.open, "the keys close it, open");
        h.shortcut(keys, Key::F).step();
        h.pass_time(1.0).steps(2);
        assert!(on(&h, "All Pages") && on(&h, "All Files") && on(&h, "Pending Changes"), "{}", h.tree().dump());
    }

    #[test]
    fn with_no_project_open_the_nav_has_the_dashboard_and_no_projects_screens() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(
            app.clone(),
            std::sync::Arc::new(|| {}),
        )));
        let mut nav = nav(shell.clone());
        nav.step();
        nav.get(Role::Button, "First Project");
        nav.get(Role::Button, "Task Proxy");
        assert!(nav.query(Role::Button, "Git Controller").is_none());
    }

    /// The folders holding the page shown open as it shows, as Web UI's nav does, and a folder closed after stays
    /// closed while the page stays.
    #[tokio::test]
    async fn the_folders_holding_the_page_shown_open_with_it() {
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut nav = nav(shell.clone());
        nav.step();
        assert!(nav.query(Role::ToggleButton, "Install").is_none());
        shell.borrow_mut().go("/install");
        nav.step();
        nav.step();
        assert_eq!(nav.get(Role::Button, "Docs").expanded, Some(true));
        assert!(nav.query(Role::ToggleButton, "Install").is_some());
        nav.click(Role::Button, "Docs").steps(24);
        assert!(nav.query(Role::ToggleButton, "Install").is_none(), "closed again by the user");
    }

    /// The nav's links, folders and project picker show whole inside it, none cut off at either edge.
    #[tokio::test]
    async fn the_navs_links_and_project_picker_show_whole_inside_it() {
        let (app, dir) = app();
        open(&app, dir.path()).await;
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &dir.path().to_string_lossy().replace('\\', "/"));
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut nav = nav(shell.clone());
        nav.step();
        nav.step();
        let shown = [nav.get(Role::ComboBox, "Project"), nav.get(Role::ToggleButton, "Start"), nav.get(Role::Button, "Docs")];
        for node in shown {
            assert!(node.rect.max.x <= NAV_W, "{} reaches {} of {NAV_W}", node.label, node.rect.max.x);
            assert!(node.rect.min.x >= 0.0, "{} starts at {}", node.label, node.rect.min.x);
        }
    }

    /// Every one of the project's screens shows at the bottom of the nav, in as many rows as its width needs, inside
    /// the nav and above its controls (2026-12-08: one row fitted five, and Agents, Tasks and the other ten were cut
    /// off).
    #[tokio::test]
    async fn every_projects_screen_shows_at_the_bottom_of_the_nav() {
        // Across a wide nav they all sit beside the logo; across a narrow one the rest go above it
        let wide = bottom_layout(2000.0, 16);
        assert!(wide.buttons.iter().all(|b| b.y == wide.logo.y && b.x > wide.logo.x), "{wide:?}");
        let narrow = bottom_layout(300.0, 16);
        assert_eq!(narrow.buttons.len(), 16);
        let beside: Vec<_> = narrow.buttons.iter().filter(|b| b.y >= narrow.logo.y).collect();
        assert!(!beside.is_empty() && beside.iter().all(|b| b.x >= narrow.logo.x + LOGO_SIDE), "beside the logo, to its right: {narrow:?}");
        assert!(narrow.buttons.iter().any(|b| b.y < narrow.logo.y), "the rest above it");
        assert!(narrow.buttons.iter().all(|b| b.x + LINK_CELL <= 300.0 && b.y + LINK_CELL <= narrow.height), "{narrow:?}");
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut nav = nav(shell.clone());
        nav.step();
        nav.step();
        let close = nav.get(Role::Button, "Close navigation").rect;
        for (name, _, _) in PROJECT_LINKS {
            let link = nav.get(Role::Button, name).rect;
            assert!(link.min.x >= 0.0 && link.max.x <= NAV_W, "{name} is across the nav: {link:?}");
            assert!(link.max.y <= close.min.y, "{name} is above the nav's controls: {link:?}");
        }
        let logo = nav.get(Role::Button, "Task Proxy").rect;
        let home_name = shell.borrow().home.nav_name();
        let settings = nav.get(Role::Button, home_name).rect;
        assert!(logo.max.y <= close.min.y && settings.max.y <= logo.max.y, "the logo at the bottom, Settings with the screens");
        nav.click(Role::Button, "Agents").step();
        assert_eq!(shell.borrow().native_page, Some(NativePage::Agents));
        nav.click(Role::Button, home_name).step();
        assert!(shell.borrow().page.path == "/" && matches!(shell.borrow().native_page, None | Some(NativePage::Home)));
    }

    /// Each of the project's screens has an icon of its own, drawn in the same square look, and bundled with the
    /// app (2026-12-09: Setup and Runbooks shared one, Parts and Dependencies another, and some were circles).
    #[tokio::test]
    async fn each_screen_in_the_nav_has_an_icon_of_its_own_in_one_look() {
        let (app, _dir) = app();
        let mut seen = std::collections::HashSet::new();
        for (name, _, spec) in PROJECT_LINKS {
            let (icon, flags) = spec.split_once('|').unwrap();
            assert!(seen.insert(icon), "{name} shares the {icon} icon");
            assert!(flags.starts_with("fill|bordered|theme:") && flags.ends_with("|backing"), "{name} is drawn as the others are: {spec}");
            assert!(taskproxy::services::web_icons::icon_definition(&app, icon).await.is_ok(), "{name}'s {icon} is bundled");
        }
    }

    /// A nav link's menu asks to make a page after it, rename it, or delete it; a folder's to make a page in it or
    /// rename it.
    #[tokio::test]
    async fn the_navs_menus_ask_to_make_rename_and_delete_pages() {
        use crate::page_manage::{Ask, Target};
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut nav = nav(shell.clone());
        nav.step();
        nav.step();
        let choose = |nav: &mut Harness, role: Role, on: &str, item: &str| {
            nav.right_click(role, on).step();
            nav.click(Role::MenuItem, item).step();
            shell.borrow_mut().page_manage.ask.take()
        };
        assert_eq!(choose(&mut nav, Role::ToggleButton, "Start", "New Page After"), Some(Ask::New { name: String::new(), after: Some(vec![0]), into: None }));
        assert_eq!(choose(&mut nav, Role::ToggleButton, "Start", "Rename Page"), Some(Ask::Rename { target: Target::Page(String::from("/start")), name: String::from("Start") }));
        assert_eq!(choose(&mut nav, Role::ToggleButton, "Start", "Delete Page"), Some(Ask::Delete { url: String::from("/start"), name: String::from("Start") }));
        assert_eq!(choose(&mut nav, Role::Button, "Docs", "New Page in Folder"), Some(Ask::New { name: String::new(), after: None, into: Some(vec![1]) }));
        assert_eq!(choose(&mut nav, Role::Button, "Docs", "Rename Folder"), Some(Ask::Rename { target: Target::Folder(vec![1]), name: String::from("Docs") }));
        assert!(nav.query(Role::Button, "New Page").is_none(), "no button of its own: the Page menu, these menus and the Navigation Manager make pages");
    }

    /// The nav is as wide as its content, as Web UI's: a long link's whole name shows (not cut off), short ones leave
    /// it at its narrowest, and the window keeps it to two thirds of its width.
    #[tokio::test]
    async fn the_nav_widens_to_its_longest_link_within_its_limits() {
        let (app, dir) = app();
        let long = "Hybrid Window Spike and the plan that came after it";
        let nav_json = format!(r#"[{{"name":"{long}","icon":"page","url":"/long"}},{{"name":"Dev","icon":"page","url":"/dev"}}]"#);
        let root = dir.path().join("wide");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), nav_json).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Wide", "path": path } })).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut h = nav(shell.clone());
        for _ in 0..3 {
            h.step();
        }
        let wide = shell.borrow().nav_w;
        assert!(wide > NAV_W, "widened past its narrowest to {wide}");
        // (Drawn as wide as it asks)
        h.set_size(vec2(wide, 700.0));
        h.step();
        let link = h.get(Role::ToggleButton, long);
        assert!(link.rect.max.x <= wide, "inside it");
        // (A tooltip is its widget's description)
        assert_eq!(link.description, None, "its whole name shows, so no tooltip spells it out");
        let l = layout_docked(vec2(900.0, 700.0), Some(wide.max(800.0)), None, false, false, true, true);
        // (The page keeps its place beside it, in the window)
        let (nav, page) = (l.nav.unwrap(), l.page);
        assert!(nav.max.x <= page.min.x && page.min.x < page.max.x && page.max.x <= 900.0, "{nav:?} {page:?}");
    }

    /// With only short links, the nav is at its narrowest: half again Web UI's 24 characters, room for a project's
    /// name such as "Task Proxy App" in the picker beside its marks.
    #[tokio::test]
    async fn the_nav_is_never_narrower_than_36_characters() {
        let (app, dir) = app();
        std::fs::create_dir_all(dir.path().join(".taskproxy")).unwrap();
        std::fs::write(dir.path().join(".taskproxy/Navigation.json"), r#"[{"name":"Dev","icon":"page","url":"/dev"}]"#).unwrap();
        let path = dir.path().to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Task Proxy App", "path": path } })).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut h = nav(shell.clone());
        for _ in 0..3 {
            h.step();
        }
        let wide = shell.borrow().nav_w;
        assert!(wide >= 330.0, "{wide}");
    }

    /// Two folders of one name in different places open and close apart (they were remembered by name, so opening
    /// one opened the other).
    #[tokio::test]
    async fn folders_of_one_name_in_two_places_open_apart() {
        let (app, dir) = app();
        std::fs::create_dir_all(dir.path().join(".taskproxy")).unwrap();
        std::fs::write(
            dir.path().join(".taskproxy/Navigation.json"),
            r#"[{"name":"Team","icon":"folder","children":[{"name":"Guides","icon":"folder","children":[{"name":"Team guide","icon":"page","url":"/team-guide"}]}]},{"name":"Ops","icon":"folder","children":[{"name":"Guides","icon":"folder","children":[{"name":"Ops guide","icon":"page","url":"/ops-guide"}]}]}]"#,
        )
        .unwrap();
        let path = dir.path().to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let mut nav = nav(shell.clone());
        nav.step();
        nav.click(Role::Button, "Team").steps(24);
        nav.click(Role::Button, "Ops").steps(24);
        let guides = nav.all(Role::Button).into_iter().filter(|b| b.label == "Guides").collect::<Vec<_>>();
        assert_eq!(guides.len(), 2);
        nav.click_at(guides[0].rect.center()).steps(24);
        assert!(nav.query(Role::ToggleButton, "Team guide").is_some());
        assert!(nav.query(Role::ToggleButton, "Ops guide").is_none(), "the other Guides stays closed");
    }

    #[tokio::test]
    async fn the_open_projects_pages_and_screens_go_to_their_page() {
        let (app, dir) = app();
        open(&app, dir.path()).await;
        let shell = Rc::new(RefCell::new(Shell::new(
            app.clone(),
            std::sync::Arc::new(|| {}),
        )));
        let mut nav = nav(shell.clone());
        nav.step();
        nav.click(Role::ToggleButton, "Start").step();
        // (Install is in a folder, closed until it's opened)
        assert!(nav.query(Role::ToggleButton, "Install").is_none());
        nav.click(Role::Button, "Docs").steps(24);
        nav.click(Role::ToggleButton, "Install").step();
        // (Routes the app has no page for say so)
        assert_eq!((shell.borrow().native_page, shell.borrow().page.path.as_str()), (Some(NativePage::NotFound), "/install"));
        nav.click(Role::Button, "Git Controller").step();
        assert_eq!(shell.borrow().native_page, Some(NativePage::Git));
        nav.click(Role::Button, "Files").step();
        assert_eq!(shell.borrow().native_page, Some(NativePage::Files));
        nav.click(Role::ToggleButton, "Start").step();
        assert_eq!((shell.borrow().native_page, shell.borrow().page.path.as_str()), (Some(NativePage::NotFound), "/start"));
    }

    /// Every page's content shows inside the page: a screen's heading and its buttons are never cut off at its edges
    /// (2026-12-08: Setup's Add Requirement sat on the right edge). How far in they sit is how it looks, not checked.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pages_content_shows_inside_the_page() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go("/setup");
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.set_size(vec2(1200.0, 700.0)).steps(4);
        let all: Vec<Rect> = harness.all(Role::Button).iter().chain(harness.all(Role::Heading).iter()).map(|n| n.rect).filter(|r| r.width() > 0.0).collect();
        assert!(!all.is_empty());
        assert!(all.iter().all(|r| r.min.x >= 0.0 && r.max.x <= 1200.0 && r.min.y >= 0.0), "in view: {all:?}");
    }

    /// Every page can be scrolled to its end in a window too short for it: drawn in the shell's page scroll area, or in
    /// its own when it fills its pane and scrolls itself, with nothing left past the pane's bottom out of reach. Every
    /// page is checked, a page added later included (`NativePage::ALL`), so one that can't be scrolled fails here
    /// rather than being found by hand, one at a time (Erik, 2026-12-11).
    #[tokio::test(flavor = "multi_thread")]
    async fn every_page_can_be_scrolled_to_its_end_in_a_short_window() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        const H: f32 = 220.0;
        harness.set_size(vec2(1000.0, H)).step();
        assert!(!NativePage::ALL.is_empty());
        for page in NativePage::ALL.iter().copied() {
            // (The screens at their own routes; the rest at one of theirs)
            let route = match page {
                NativePage::Page => String::from("/3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e47"),
                NativePage::Home => String::from("/"),
                NativePage::Doc => String::from("/about"),
                NativePage::Plugin => String::from("/plugin/sample/main"),
                NativePage::Peer => String::from("/computer/desk-1"),
                NativePage::NotFound => String::from("/no-such-page"),
                screen => screen.path().to_string(),
            };
            shell.borrow_mut().go(&route);
            assert_eq!(shell.borrow().native_page, Some(page), "{route} opens {page:?}");
            crate::ui::settle(&mut harness);
            let tree = harness.tree();
            assert!(!tree.all(Role::ScrollView).is_empty(), "{page:?} scrolls: {}", tree.dump());
            // (Past the window's bottom is only what's in a scroll area, which brings it into sight)
            let views: Vec<fabric_ui::Id> = tree.all(Role::ScrollView).iter().map(|v| v.id).collect();
            let cut_off: Vec<String> = tree
                .iter()
                .filter(|n| n.rect.min.y >= H && n.role != Role::ScrollView && !views.iter().any(|v| tree.is_within(n.id, *v)))
                .map(|n| format!("{:?} {:?}", n.role, n.label))
                .collect();
            assert!(cut_off.is_empty(), "{page:?}'s {cut_off:?} can't be scrolled to: {}", tree.dump());
        }
    }

    /// A page scrolling its own body under its header fits the window it's in, so the shell's scroll area round it has
    /// nothing to scroll and shows no second scrollbar beside the page's own (2026-12-11, pages showed two).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_scrolling_its_own_body_shows_no_second_scrollbar() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        const H: f32 = 700.0;
        // (The nav not docked open: the favorites bar's logo stands over the page's bottom corner)
        shell.borrow_mut().nav_open = false;
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.set_size(vec2(1000.0, H)).step();
        let mut wrong = Vec::new();
        for page in NativePage::ALL.iter().copied().filter(|p| !p.scrolls_itself()) {
            let route = match page {
                NativePage::Page => String::from("/3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e47"),
                NativePage::Home => String::from("/"),
                NativePage::Doc => String::from("/about"),
                NativePage::Plugin => String::from("/plugin/sample/main"),
                NativePage::Peer => String::from("/computer/desk-1"),
                NativePage::NotFound => String::from("/no-such-page"),
                screen => screen.path().to_string(),
            };
            shell.borrow_mut().go(&route);
            crate::ui::settle(&mut harness);
            let tree = harness.tree();
            let views: Vec<fabric_ui::Id> = tree.all(Role::ScrollView).iter().map(|v| v.id).collect();
            // (The shell's own area holds the others: only what's in an area inside it may reach past the window)
            let Some(&outer) = views.iter().find(|v| !views.iter().any(|o| o != *v && tree.is_within(**v, *o))) else { continue };
            let inner: Vec<fabric_ui::Id> = views.iter().copied().filter(|v| *v != outer).collect();
            if inner.is_empty() {
                continue;
            }
            let past: Vec<String> = tree
                .iter()
                .filter(|n| n.rect.max.y > H + 0.5 && n.role != Role::ScrollView && !inner.iter().any(|v| tree.is_within(n.id, *v)))
                .map(|n| format!("{:?} {:?} {:?}", n.role, n.label, n.rect))
                .collect();
            if !past.is_empty() {
                wrong.push(format!("{page:?}: {past:?}"));
                continue;
            }
            // (Nor a few points past it, which no part shows but the shell's bar does: the wheel over the page's top,
            // outside its own area, moves nothing)
            let Some(top) = tree.iter().filter(|n| n.role != Role::ScrollView && !n.label.is_empty() && n.rect.min.y >= 0.0 && !inner.iter().any(|v| tree.is_within(n.id, *v))).min_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y)).map(|n| (n.role, n.label.clone(), n.rect)) else { continue };
            harness.scroll_at(vec2(top.2.center().x, top.2.center().y), vec2(0.0, -2000.0));
            crate::ui::settle(&mut harness);
            let moved = harness.tree().iter().find(|n| n.role == top.0 && n.label == top.1).map(|n| n.rect);
            if moved.is_some_and(|r| (r.min.y - top.2.min.y).abs() > 0.5) {
                wrong.push(format!("{page:?}: its top, {:?} {:?}, scrolls in the shell's area from {} to {:?}", top.0, top.1, top.2.min.y, moved.map(|r| r.min.y)));
            }
        }
        assert!(wrong.is_empty(), "these pages reach past the window outside their own scroll areas, so the shell scrolls them too: {wrong:#?}");
    }

    /// In a short window the Theme and Accessibility tools scroll, so what's at their end can be reached.
    #[test]
    fn the_theme_and_accessibility_tools_scroll_to_their_end() {
        let (app, _dir) = app();
        for panel in [Panel::Theme, Panel::Accessibility] {
            let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
            shell.borrow_mut().set_panel(Some(panel));
            let drawn = shell.clone();
            let mut harness = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
            let size = vec2(PANEL_W, 400.0);
            harness.set_size(size).steps(2);
            // (The foot's Close Tools stays at the bottom, below what scrolls)
            let foot = harness.get(Role::Button, "Close Tools").rect;
            let last = |h: &Harness| {
                let buttons = h.tree().nodes().iter().filter(|n| n.clickable || n.focusable).filter(|n| n.rect.min.y > 100.0 && !["Close Tools", "Dock Tools", "Undock Tools", "Set Tools to left"].contains(&n.label.as_str()));
                buttons.max_by(|a, b| a.rect.max.y.total_cmp(&b.rect.max.y)).cloned().unwrap()
            };
            let before = last(&harness);
            assert!(before.rect.max.y > foot.min.y, "{panel:?}: more than fits: {before:?}");
            for _ in 0..40 {
                harness.scroll_at(vec2(size.x * 0.5, 250.0), vec2(0.0, -200.0));
            }
            harness.steps(3);
            let after = last(&harness);
            assert!(after.rect.max.y <= foot.min.y + 1.0, "{panel:?}: its end in sight: {after:?} {foot:?}");
        }
    }

    /// The Theme tool's Get More Themes opens the Plugins tool on its Themes tab, which shows the theme packages.
    #[test]
    fn get_more_themes_opens_the_themes_tab_in_tools() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().set_panel(Some(Panel::Theme));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
        harness.set_size(vec2(600.0, 900.0)).step();
        harness.click(Role::Button, "Get More Themes");
        harness.steps(2);
        assert_eq!((shell.borrow().panel, shell.borrow().plugins_tab), (Some(Panel::Plugins), 2));
        harness.get(Role::Tab, "Themes");
    }

    /// A value kept with a project that couldn't be (here, one that isn't a saved project) is said in the alerts:
    /// 2026-12-11, its failure was dropped, and the Plugins tab left wasn't the one shown next time.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_value_not_kept_with_the_project_is_said_in_the_alerts() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow().keep_value_in("noproject", PLUGINS_TAB_KEY, serde_json::json!("themes"));
        // (Failing after 60 s, only to end a test that would hang)
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while shell.borrow().kept_failures.lock().unwrap().is_empty() {
            assert!(std::time::Instant::now() < deadline, "the save's failure came back");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        shell.borrow_mut().take_kept_failures();
        assert!(shell.borrow().alerts.iter().any(|(text, variant)| text.starts_with("Where you left off couldn't be kept with the project: ") && variant == "warning"), "{:?}", shell.borrow().alerts);
    }

    #[test]
    fn files_asking_for_languages_opens_them_in_tools() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Files);
        shell.borrow_mut().files.open_languages = true;
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.step();
        assert!(!shell.borrow().files.open_languages);
        assert_eq!((shell.borrow().panel, shell.borrow().plugins_tab), (Some(Panel::Plugins), 1));
    }

    /// Updates found (by checking every 6 hours, or the button) show on the header's Updates icon, with how many.
    #[test]
    fn the_updates_icon_says_how_many_updates_were_found() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1200.0, 60.0)).step();
        assert!(harness.query(Role::Button, "Check for Updates").is_some());
        shell.borrow_mut().home.settings.update = Some(serde_json::json!({ "version": "2.3.1" }));
        shell.borrow_mut().home.settings.plugin_updates = vec![serde_json::json!({ "id": "jira" })];
        harness.step();
        assert!(harness.query(Role::Button, "2 updates available").is_some(), "{}", harness.tree().dump());
    }

    /// The title bar (2026-12-10: a header over the page and the favorites under it): the page's title in its middle
    /// and the app's buttons against its right end; along the window's top when Settings says so, the page under it.
    #[test]
    fn the_title_bar_has_the_title_in_its_middle_and_the_buttons_at_its_right_along_either_side() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Files);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1400.0, FAVORITES_H)).steps(3);
        // (Where each is, not how far in: the title across the middle, the buttons after it in the bar's right half)
        let title = harness.get(Role::Heading, NativePage::Files.title()).rect;
        let tools = harness.get(Role::Button, "Tools").rect;
        assert!(title.min.x < 700.0 && title.max.x > 700.0, "across the middle: {title:?}");
        assert!(tools.min.x > title.max.x && tools.min.x > 700.0, "at its right: {tools:?}");
        let bottom = layout_docked(vec2(1000.0, 700.0), None, None, false, false, true, true);
        assert_eq!((bottom.page, bottom.favorites), (Rect::from_min_max(vec2(0.0, 0.0), vec2(1000.0, 700.0 - FAVORITES_H)), Rect::from_min_max(vec2(0.0, 700.0 - FAVORITES_H), vec2(1000.0, 700.0))));
        let top = bar_on_top(bottom);
        assert_eq!((top.page, top.favorites), (Rect::from_min_max(vec2(0.0, FAVORITES_H), vec2(1000.0, 700.0)), Rect::from_min_max(vec2(0.0, 0.0), vec2(1000.0, FAVORITES_H))));
    }

    #[test]
    fn the_title_bar_shows_the_pages_title_and_saves_natively() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().page = PageInfo {
            path: "/files".into(),
            title: "Files".into(),
            subtitle: "Every file".into(),
            editable: false,
        };
        shell.borrow_mut().native_page = Some(NativePage::Files);
        let header = shell.clone();
        let mut harness = Harness::new(move |ui| header.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1000.0, FAVORITES_H)).step();
        assert!(harness.query(Role::Heading, "Files").is_some());
        harness.click(Role::Button, "Save").step();
        // (Saved by the core, which says how it went in the alerts: the app's data isn't loaded in this test)
        tokio_free_wait(|| {
            harness.step();
            shell.borrow().alerts.iter().any(|(text, _)| text.contains("saved") || text.contains("isn't loaded"))
        });
        // Feedback opens its dialog over the page
        harness.click(Role::Button, "Provide us your feedback").step();
        assert!(shell.borrow().feedback.is_some() && shell.borrow().shows_native());
        // Tools opens the drawer on Terminals, and closes it again
        harness.click(Role::Button, "Tools").step();
        assert_eq!(shell.borrow().panel, Some(Panel::Terminals));
        harness.click(Role::Button, "Tools").step();
        assert_eq!(shell.borrow().panel, None);
        // Updates asks in a dialog over the page shown, not on Settings (2026-12-07)
        let page = shell.borrow().native_page;
        harness.click(Role::Button, "Check for Updates").step();
        assert_eq!(shell.borrow().native_page, page);
        assert!(harness.all(Role::Dialog).is_empty(), "no dialog while checking");
        // (Answered here, as the update server would) The newest is said in an info alert, with no dialog
        shell.borrow().home.settings.answer_for_test(serde_json::Value::Null);
        harness.steps(2);
        assert!(harness.all(Role::Dialog).is_empty());
        assert!(shell.borrow().alerts.iter().any(|(text, variant)| text.ends_with("is the newest Task Proxy.") && variant == "info"), "{:?}", shell.borrow().alerts);
    }

    /// An alert pops up at the bottom of the page wherever the title bar is, never over the bar, so the Tools button
    /// there still opens Tools (2026-12-11: the alert covered it, and a click on Tools did nothing until it was
    /// dismissed), nor over the Help button; the page's own buttons at its top right stay clear (2026-12-21: Add
    /// Trigger was covered).
    #[tokio::test(flavor = "multi_thread")]
    async fn alerts_pop_up_away_from_the_title_bar_leaving_tools_clickable() {
        const SAID: &str = "Acme Storefront's files show 2 requirements Setup doesn't list yet: open Setup to review them.";
        for bar_top in [false, true] {
            let (app, _dir) = app();
            if bar_top {
                taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", taskproxy::commands::Args::new(serde_json::json!({ "patch": { "set": { TITLE_BAR_KEY: "top" } }, "screen": "test" })).unwrap()).await.unwrap();
            }
            assert_eq!(title_bar_top(&app), bar_top);
            let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
            let drawn = shell.clone();
            let size = vec2(1000.0, 700.0);
            let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
            window.set_size(size).step();
            shell.borrow_mut().alert(String::from(SAID), String::from("info"));
            window.steps(30);
            let alert = window.get(Role::Status, SAID).rect;
            let tools = window.get(Role::Button, "Tools").rect;
            let overlap = alert.intersect(&tools);
            assert!(overlap.width() <= 0.0 || overlap.height() <= 0.0, "{bar_top}: {alert:?} {tools:?}");
            assert!(alert.min.y > size.y / 2.0, "{bar_top}: {alert:?}");
            let help = window.get(Role::Button, "Help").rect;
            assert!(!alert.intersect(&help).is_positive(), "{bar_top}: {alert:?} {help:?}");
            window.click(Role::Button, "Tools").step();
            assert!(shell.borrow().panel.is_some(), "{bar_top}: Tools opened");
            // With Tools open over the page, the alert stays beside it, and its tools can be clicked
            window.steps(30);
            let alert = window.get(Role::Status, SAID).rect;
            let theme = window.get(Role::ToggleButton, "Theme").rect;
            let overlap = alert.intersect(&theme);
            assert!(overlap.width() <= 0.0 || overlap.height() <= 0.0, "{bar_top}: {alert:?} {theme:?}");
            window.click(Role::ToggleButton, "Theme").step();
            assert_eq!(shell.borrow().panel, Some(Panel::Theme), "{bar_top}");
        }
    }

    #[test]
    fn alerts_stay_above_whats_in_the_pages_bottom_right_corner() {
        let page = Rect::from_min_max(vec2(200.0, 0.0), vec2(1000.0, 660.0));
        let at = |x: f32, y: f32| Rect::from_min_size(vec2(x, y), vec2(90.0, 40.0));
        assert_eq!(toast_area(page, &[], &[]), Some(page));
        assert_eq!(toast_area(page, &[], &[at(894.0, 604.0)]).unwrap().max.y, 604.0);
        assert_eq!(toast_area(page, &[], &[at(894.0, 604.0), at(894.0, 580.0)]).unwrap().max.y, 580.0, "above them all");
        assert_eq!(toast_area(page, &[], &[at(210.0, 604.0)]), Some(page), "at the other side");
        assert_eq!(toast_area(page, &[], &[at(894.0, 200.0)]), Some(page), "well up the page");
        let tools = Rect::from_min_max(vec2(600.0, 0.0), vec2(1000.0, 660.0));
        assert_eq!(toast_area(page, &[tools], &[at(894.0, 604.0)]), Some(Rect::from_min_max(page.min, vec2(600.0, 660.0))), "beside Tools, clear of it");
        let narrow = |left: f32| toast_area(page, &[Rect::from_min_max(vec2(left, 0.0), page.max)], &[]);
        assert_eq!(narrow(400.0).unwrap().max.x, 400.0, "narrower beside a wide one, never over it");
        assert_eq!(narrow(300.0), None, "waiting when there's no room beside it");
    }

    #[test]
    fn a_whole_window_has_the_nav_down_the_side_and_the_title_bar_under_the_page() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let size = vec2(1000.0, 700.0);
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).step();
        // (It starts on home, titled as home is)
        let title = shell.borrow().home.title().0;
        assert!(window.query(Role::Heading, &title).is_some(), "{title}");
        assert!(window.query(Role::Button, "First Project").is_some(), "{}", window.tree().dump());
        assert!(window.query(Role::Button, "Manage favorite scripts").is_some());
        let l = layout(size, true, false, false, false);
        assert_eq!(l.page, Rect::from_min_max(vec2(NAV_W, 0.0), vec2(1000.0, 700.0 - FAVORITES_H)));
        assert_eq!(l.nav, Some(Rect::from_min_max(vec2(0.0, 0.0), vec2(NAV_W, 700.0))));
        // Closing the nav gives the page its room, and the logo at the favorites bar's left opens the start menu: the
        // nav's content in a panel of its own (the nav panel only ever shows docked), closed by a press elsewhere
        assert!(window.query(Role::Button, "Open the start menu").is_none(), "no logo in the bar beside a docked nav");
        window.click(Role::Button, "Close navigation").step();
        assert!(!shell.borrow().nav_open);
        window.step();
        assert!(window.query(Role::Button, "open navigation menu").is_none(), "no menu button in the header");
        window.click(Role::Button, "Open the start menu").steps(2);
        assert!(shell.borrow().start_menu && !shell.borrow().nav_open);
        assert!(window.query(Role::Button, "First Project").is_some(), "its screens: {}", window.tree().dump());
        window.click_at(vec2(600.0, 300.0)).steps(2);
        assert!(!shell.borrow().start_menu, "a press on the page closes it");
        // Its own corner has the logo too (where each popup is a surface of its own, it opens over the bar's)
        window.click(Role::Button, "Open the start menu").steps(2);
        let logos = window.all(Role::Button).into_iter().filter(|b| b.label == "Close the start menu").count();
        assert_eq!(logos, 2, "the bar's logo, and the menu's own: {}", window.tree().dump());
        window.click(Role::Button, "Close the start menu").steps(2);
        assert!(!shell.borrow().start_menu);
        // Docked from the menu, the nav shows down the side again, and the logo goes
        window.click(Role::Button, "Open the start menu").steps(2);
        window.click(Role::Button, "Dock navigation").steps(2);
        assert!(shell.borrow().nav_open && shell.borrow().nav_docked && !shell.borrow().start_menu);
        assert!(window.query(Role::Button, "Open the start menu").is_none());
    }

    /// With the nav hidden, the favorites bar has the logo in its corner and the project picker beside it, on the
    /// nav's side: the left, or with the nav set to the right, the logo in the right corner and the picker left of it,
    /// the start menu opening on that side too.
    #[test]
    fn the_bars_logo_and_project_picker_follow_the_navs_side() {
        let (app, dir) = app();
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &dir.path().to_string_lossy().replace('\\', "/"));
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let size = vec2(1000.0, 700.0);
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).step();
        assert_eq!(window.all(Role::ComboBox).into_iter().filter(|c| c.label == "Project").count(), 1, "only the nav's picker while it's docked");
        window.click(Role::Button, "Close navigation").steps(2);
        let in_bar = |w: &Harness<'static>| w.all(Role::ComboBox).into_iter().find(|c| c.label == "Project" && c.rect.min.y >= size.y - FAVORITES_H).map(|c| c.rect);
        let (logo, picker) = (window.get(Role::Button, "Open the start menu").rect, in_bar(&window).expect("the picker in the bar"));
        assert!(logo.max.x < size.x / 2.0 && picker.min.x >= logo.max.x, "logo, then the picker: {logo:?} {picker:?}");
        // On the right
        shell.borrow_mut().nav_right = true;
        window.steps(2);
        let (logo, picker) = (window.get(Role::Button, "Open the start menu").rect, in_bar(&window).expect("the picker in the bar"));
        assert!(logo.min.x > size.x / 2.0 && picker.max.x <= logo.min.x, "the picker, then the logo: {picker:?} {logo:?}");
        window.click(Role::Button, "Open the start menu").steps(2);
        let close = window.get(Role::Button, "Close menu").rect;
        assert!(close.min.x > size.x / 2.0, "the menu opens on the right: {close:?}");
    }

    #[test]
    fn a_projects_page_is_drawn_natively_by_its_id() {
        assert!(is_page_path("/0a574ff4-f8b3-49ec-b391-76a1722a80b9"));
        assert!(!is_page_path("/files"));
        assert!(!is_page_path("/0a574ff4-f8b3-49ec-b391-76a1722a80bz"));
        let (app, _dir) = app();
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        shell.go("/0a574ff4-f8b3-49ec-b391-76a1722a80b9");
        assert_eq!(shell.native_page, Some(NativePage::Page));
        assert_eq!(shell.page.path, "/0a574ff4-f8b3-49ec-b391-76a1722a80b9");
        // A screen asks for one by its id
        shell.go("/files");
        shell.open_screen("page:0a574ff4-f8b3-49ec-b391-76a1722a80b9", None, None);
        assert_eq!(shell.native_page, Some(NativePage::Page));
    }

    /// Going anywhere from a project's page with unsaved changes asks first (the page's Unsaved Changes), by a link,
    /// a screen asked for, or the favorites' page; without changes it goes (2026-12-06: it went without asking).
    /// A favorite asking to trust its project asks where favorites are managed, leaving a page with unsaved changes
    /// as any link does: asked once (not every frame), the favorite dropped when the person stays.
    #[test]
    fn a_favorite_asking_for_trust_leaves_a_changed_page_only_once_asked() {
        let (app, _dir) = app();
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        let page = "/0a574ff4-f8b3-49ec-b391-76a1722a80b9";
        shell.go(page);
        shell.pages.show_for_test(vec![String::from("Saved.")], vec![String::from("Changed.")]);
        shell.favorites.trust = Some(String::from("build"));
        shell.route_favorite_trust();
        assert_eq!(shell.native_page, Some(NativePage::Page), "the page asks first");
        assert_eq!(shell.pages.leave.as_ref().map(|l| l.to.as_str()), Some("/native-favorites"));
        for _ in 0..3 {
            shell.pages.leave.as_mut().unwrap().to.push('!');
            shell.route_favorite_trust();
            assert!(shell.pages.leave.as_ref().unwrap().to.ends_with('!'), "the question asked is kept, not asked again");
        }
        // Stay on Page: the favorite isn't run, and nothing asks again
        shell.pages.leave = None;
        shell.route_favorite_trust();
        assert!(shell.favorites.trust.is_none());
        shell.route_favorite_trust();
        assert!(shell.pages.leave.is_none());
        assert_eq!(shell.native_page, Some(NativePage::Page));
        // With nothing unsaved it goes at once
        shell.pages.show_for_test(vec![String::from("Saved.")], vec![String::from("Saved.")]);
        shell.favorites.trust = Some(String::from("build"));
        shell.route_favorite_trust();
        assert_eq!(shell.native_page, Some(NativePage::Favorites));
        assert!(shell.favorites.trust.is_some(), "where it asks to trust the project");
    }

    #[test]
    fn leaving_a_page_with_unsaved_changes_asks_first() {
        let (app, _dir) = app();
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        let page = "/0a574ff4-f8b3-49ec-b391-76a1722a80b9";
        shell.go(page);
        shell.pages.show_for_test(vec![String::from("Saved.")], vec![String::from("Changed.")]);
        for (leave, to) in [(Box::new(|s: &mut Shell| s.go("/files")) as Box<dyn Fn(&mut Shell)>, "/files"), (Box::new(|s: &mut Shell| s.open_screen("git", None, None)), "/git-controller"), (Box::new(|s: &mut Shell| s.go(NativePage::Favorites.path())), "/native-favorites")] {
            leave(&mut shell);
            assert_eq!(shell.native_page, Some(NativePage::Page), "stays on the page for {to}");
            assert_eq!(shell.pages.leave.take().map(|l| l.to).as_deref(), Some(to));
        }
        // The page itself is no leaving
        shell.go(page);
        assert!(shell.pages.leave.is_none());
        shell.pages.show_for_test(vec![String::from("Saved.")], vec![String::from("Saved.")]);
        shell.go("/files");
        assert_eq!(shell.native_page, Some(NativePage::Files));
    }

    #[test]
    fn a_native_page_has_its_help_as_the_web_page_has_it() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Files);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        harness.click(Role::Button, "Help").step();
        assert!(shell.borrow().help_open);
        harness.step();
        assert!(harness.query(Role::Button, "Close help").is_some(), "its panel shows");
        assert_eq!(shell.borrow().help_of().map(|h| h.0), Some("Files Help"));
    }

    /// On the Git Controller, the Help bubble opens when the pointer clicks it and moves when dragged, as on every page
    /// (2026-12-07: there it did neither).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_git_controllers_help_opens_and_moves_with_the_pointer() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        git2::Repository::init(&root).unwrap();
        std::fs::write(root.join("a.txt"), "one\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().open_screen("git", None, None);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.set_size(vec2(1400.0, 800.0)).step();
        // (Settling with the Shell held: Files' highlighter is counted per job, not for as long as Files lives)
        crate::ui::settled(&mut harness).await;
        assert_eq!(shell.borrow().git.changes.len(), 1, "the change listed");
        let bubble = harness.get(Role::Button, "Help").rect;
        harness.drag_at(bubble.center(), bubble.center() - vec2(300.0, 200.0), 6).step();
        crate::ui::settled(&mut harness).await;
        let moved = harness.get(Role::Button, "Help").rect;
        assert!((moved.min.x - (bubble.min.x - 300.0)).abs() < 2.0, "{bubble:?} {moved:?}");
        harness.click_at(moved.center()).step();
        crate::ui::settled(&mut harness).await;
        assert!(shell.borrow().help_open);
    }

    /// The Help bubble is dragged anywhere in the page (and a drag doesn't open it), its panel moved by its header and
    /// sized from its corner, and closed with its close button, as Web UI's `webui-page-help`.
    #[test]
    fn the_help_bubble_and_panel_are_dragged_and_the_panel_sized() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Files);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        let bubble = harness.get(Role::Button, "Help").rect;
        harness.drag_at(bubble.center(), bubble.center() - vec2(300.0, 200.0), 6).step();
        let moved = harness.get(Role::Button, "Help").rect;
        assert!((moved.min.x - (bubble.min.x - 300.0)).abs() < 2.0 && (moved.min.y - (bubble.min.y - 200.0)).abs() < 2.0, "{bubble:?} {moved:?}");
        assert!(!shell.borrow().help_open, "a drag isn't a click");
        // (Once it has grown from the button)
        harness.click(Role::Button, "Help").steps(30);
        let header = harness.get(Role::Button, "Move help").rect;
        harness.drag_at(header.center(), header.center() - vec2(200.0, 0.0), 6).step();
        let header2 = harness.get(Role::Button, "Move help").rect;
        assert!((header2.min.x - (header.min.x - 200.0)).abs() < 2.0, "moved by its header: {header:?} {header2:?}");
        let corner = harness.get(Role::Splitter, "Resize help").rect;
        let before = shell.borrow().help_panel.unwrap();
        harness.drag_at(corner.center(), corner.center() - vec2(60.0, 80.0), 6).step();
        let after = shell.borrow().help_panel.unwrap();
        assert!((before.width() - after.width() - 60.0).abs() < 2.0 && (before.height() - after.height() - 80.0).abs() < 2.0, "{before:?} {after:?}");
        harness.click(Role::Button, "Close help").step();
        assert!(!shell.borrow().help_open);
    }

    /// The Help bubble moves anywhere in the window, over the header and nav too, not only the page (2026-12-07: GTK
    /// draws the page on a surface of its own, and the bubble was held to it). Its floating layer comes out over the
    /// rest of the window, which the host gives the page's frame.
    #[test]
    fn the_help_bubble_moves_over_the_whole_window_not_only_the_page() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Files);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        // The page, with the nav to its left and the header above it
        harness.ctx().set_separate_popups(true);
        harness.ctx().set_window_rect(Some(Rect::from_min_max(vec2(-240.0, -56.0), vec2(900.0, 740.0))));
        harness.set_size(vec2(900.0, 700.0)).step();
        let bubble = harness.get(Role::Button, "Help").rect;
        assert!(bubble.max.y <= 700.5 && bubble.max.x <= 900.5, "it starts in the page's corner: {bubble:?}");
        harness.drag_at(bubble.center(), vec2(-200.0, -40.0), 8).step();
        let moved = harness.get(Role::Button, "Help").rect;
        assert!(moved.min.x < -150.0 && moved.min.y < -20.0, "over the nav and header: {moved:?}");
        // And no further than the window
        let at = moved.center();
        harness.drag_at(at, vec2(-600.0, -400.0), 8).step();
        let edge = harness.get(Role::Button, "Help").rect;
        assert!((edge.min.x + 240.0).abs() < 1.0 && (edge.min.y + 56.0).abs() < 1.0, "{edge:?}");
    }

    /// The detached Help window's header moves it and its corner sizes it, its buttons and help being its own.
    #[test]
    fn the_help_windows_header_moves_it_and_its_corner_sizes_it() {
        let size = vec2(480.0, 640.0);
        assert_eq!(help_window_grab(vec2(100.0, 20.0), size), Some(HelpGrab::Move));
        assert_eq!(help_window_grab(vec2(470.0, 20.0), size), None, "its buttons");
        assert_eq!(help_window_grab(vec2(100.0, 200.0), size), None, "its help");
        assert_eq!(help_window_grab(vec2(475.0, 635.0), size), Some(HelpGrab::Resize));
        assert_eq!(help_window_grab(vec2(-5.0, 20.0), size), None);
    }

    /// Detach takes the Help panel out of the page into a window of its own, which shows the page's help, Attach puts
    /// it back open, and Close closes it.
    #[test]
    fn help_is_detached_into_its_own_window_attached_and_closed() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Logs);
        let drawn = shell.clone();
        let mut page = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        page.set_size(vec2(900.0, 700.0)).step();
        page.click(Role::Button, "Help").steps(30);
        page.click(Role::Button, "Detach help").steps(30);
        assert!(shell.borrow().help_detached && shell.borrow().help_open);
        assert!(page.query(Role::Button, "Help").is_none() && page.query(Role::Button, "Close help").is_none(), "nothing of it in the page");
        let drawn = shell.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().help_window_ui(ui));
        window.set_size(HELP_WINDOW_SIZE).step();
        window.get(Role::Heading, "Logs Help");
        window.click(Role::Button, "Attach help").step();
        assert!(!shell.borrow().help_detached && shell.borrow().help_open, "back in the page, open");
        page.steps(30);
        assert!(page.query(Role::Button, "Close help").is_some());
        page.click(Role::Button, "Detach help").steps(30);
        window.click(Role::Button, "Close help").step();
        assert!(!shell.borrow().help_detached && !shell.borrow().help_open, "closed");
        page.steps(30);
        assert!(page.query(Role::Button, "Help").is_some(), "the bubble is back");
        // Closed by the system (its window menu) as Close
        shell.borrow_mut().help_detached = true;
        shell.borrow_mut().help_open = true;
        shell.borrow_mut().close_help_window();
        assert!(!shell.borrow().help_detached && !shell.borrow().help_open);
    }

    /// Where the window around the app can carry a drag on (not Wayland), dragging the Help panel by its header past
    /// the window's edge detaches it, held where it was taken; dropped back over the app, it's in the page again,
    /// where it was dropped. Where it can't, the panel stays in the window.
    #[test]
    fn help_dragged_out_of_the_window_detaches_and_dropped_back_attaches() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Logs);
        let drawn = shell.clone();
        let mut page = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        page.set_size(vec2(900.0, 700.0)).step();
        page.click(Role::Button, "Help").steps(30);
        // (Not where the system can't carry it on)
        let held = page.get(Role::Button, "Move help").rect;
        page.drag(Role::Button, "Move help", vec2(1200.0, 0.0)).steps(2);
        assert!(!shell.borrow().help_detached, "kept in the window");
        assert!(shell.borrow().help_drag_out.is_none());
        shell.borrow_mut().help_drag_out_ok = true;
        let from = page.get(Role::Button, "Move help").rect.center();
        page.drag_hold(from, from + vec2(1200.0, 0.0)).steps(2);
        assert!(shell.borrow().help_detached && shell.borrow().help_open, "detached");
        let g = shell.borrow().help_drag_out.expect("held where it was taken");
        assert!(g.x > 0.0 && g.y > 0.0 && g.y < 44.0, "on its header: {g:?} ({held:?})");
        // Dropped back over the app
        assert!(Shell::help_dropped_on(Rect::from_min_size(vec2(300.0, 200.0), vec2(400.0, 300.0)), Rect::from_min_size(vec2(100.0, 100.0), vec2(900.0, 700.0))));
        assert!(!Shell::help_dropped_on(Rect::from_min_size(vec2(900.0, 200.0), vec2(400.0, 300.0)), Rect::from_min_size(vec2(100.0, 100.0), vec2(900.0, 700.0))));
        shell.borrow_mut().attach_help_at(vec2(120.0, 80.0));
        assert!(!shell.borrow().help_detached && shell.borrow().help_open);
        assert_eq!(shell.borrow().help_panel.map(|r| r.min), Some(vec2(120.0, 80.0)));
    }

    /// Carried out of the app's window (GTK on X11), help's window follows the pointer held where it was taken while
    /// the button's held, ends where it's let go, and goes back into the page at that place, from the app window's
    /// inside (not its frame), only when let go with its middle over the window.
    #[test]
    fn help_carried_out_follows_the_pointer_and_attaches_where_let_go() {
        let g = vec2(48.0, 22.0);
        let moves: Vec<HelpCarry> = [(500, 300, true), (640, 320, true), (900, 330, true), (910, 340, false)].into_iter().map(|p| help_carry(Some(p), g)).collect();
        assert_eq!(moves, vec![HelpCarry::MoveTo(452, 278), HelpCarry::MoveTo(592, 298), HelpCarry::MoveTo(852, 308), HelpCarry::LetGo(862, 318)]);
        assert_eq!(help_carry(None, g), HelpCarry::Lost, "no pointer: left where it is");
        // The app's inside at (100, 130) on the desktop, under a frame from (100, 100)
        let inside = Rect::from_min_size(vec2(100.0, 130.0), vec2(900.0, 700.0));
        let help = |x: f32, y: f32| Rect::from_min_size(vec2(x, y), vec2(400.0, 300.0));
        assert_eq!(Shell::help_drop_place(help(300.0, 230.0), inside), Some(vec2(200.0, 100.0)), "from the inside's corner");
        assert_eq!(Shell::help_drop_place(help(862.0, 318.0), inside), None, "its middle past the window");
    }

    /// Dragging the Help bubble past the window's edge, where the system can carry the drag on, opens help detached.
    #[test]
    fn the_help_bubble_dragged_out_of_the_window_opens_detached() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Logs);
        shell.borrow_mut().help_drag_out_ok = true;
        let drawn = shell.clone();
        let mut page = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        page.set_size(vec2(900.0, 700.0)).step();
        let from = page.get(Role::Button, "Help").rect.center();
        page.drag_hold(from, from + vec2(0.0, 600.0)).steps(2);
        assert!(shell.borrow().help_detached && shell.borrow().help_open);
        assert!(shell.borrow().help_drag_out.is_some());
    }

    /// Dragged by its header in many small moves, the Help panel stays under the pointer where it was taken, even
    /// after a drag of its corner whose release it never saw (closed with Escape while held). Before, a grab left
    /// from that drag was used for the next, and the panel jumped away from the pointer.
    #[test]
    fn the_help_panel_stays_under_the_pointer_where_it_was_taken() {
        use fabric_ui::{ButtonState, UiInput};
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Files);
        let drawn = shell.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        h.set_size(vec2(900.0, 700.0)).step();
        h.click(Role::Button, "Help").steps(30);
        let corner = h.get(Role::Splitter, "Resize help").rect.center();
        h.drag_hold(corner, corner - vec2(40.0, 40.0));
        h.press(fabric_ui::Key::Escape);
        h.steps(30);
        h.release_at(corner - vec2(40.0, 40.0));
        assert!(!shell.borrow().help_open, "closed while held");
        h.click(Role::Button, "Help").steps(30);
        let header = h.get(Role::Button, "Move help").rect;
        let from = header.center();
        let grab = from - header.min;
        let held = ButtonState { down: true, pressed: false, released: false };
        h.run(UiInput { pointer: Some(from), primary: ButtonState { down: true, pressed: true, released: false }, ..Default::default() });
        for k in 1..=40 {
            let to = from + vec2(-4.0 * k as f32, 3.0 * k as f32);
            // (One frame for the move: it's drawn where the pointer is in that frame, not a frame behind it, 2026-12-07)
            h.run(UiInput { pointer: Some(to), primary: held, ..Default::default() });
            let at = h.get(Role::Button, "Move help").rect.min;
            assert!((at - (to - grab)).length() < 1.0, "move {k}: its header at {at:?}, the pointer at {to:?} taken {grab:?} in");
        }
        let end = from + vec2(-160.0, 120.0);
        h.run(UiInput { pointer: Some(end), primary: ButtonState { down: false, pressed: false, released: true }, ..Default::default() });
        h.step();
        let at = h.get(Role::Button, "Move help").rect.min;
        assert!((at - (end - grab)).length() < 1.0, "let go there: {at:?}");
    }

    /// The Help button and its panel are one, as Web UI's: clicked, the button grows into the panel (no button
    /// meanwhile), and closed, the panel shrinks back into the button, which then shows again. Timed by the frames.
    #[test]
    fn the_help_button_grows_into_its_panel_and_shrinks_back() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().native_page = Some(NativePage::Files);
        let drawn = shell.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        h.set_size(vec2(900.0, 700.0)).step();
        h.click(Role::Button, "Help").step();
        assert!(shell.borrow().help_open);
        assert!(h.query(Role::Button, "Help").is_none(), "the button is becoming the panel");
        assert!(h.output().needs_repaint, "growing");
        h.steps(30);
        assert!(h.query(Role::Button, "Close help").is_some(), "its panel shows");
        assert!(h.query(Role::Button, "Help").is_none(), "in the button's place");
        h.click(Role::Button, "Close help").step();
        assert!(!shell.borrow().help_open);
        assert!(h.query(Role::Button, "Help").is_none(), "the panel shrinking back into the button");
        h.steps(30);
        assert!(h.query(Role::Button, "Help").is_some(), "the button again");
        assert!(h.query(Role::Button, "Close help").is_none(), "and no panel");
    }

    #[test]
    fn feedback_asks_for_a_message_before_sending_and_cancel_closes_it() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().feedback = Some((String::new(), None));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        harness.step();
        // Send Feedback waits for a message, saying so above the buttons
        assert!(harness.get(Role::Button, "Send Feedback").disabled);
        harness.get_label("Write a message to send it.");
        harness.focus(Role::MultilineTextInput, "Enter your feedback here!");
        harness.type_text("It works.");
        harness.step();
        assert!(!harness.get(Role::Button, "Send Feedback").disabled);
        harness.click(Role::Button, "Cancel").step();
        assert!(shell.borrow().feedback.is_none());
    }

    #[test]
    fn feedbacks_field_spans_its_dialog_with_cancel_at_the_left_and_send_at_the_right() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().feedback = Some((String::new(), None));
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().native_page_ui(ui));
        harness.set_size(vec2(900.0, 700.0)).step();
        harness.step();
        // (Where each is, not how far in or how wide: the field in the dialog, Cancel at its left, Send at its right)
        let dialog = harness.get(Role::Dialog, "Give us your Feedback!").rect;
        let field = harness.get(Role::MultilineTextInput, "Enter your feedback here!").rect;
        assert!(dialog.contains(field.center()), "the field in the dialog: {field:?} in {dialog:?}");
        let cancel = harness.get(Role::Button, "Cancel").rect;
        let send = harness.get(Role::Button, "Send Feedback").rect;
        assert!(cancel.max.x < dialog.center().x && cancel.max.x <= send.min.x, "Cancel at the left: {cancel:?} in {dialog:?}");
        assert!(send.min.x > dialog.center().x, "Send Feedback at the right: {send:?} in {dialog:?}");
    }

    #[test]
    fn the_apps_pages_of_text_are_drawn_natively_and_other_routes_say_there_is_no_page() {
        let (app, _dir) = app();
        let mut shell = Shell::new(app, std::sync::Arc::new(|| {}));
        shell.go("/about");
        assert_eq!((shell.native_page, shell.doc.as_str()), (Some(NativePage::Doc), "/about"));
        shell.go("/nav-manager");
        assert_eq!(shell.native_page, Some(NativePage::Nav));
        shell.go("/no-such-page");
        assert_eq!((shell.native_page, shell.page.path.as_str()), (Some(NativePage::NotFound), "/no-such-page"));
    }

    #[test]
    fn the_nav_and_tools_take_the_sides_they_are_set_to() {
        let size = vec2(1200.0, 800.0);
        let l = layout(size, true, true, false, false);
        assert_eq!(l.tools.unwrap().max.x, 1200.0);
        assert_eq!(l.page.max.x, 1200.0 - PANEL_W);
        let l = layout(size, true, true, true, true);
        assert_eq!(l.tools.unwrap().min.x, 0.0);
        assert_eq!(l.nav.unwrap().max.x, 1200.0);
        assert_eq!(l.page, Rect::from_min_max(vec2(PANEL_W, 0.0), vec2(1200.0 - NAV_W, 800.0 - FAVORITES_H)));
        // (Both on one side: the nav outside)
        let l = layout(size, true, true, false, true);
        assert_eq!(l.tools.unwrap().min.x, NAV_W);
        assert_eq!(l.page.min.x, NAV_W + PANEL_W);
        let l = layout(size, false, false, false, false);
        assert_eq!((l.nav, l.page.min.x, l.page.max.x), (None, 0.0, 1200.0));
    }

    /// As Web UI's drawers: Tools floats over the page (which keeps its room) until docked, a press elsewhere closes
    /// it while it floats, and the dock toggle docks it, or hides it again, kept with the app as the web app keeps it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_tools_drawer_floats_over_the_page_until_docked_and_closes_on_a_press_elsewhere() {
        let size = vec2(1200.0, 800.0);
        let floating = layout_docked(size, Some(NAV_W), Some(PANEL_W), false, false, true, false);
        assert_eq!((floating.page.max.x, floating.tools.unwrap().min.x), (1200.0, 1200.0 - PANEL_W));
        let docked = layout_docked(size, Some(NAV_W), Some(PANEL_W), false, false, true, true);
        assert_eq!(docked.page.max.x, 1200.0 - PANEL_W);
        let nav_floating = layout_docked(size, Some(NAV_W), None, false, false, false, true);
        assert_eq!((nav_floating.page.min.x, nav_floating.nav.unwrap().min.x), (0.0, 0.0));

        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        assert!(!shell.borrow().tools_docked && shell.borrow().nav_docked);
        let drawn = shell.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).step();
        window.click(Role::Button, "Tools").step();
        window.step();
        assert_eq!(shell.borrow().panel, Some(Panel::Terminals));
        // A press inside it keeps it; one on the page closes it
        window.click(Role::ToggleButton, "Processes").step();
        window.step();
        assert_eq!(shell.borrow().panel, Some(Panel::Processes));
        window.click_at(vec2(NAV_W + 100.0, 400.0)).step();
        assert_eq!(shell.borrow().panel, None);
        // Docked, it stays open past a press elsewhere
        window.click(Role::Button, "Tools").step();
        window.step();
        window.click(Role::Button, "Dock Tools").step();
        window.step();
        assert!(shell.borrow().tools_docked);
        window.click_at(vec2(NAV_W + 100.0, 400.0)).step();
        assert!(shell.borrow().panel.is_some());
        wait_for("kept as docked", || shell_view::app_value(&app, "app-drawer-shared")["docked"] == "true").await;
        // Hide: floating again, and closed
        window.step();
        window.click(Role::Button, "Hide Tools").step();
        assert!(!shell.borrow().tools_docked);
        assert_eq!(shell.borrow().panel, None);
        // A docked drawer is read back docked
        assert!(is_docked(&serde_json::json!({ "slot": "right", "docked": "true" })));
        assert!(!is_docked(&serde_json::json!({ "slot": "right" })));
    }

    /// The whole window at a phone's size, with a project open.
    async fn phone() -> (Harness<'static>, Rc<RefCell<Shell>>, AppCtx, tempfile::TempDir) {
        let (app, dir) = app();
        open_with(&app, dir.path(), "[]").await;
        shell_view::testing::remember_project(&app, "Repo", &dir.path().to_string_lossy());
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, PHONE));
        window.set_size(PHONE).steps(2);
        (window, shell, app, dir)
    }

    const PHONE: Vec2 = Vec2 { x: 376.0, y: 700.0 };

    /// On a phone Tools shows over the whole page, never beside it, and its ✕ closes it; what it does there is never
    /// kept as this computer's docking (2026-12-23: a remote browser on a phone drew the computer's docked Tools
    /// beside a page a few letters wide).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phone_shows_tools_or_the_page_at_its_whole_width() {
        let (mut window, shell, app, _dir) = phone().await;
        shell.borrow_mut().tools_docked = true;
        window.steps(2);
        assert_eq!(shell.borrow().panel, None, "docked on the computer, not opened here");
        window.click(Role::Button, "Tools").steps(40);
        assert!(shell.borrow().panel.is_some());
        let close = window.get(Role::Button, "Close Tools").rect;
        let tab = window.get(Role::ToggleButton, "Terminals").rect;
        assert!(tab.min.x < 30.0 && close.max.x > PHONE.x - 40.0 && close.max.x <= PHONE.x, "the whole width: {tab:?} {close:?}");
        assert!(window.query(Role::Button, "Hide Tools").is_none() && window.query(Role::Button, "Dock Tools").is_none());
        window.click(Role::Button, "Close Tools").steps(40);
        assert!(shell.borrow().panel.is_none() && shell.borrow().tools_docked, "closed, the computer's docking as it was");
        assert!(shell_view::app_value(&app, "app-drawer-shared")["docked"].is_null(), "nothing kept");
    }

    /// Going to a page from Tools shows the page, on a phone.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phone_leaves_tools_for_a_page_gone_to() {
        let (mut window, shell, _app, _dir) = phone().await;
        window.click(Role::Button, "Tools").steps(40);
        shell.borrow_mut().go("/logs");
        window.steps(40);
        assert_eq!(shell.borrow().panel, None);
    }

    /// On a phone the start menu and Tools take each other's place: neither opens under the other.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phones_start_menu_and_tools_take_each_others_place() {
        let (mut window, shell, _app, _dir) = phone().await;
        window.click(Role::Button, "Tools").steps(40);
        assert!(shell.borrow().panel.is_some());
        window.click(Role::Button, "Open the start menu").steps(40);
        assert!(shell.borrow().start_menu && shell.borrow().panel.is_none(), "the menu, with Tools closed");
        window.click(Role::Button, "Logs").steps(40);
        assert_eq!(shell.borrow().native_page, Some(NativePage::Logs), "the menu takes the tap");
        window.click(Role::Button, "Open the start menu").steps(40);
        window.click(Role::Button, "Tools").steps(40);
        assert!(!shell.borrow().start_menu && shell.borrow().panel.is_some(), "Tools, with the menu closed");
    }

    /// Tools floating over the page on the computer closes as the start menu opens, as a press anywhere else closes it.
    #[tokio::test(flavor = "multi_thread")]
    async fn floating_tools_close_as_the_start_menu_opens() {
        let (app, dir) = app();
        open_with(&app, dir.path(), "[]").await;
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let (drawn, size) = (shell.clone(), vec2(1000.0, 700.0));
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).steps(2);
        {
            let mut shell = shell.borrow_mut();
            (shell.nav_open, shell.nav_docked, shell.tools_docked) = (false, false, false);
            shell.open_screen("terminals", None, None);
        }
        window.steps(40);
        window.click(Role::Button, "Open the start menu").steps(40);
        assert!(shell.borrow().start_menu && shell.borrow().panel.is_none());
    }

    /// A phone's bar has the buttons used most in the window, and the start menu the rest, with the project and the
    /// environment, and Help, which opens over the whole page.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phones_start_menu_has_what_its_bar_has_no_room_for() {
        let (mut window, shell, _app, _dir) = phone().await;
        shell.borrow_mut().go("/logs");
        window.steps(3);
        for name in ["Search", "Tools"] {
            let at = window.get(Role::Button, name).rect;
            assert!(at.min.x >= 0.0 && at.max.x <= PHONE.x, "{name}: {at:?}");
        }
        assert!(window.query(Role::ComboBox, "Environment").is_none() && window.query(Role::Button, "Help").is_none(), "{}", window.tree().dump());
        window.click(Role::Button, "Open the start menu").steps(40);
        for (role, name) in [(Role::ComboBox, "Environment"), (Role::ComboBox, "Project"), (Role::Button, "Help"), (Role::Button, "Logs"), (Role::Button, "Tests")] {
            let at = window.query(role, name).unwrap_or_else(|| panic!("{name}: {}", window.tree().dump())).rect;
            assert!(at.min.x >= 0.0 && at.max.x <= PHONE.x && at.min.y >= 0.0 && at.max.y <= PHONE.y, "{name}: {at:?}");
        }
        window.click(Role::Button, "Help").steps(40);
        assert!(!shell.borrow().start_menu && shell.borrow().help_open);
        let close = window.get(Role::Button, "Close help").rect;
        assert!(close.max.x > PHONE.x - 40.0, "over the whole page: {close:?}");
        assert_eq!(shell.borrow().help_panel, None, "where it is on the computer isn't changed");
        window.click(Role::Button, "Close help").steps(40);
        assert!(!shell.borrow().help_open);
    }

    #[test]
    fn a_projects_page_has_its_title_edited_as_the_pages_header_does() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let header = shell.clone();
        let mut harness = Harness::new(move |ui| header.borrow_mut().favorites_ui(ui));
        harness.set_size(vec2(1000.0, FAVORITES_H)).step();
        assert!(harness.query(Role::Button, "Edit Title").is_none());
        shell.borrow_mut().page = PageInfo {
            path: "/3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e47".into(),
            title: "Native App".into(),
            subtitle: String::new(),
            editable: true,
        };
        shell.borrow_mut().native_page = Some(NativePage::Page);
        harness.step();
        harness.click(Role::Button, "Edit Title").step();
        assert!(shell.borrow().pages.editing_title);
    }

    #[test]
    fn the_tools_drawer_switches_between_its_tools_by_their_tabs() {
        let (app, _dir) = app();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().open_screen("terminals", None, None);
        let drawn = shell.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
        harness.set_size(vec2(PANEL_W, 700.0)).step();
        assert_eq!(harness.get(Role::ToggleButton, "Terminals").selected, Some(true));
        harness.click(Role::ToggleButton, "Processes").step();
        assert_eq!(shell.borrow().panel, Some(Panel::Processes));
        harness.click(Role::ToggleButton, "Variables").step();
        assert_eq!(shell.borrow().panel, Some(Panel::Variables));
        harness.click(Role::ToggleButton, "Plugins").step();
        assert_eq!(shell.borrow().panel, Some(Panel::Plugins));
        // The page asks for a screen by its Tools id; an unknown one changes nothing
        shell.borrow_mut().open_screen("processes", None, None);
        assert_eq!(shell.borrow().panel, Some(Panel::Processes));
        shell.borrow_mut().open_screen("unknown", None, None);
        assert_eq!(shell.borrow().panel, Some(Panel::Processes));
        harness.step();
        harness.click(Role::Button, "Set Tools to left").step();
        assert!(shell.borrow().tools_left);
        harness.click(Role::Button, "Close Tools").step();
        assert_eq!(shell.borrow().panel, None);
    }

    /// A window that draws its areas apart (GTK's, which never draws `window_ui`) reads the drawers back as they were
    /// kept: the Tools drawer docked, on its side, at its width.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_tools_drawer_is_read_back_docked_where_only_the_title_bar_and_drawers_are_drawn() {
        // (The app's data read with a key of its own: never the OS keychain)
        taskproxy::shell_view::testing::use_throwaway_key();
        let (app, _dir) = app();
        let args = |value: serde_json::Value| taskproxy::commands::Args::new(value).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", args(serde_json::json!({}))).await.unwrap();
        let kept = serde_json::json!({ "app-drawer-shared": { "slot": "left", "docked": "true", "width": "520px" } });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", args(serde_json::json!({ "patch": { "set": kept }, "screen": "test" })))
            .await
            .unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        assert!(!shell.borrow().tools_docked);
        let drawn = shell.clone();
        let mut header = Harness::new(move |ui| drawn.borrow_mut().favorites_ui(ui));
        header.set_size(vec2(1000.0, FAVORITES_H)).step();
        let shell = shell.borrow();
        assert!(shell.tools_docked && shell.tools_left);
        assert_eq!(shell.tools_w, 520.0);
        // A docked drawer is always shown: it starts open, docked (2026-12-05: it started hidden, its toggle saying
        // docked)
        assert!(shell.panel.is_some(), "open, as it was docked");
    }

    /// The Tools tab last shown is kept with the open project, and Tools opens on it again there.
    #[tokio::test(flavor = "multi_thread")]
    async fn tools_opens_on_the_tab_last_shown_in_the_project() {
        let (app, dir) = app();
        let path = dir.path().to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let mut shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        shell.open_screen("theme", None, None);
        wait_for("kept with the project", || shell_view::project_value(&app, TOOL_KEY).is_some_and(|(_, v)| v == "theme")).await;
        shell.set_panel(None);
        assert_eq!(shell.kept_tool(), Some(Panel::Theme), "Tools opens on it again");
    }

    /// The Task Manager is Processes now: a Tools tab kept as `tasks` (its old id), or asked for by it, opens Processes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tools_tab_kept_as_the_task_managers_old_id_opens_processes() {
        let (app, dir) = app();
        let path = dir.path().to_string_lossy().replace('\\', "/");
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", serde_json::json!({ "project": { "name": "Repo", "path": path } })).await;
        let id = shell_view::open_project(&app).unwrap().id;
        call("patch_project_data", serde_json::json!({ "id": id, "patch": { "set": { TOOL_KEY: "tasks" } }, "screen": "test" })).await;
        assert_eq!(shell_view::project_value(&app, TOOL_KEY).map(|(_, v)| v), Some(serde_json::json!("tasks")));
        let mut shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        assert_eq!(shell.kept_tool(), Some(Panel::Processes), "the kept tab opens Processes");
        shell.open_screen("tasks", None, None);
        assert_eq!(shell.panel, Some(Panel::Processes), "asked for by the old id");
    }

    /// Closing a docked drawer undocks it and marks it to dock again when it next opens, kept with the app, as Web
    /// UI's `dock-on-open`; read back closed, it opens docked.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_docked_drawer_closed_docks_again_when_it_opens_and_after_a_restart() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let (app, _dir) = app();
        let args = |value: serde_json::Value| taskproxy::commands::Args::new(value).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_app_data", args(serde_json::json!({}))).await.unwrap();
        let mut shell = Shell::new(app.clone(), std::sync::Arc::new(|| {}));
        shell.drawers_restored = true;
        shell.tools_docked = true;
        shell.open_screen("alerts", None, None);
        shell.set_panel(None);
        assert!(!shell.tools_docked && shell.tools_dock_on_open);
        wait_for("kept to dock on open", || shell_view::app_value(&app, "app-drawer-shared")["dock-on-open"] == "true").await;
        // Read back after a restart: closed, and docked once opened
        let mut again = Shell::new(app, std::sync::Arc::new(|| {}));
        again.restore_drawers();
        assert!(again.panel.is_none() && !again.tools_docked && again.tools_dock_on_open);
        again.open_screen("alerts", None, None);
        assert!(again.tools_docked && !again.tools_dock_on_open);
    }

    /// The Tools drawer's edge stays with the pointer while dragged, though the drawer's own area moves with it (as
    /// GTK's does: its pointer is in the area's points), on either side, and its width is kept once let go.
    #[test]
    fn the_tools_drawers_edge_follows_the_pointer_while_its_area_moves_with_it() {
        use fabric_ui::{ButtonState, UiInput};
        for left in [false, true] {
            let (app, _dir) = app();
            let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
            shell.borrow_mut().tools_left = left;
            shell.borrow_mut().open_screen("alerts", None, None);
            let drawn = shell.clone();
            // (The drawer's area as wide as the drawer at each frame's start, its pointer in its own points, as GTK's is)
            let mut harness = Harness::new(move |ui| {
                let w = drawn.borrow().tools_w;
                drawn.borrow_mut().panel_ui(&mut ui.child_ui(fabric_ui::Rect::from_min_size(fabric_ui::Vec2::ZERO, vec2(w, 700.0)), Direction::Vertical));
            });
            let window_w = 1600.0;
            // The area's left in the window: at the window's right edge on the right, its left edge on the left
            let area_x = |w: f32| if left { 0.0 } else { window_w - w };
            let edge_x = |w: f32| if left { w } else { window_w - w };
            let frame = |harness: &mut Harness, at: f32, primary: ButtonState| {
                let w = shell.borrow().tools_w;
                harness.run(UiInput { pointer: Some(vec2(at - area_x(w), 300.0)), primary, ..Default::default() });
            };
            let held = ButtonState { down: true, pressed: false, released: false };
            harness.set_size(vec2(window_w, 700.0)).step();
            // Taken hold of 2 points inside the edge
            let start = if left { edge_x(PANEL_W) - 2.0 } else { edge_x(PANEL_W) + 2.0 };
            frame(&mut harness, start, ButtonState::default());
            frame(&mut harness, start, ButtonState { down: true, pressed: true, released: false });
            let outward = if left { 1.0 } else { -1.0 };
            for step in 1..=6 {
                let at = start + outward * 15.0 * step as f32;
                frame(&mut harness, at, held);
                let w = shell.borrow().tools_w;
                assert_eq!(edge_x(w), at + outward * 2.0, "the edge stays with the pointer (left: {left}, step {step})");
                // A frame with the area moved and the pointer where it was in the window changes nothing
                frame(&mut harness, at, held);
                assert_eq!(shell.borrow().tools_w, w, "still (left: {left})");
            }
            // Back in, and let go
            let at = start - outward * 30.0;
            frame(&mut harness, at, held);
            frame(&mut harness, at, ButtonState { down: false, pressed: false, released: true });
            assert_eq!(shell.borrow().tools_w, PANEL_W - 30.0);
            // A press elsewhere in the drawer sizes nothing
            frame(&mut harness, at - outward * 100.0, ButtonState::default());
            assert_eq!(shell.borrow().tools_w, PANEL_W - 30.0);
        }
    }

    /// In a window drawn whole, the Tools drawer's edge held is drawn where the pointer is in each frame, not a frame
    /// behind it.
    #[test]
    fn a_whole_windows_tools_drawer_is_sized_at_the_pointer_of_each_frame() {
        use fabric_ui::{ButtonState, UiInput};
        let (app, _dir) = app();
        let size = vec2(1400.0, 800.0);
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        shell.borrow_mut().open_screen("alerts", None, None);
        let drawn = shell.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        h.set_size(size).steps(20);
        let edge = h.get(Role::Splitter, "Resize Tools").rect;
        let from = edge.center();
        h.run(UiInput { pointer: Some(from), primary: ButtonState { down: true, pressed: true, released: false }, ..Default::default() });
        for k in 1..=8 {
            let to = from - vec2(12.0 * k as f32, 0.0);
            h.run(UiInput { pointer: Some(to), primary: ButtonState { down: true, pressed: false, released: false }, ..Default::default() });
            let at = h.get(Role::Splitter, "Resize Tools").rect.center().x;
            assert!((at - to.x).abs() < 0.5, "move {k}: the edge at {at}, the pointer at {}", to.x);
        }
    }

    /// A floating drawer in a window drawn whole slides out as it closes, taking nothing meanwhile: its widgets are
    /// gone at once, and a press where it was isn't one on a popup. Then it's gone.
    #[test]
    fn a_floating_drawer_slides_out_taking_nothing_then_is_gone() {
        let (app, _dir) = app();
        let size = vec2(1400.0, 800.0);
        let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        h.ctx().set_separate_popups(true);
        h.set_size(size).steps(5);
        let before = h.output().popups.len();
        shell.borrow_mut().open_screen("alerts", None, None);
        h.steps(20);
        assert_eq!(h.output().popups.len(), before + 1, "the drawer floats");
        let inside = h.get(Role::Splitter, "Resize Tools").rect.center() + vec2(40.0, 0.0);
        shell.borrow_mut().set_panel(None);
        h.step();
        assert_eq!(h.output().popups.len(), before + 1, "drawn sliding out");
        assert!(h.query(Role::Splitter, "Resize Tools").is_none(), "its widgets gone at once");
        assert!(!h.ctx().on_popup(inside), "taking no presses");
        h.steps(20);
        assert_eq!(h.output().popups.len(), before, "and gone");
    }

    /// Drawn in an area of its own (GTK's), a floating drawer slides in as it opens, asking for frames only until it's
    /// in; with motion reduced (the Accessibility tool's Reduce motion) it's in at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_floating_drawer_in_its_own_area_slides_in_then_rests() {
        for reduced in [false, true] {
            let (app, _dir) = app();
            if reduced {
                crate::look::save_accessibility(&app, "reduceMotion", serde_json::json!(true));
                wait_for("saved", || taskproxy::shell_view::app_value(&app, "app-accessibility")["reduceMotion"] == serde_json::json!(true)).await;
            }
            let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
            let drawn = shell.clone();
            let mut h = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
            h.step();
            shell.borrow_mut().open_screen("alerts", None, None);
            h.step();
            assert_eq!(shell.borrow().drawer_motion[1].since.is_some(), !reduced, "coming in (reduced: {reduced})");
            h.steps(20);
            assert!(shell.borrow().drawer_motion[1].since.is_none(), "in (reduced: {reduced})");
        }
    }

    /// Drawn in an area of its own (GTK's), a floating drawer closed slides back out, its area kept shown
    /// (`drawer_leaving`) and asking for frames until it's out; with motion reduced it's out at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_floating_drawer_in_its_own_area_slides_out_then_its_area_can_go() {
        for reduced in [false, true] {
            let (app, _dir) = app();
            if reduced {
                crate::look::save_accessibility(&app, "reduceMotion", serde_json::json!(true));
                wait_for("saved", || taskproxy::shell_view::app_value(&app, "app-accessibility")["reduceMotion"] == serde_json::json!(true)).await;
            }
            let shell = Rc::new(RefCell::new(Shell::new(app, std::sync::Arc::new(|| {}))));
            shell.borrow_mut().tools_docked = false;
            let drawn = shell.clone();
            let mut h = Harness::new(move |ui| drawn.borrow_mut().panel_ui(ui));
            h.step();
            shell.borrow_mut().open_screen("alerts", None, None);
            h.steps(20);
            assert!(!shell.borrow().drawer_leaving(1), "open (reduced: {reduced})");
            // Closed in another area's frame: its area stays until it has slid out
            shell.borrow_mut().set_panel(None);
            assert!(shell.borrow().drawer_leaving(1), "going (reduced: {reduced})");
            h.step();
            assert_eq!(shell.borrow().drawer_leaving(1), !reduced, "sliding out (reduced: {reduced})");
            assert_eq!(h.output().needs_repaint || h.output().repaint_after.is_some(), !reduced, "asking for frames meanwhile (reduced: {reduced})");
            h.steps(20);
            assert!(!shell.borrow().drawer_leaving(1), "out (reduced: {reduced})");
        }
    }

    #[test]
    fn a_drawers_width_is_read_as_the_web_app_keeps_it() {
        assert_eq!(drawer_width("520px"), Some(520.0));
        assert_eq!(drawer_width(" 100px "), Some(TOOLS_MIN_W));
        assert_eq!(drawer_width("35ch"), None);
        assert_eq!(drawer_width("abcpx"), None);
        let l = layout_with(vec2(1600.0, 800.0), true, Some(600.0), false, false);
        assert_eq!(l.tools.map(|t| t.width()), Some(600.0));
        assert_eq!(l.page.max.x, 1000.0);
    }

    #[test]
    fn the_hide_arrow_points_toward_the_drawers_own_side() {
        assert_eq!(dock_toggle(true, false, "Tools").0, "arrow-side-from-square|rotate:180");
        assert_eq!(dock_toggle(true, true, "Tools").0, "arrow-side-from-square", "turned round on the right");
        assert_eq!(dock_toggle(false, true, "Tools").1, "Dock Tools");
    }

    /// A project open with a page holding a PowerShell block, trusted to run it, and PowerShell played: the page's id,
    /// and what PowerShell ran.
    async fn page_with_a_script(app: &AppCtx, root: &std::path::Path) -> (String, std::sync::Arc<std::sync::Mutex<Vec<crate::testing::Ran>>>) {
        let id = "3b8e5d21-7c4f-4a90-b6e2-9d1f0a5c8e40";
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), format!(r#"[{{"name":"Dev","icon":"page","url":"/{id}"}}]"#)).unwrap();
        std::fs::write(root.join(format!(".taskproxy/pages/{id}.md")), "---\ntitle: \"Dev\"\nsubtitle: \"\"\n---\n\nRun it:\n\n```pwsh\nWrite-Host hi\n```\n").unwrap();
        let runs = crate::testing::play_pwsh(app, |_, _| 0);
        let path = root.to_string_lossy().replace('\\', "/");
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", serde_json::json!({ "project": { "name": "Repo", "path": path } })).await;
        call("patch_app_data", serde_json::json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" })).await;
        (format!("/{id}"), runs)
    }

    /// A favorite of a page's script runs, and shows, with the project's value of a variable the page names but has no
    /// value for. With Variables open, the page's list of them was sent, each without a value as an empty one, which
    /// hid the project's `DryRun` of false: the script ran with its own `$DryRun = $true`.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_favorite_gets_the_projects_value_of_a_variable_its_page_has_none_for() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        let (route, runs) = page_with_a_script(&app, &root).await;
        let id = route.trim_start_matches('/').to_string();
        let script = "$DryRun = $true\nWrite-Host $DryRun";
        std::fs::write(root.join(format!(".taskproxy/pages/{id}.md")), format!("---\ntitle: \"Dev\"\nsubtitle: \"\"\n---\n\nClean:\n\n```pwsh\n{script}\n```\n")).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let favorite = crate::favorites::page_favorite("f1", "Clean", &path, &id, 0, &[serde_json::json!({ "index": 0, "text": script })]);
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        call("patch_app_data", serde_json::json!({ "patch": { "set": { "app-favorite-scripts": [favorite] } }, "screen": "test" })).await;
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let project = taskproxy::shell_view::open_project(&app).unwrap().id;
        call("patch_project_data", serde_json::json!({ "id": project, "patch": { "set": { "DryRun": "false" } }, "screen": "test" })).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go(&route);
        let size = vec2(1400.0, 900.0);
        let drawn = shell.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).steps(3);
        shell.borrow_mut().open_screen("variables", None, None);
        tokio_free_wait(|| {
            window.step();
            shell.borrow().variables.page.iter().any(|(name, value)| name == "DryRun" && value.is_empty())
        });
        shell.borrow_mut().favorites.run("f1");
        tokio_free_wait(|| {
            window.step();
            !runs.lock().unwrap().is_empty()
        });
        let ran = runs.lock().unwrap()[0].script.clone();
        assert!(ran.contains("$DryRun = $false") && !ran.contains("$DryRun = $true"), "{ran}");
        // What Favorites shows is what runs
        shell.borrow_mut().favorites.chosen = Some(String::from("f1"));
        let drawn = shell.clone();
        let mut panel = Harness::new(move |ui| {
            let favorites = &mut drawn.borrow_mut().favorites;
            favorites.receive(&[]);
            favorites.panel_ui(ui, "/files", &[]);
        });
        panel.set_size(size);
        tokio_free_wait(|| {
            panel.step();
            shell.borrow().favorites.filled("f1").is_some_and(|script| script.contains("$DryRun = $false"))
        });
    }

    /// Claude Code signed out, as it says itself, is warned of in Alerts with Sign In beside it, and the warning goes
    /// once it's signed in.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_signed_out_claude_code_is_warned_of_in_alerts_until_its_signed_in() {
        let (app, _dir) = app();
        let signed_in = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let now = signed_in.clone();
        taskproxy::shell_view::testing::play_computer(&app).pwsh(move |mut call| {
            let on = now.load(std::sync::atomic::Ordering::SeqCst);
            call.print(&serde_json::json!({ "loggedIn": on, "loginExpiresAt": null }).to_string());
            i32::from(!on)
        });
        let settings = serde_json::json!({ "settings": { "providers": [{ "name": "Claude", "kind": "command", "command": "claude -p --model {model}", "models": [{ "id": "opus", "name": "" }] }] } });
        taskproxy::commands::from_window(&app, "taskproxy", "ai_save_settings", taskproxy::commands::Args::new(settings).unwrap()).await.unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut bar = Harness::new(move |ui| drawn.borrow_mut().favorites_ui(ui));
        shell.borrow_mut().claude_login.check_now();
        tokio_free_wait(|| {
            bar.step();
            !shell.borrow().alerts.is_empty()
        });
        let drawn = shell.clone();
        let mut alerts = Harness::new(move |ui| drawn.borrow_mut().alerts_ui(ui));
        alerts.step();
        assert!(alerts.query(Role::Button, "Sign In").is_some());
        signed_in.store(true, std::sync::atomic::Ordering::SeqCst);
        shell.borrow_mut().claude_login.check_now();
        tokio_free_wait(|| {
            bar.step();
            shell.borrow().alerts.is_empty()
        });
    }

    /// An error that Claude Code isn't signed in has Sign In beside it, which runs its sign-in and shows it in
    /// Terminals.
    #[tokio::test(flavor = "multi_thread")]
    async fn sign_in_beside_a_signed_out_error_runs_the_sign_in_in_terminals() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        page_with_a_script(&app, &root).await;
        let played = taskproxy::shell_view::testing::play_computer(&app);
        played.pwsh(|_| 0);
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = shell.clone();
        let mut page = Harness::new(move |ui| {
            crate::widgets::alert(ui, &format!("{}.", taskproxy::shell_view::CLAUDE_SIGNED_OUT), "danger", true);
            drawn.borrow_mut().native_page_ui(ui);
        });
        page.set_size(vec2(1000.0, 800.0)).step();
        page.click(Role::Button, "Sign In").step();
        tokio_free_wait(|| {
            page.step();
            shell.borrow().terminals.pending_select.as_ref().is_some_and(|(_, t)| t == "Sign in to Claude Code")
        });
        assert!(shell.borrow().alerts.is_empty(), "{:?}", shell.borrow().alerts);
    }

    /// A page's script run (a click on its Run) opens Terminals on that run, its terminal and its script, as the web
    /// app did, also when Terminals was open on another script (and closed by the press on the page).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_script_run_opens_terminals_on_its_run() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        let (route, runs) = page_with_a_script(&app, &root).await;
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        shell.borrow_mut().go(&route);
        let size = vec2(1400.0, 900.0);
        let drawn = shell.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).steps(3);
        tokio_free_wait(|| {
            window.step();
            window.query(Role::Button, "Run script: Run it:").is_some()
        });
        // (Terminals open already, floating over the page, on the Live Command: the press on the page closes it)
        shell.borrow_mut().open_screen("terminals", None, None);
        tokio_free_wait(|| {
            window.step();
            shell.borrow().terminals.selected.as_ref().is_some_and(|(_, t)| t == "live")
        });
        window.click(Role::Button, "Run script: Run it:").step();
        tokio_free_wait(|| {
            window.step();
            shell.borrow().terminals.selected.as_ref().is_some_and(|(_, t)| t != "live")
        });
        // (Until it ends, and a while after: it stays chosen)
        tokio_free_wait(|| {
            window.step();
            shell.borrow().terminals.runs.iter().any(|r| !r.running)
        });
        window.steps(10);
        let shell = shell.borrow();
        assert_eq!(shell.panel, Some(Panel::Terminals));
        let (project, terminal) = shell.terminals.selected.clone().unwrap();
        assert_eq!(project, shell_view::open_project(&app).unwrap().id);
        assert!(terminal.ends_with("Run it:") || terminal.contains("Dev"), "{terminal}");
        assert_eq!(shell.terminals.runner.key, shell.terminals.selected, "its script shown beside its terminal");
        assert!(runs.lock().unwrap().iter().any(|r| r.script.contains("Write-Host hi")));
    }

    /// Draws the whole window on `route` until `shown` finds the button to press, presses it, and waits for Terminals
    /// to show a run: the run shown.
    fn press_and_wait_for_a_run(shell: &Rc<RefCell<Shell>>, route: &str, button: &str) -> (String, String) {
        shell.borrow_mut().go(route);
        let size = vec2(1400.0, 900.0);
        let drawn = shell.clone();
        let mut window = Harness::new(move |ui| drawn.borrow_mut().window_ui(ui, size));
        window.set_size(size).steps(3);
        let found = std::cell::Cell::new(false);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !found.get() {
            assert!(std::time::Instant::now() < until, "no {button}: {}", window.tree().dump());
            window.step();
            found.set(window.query(Role::Button, button).is_some());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        window.request(Role::Button, button, fabric_ui::AccessAction::ScrollIntoView).step();
        window.click(Role::Button, button).step();
        tokio_free_wait(|| {
            window.step();
            shell.borrow().terminals.selected.as_ref().is_some_and(|(_, t)| t != "live")
        });
        window.steps(5);
        assert_eq!(shell.borrow().panel, Some(Panel::Terminals));
        shell.borrow().terminals.selected.clone().unwrap()
    }

    /// A Part's script run opens Terminals on its run (2026-12-08: Terminals opened on whatever it showed before).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_parts_script_run_opens_terminals_on_its_run() {
        let (app, dir) = app();
        let root = dir.path().join("repo");
        let _ = page_with_a_script(&app, &root).await;
        std::fs::create_dir_all(root.join("scripts")).unwrap();
        std::fs::write(root.join("scripts/Deploy.ps1"), "Write-Host deployed\n").unwrap();
        std::fs::write(root.join(".taskproxy/parts.json"), serde_json::json!({ "parts": [{ "id": "contact", "name": "Contact form", "scripts": ["scripts/Deploy.ps1"] }] }).to_string()).unwrap();
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), std::sync::Arc::new(|| {}))));
        shell.borrow_mut().parts.show("contact");
        let (project, terminal) = press_and_wait_for_a_run(&shell, "/parts", "Deploy");
        assert_eq!((project, terminal.as_str()), (shell_view::open_project(&app).unwrap().id, "scripts/Deploy.ps1"));
        assert_eq!(shell.borrow().terminals.runner.key.as_ref().map(|k| k.1.as_str()), Some("scripts/Deploy.ps1"), "its script shown");
    }
}
