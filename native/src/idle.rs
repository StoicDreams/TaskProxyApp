//! How long this computer has gone without a key, click or pointer move, as the system says it, for the screen saver
//! (`screen_saver.rs`). Each system's way, small and behind `IdleSource`, so the saver's decisions are tested apart:
//! - Linux on Wayland: `ext-idle-notify` (KDE, Sway, Hyprland, and others), else GNOME's Mutter IdleMonitor over D-Bus;
//! - Linux on X11: the XScreenSaver extension, else Mutter's;
//! - Windows: `GetLastInputInfo`;
//! - macOS: `CGEventSourceSecondsSinceLastEventType`.
//!
//! None of these count a remote screen's input (it never reaches the system), so working on this computer from
//! another doesn't keep the saver away. Where none answers, the saver goes by Task Proxy's own window instead.

use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

/// Says how long the computer has been idle.
pub trait IdleSource: Send {
    /// How long since the last input anywhere on this computer; None when it can't say (now).
    fn idle(&self) -> Option<Duration>;
}

/// Where the system's idle time comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    WaylandIdleNotify,
    Mutter,
    XScreenSaver,
    Windows,
    MacOs,
    /// None: Task Proxy's own window's input stands in.
    Window,
}

/// What `system` found, for Settings (0 until it has looked).
static FOUND: AtomicU8 = AtomicU8::new(0);

/// The idle time's source once the saver's watcher has looked (None before).
pub fn found() -> Option<Kind> {
    from_code(FOUND.load(Ordering::SeqCst))
}

fn set_found(kind: Kind) {
    FOUND.store(code(kind), Ordering::SeqCst);
}

const KINDS: [Kind; 6] = [Kind::WaylandIdleNotify, Kind::Mutter, Kind::XScreenSaver, Kind::Windows, Kind::MacOs, Kind::Window];

/// `kind` as kept in `FOUND` (0 is none yet).
fn code(kind: Kind) -> u8 {
    KINDS.iter().position(|k| *k == kind).map_or(0, |at| at as u8 + 1)
}

fn from_code(code: u8) -> Option<Kind> {
    KINDS.get(usize::from(code).checked_sub(1)?).copied()
}

/// The ways to try on Linux, in order, for a Wayland or an X11 session. Under Wayland, X11's idle time is only
/// XWayland's programs' input, so it isn't asked.
pub fn linux_order(wayland: bool, x11: bool) -> Vec<Kind> {
    let mut order = Vec::new();
    if wayland {
        order.push(Kind::WaylandIdleNotify);
    } else if x11 {
        order.push(Kind::XScreenSaver);
    }
    order.push(Kind::Mutter);
    order
}

/// Nothing the system says: Task Proxy's window stands in.
struct Unknown;

impl IdleSource for Unknown {
    fn idle(&self) -> Option<Duration> {
        None
    }
}

/// The first way this system answers, kept for the app's life.
pub fn system() -> Box<dyn IdleSource> {
    let (kind, source) = os::system().unwrap_or((Kind::Window, Box::new(Unknown)));
    set_found(kind);
    source
}

#[cfg(target_os = "linux")]
mod os {
    use super::{IdleSource, Kind};

    pub fn system() -> Option<(Kind, Box<dyn IdleSource>)> {
        let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
        for kind in super::linux_order(set("WAYLAND_DISPLAY"), set("DISPLAY")) {
            let found: Option<Box<dyn IdleSource>> = match kind {
                Kind::WaylandIdleNotify => wayland::start().map(|s| Box::new(s) as Box<dyn IdleSource>),
                Kind::XScreenSaver => x11::start().map(|s| Box::new(s) as Box<dyn IdleSource>),
                Kind::Mutter => mutter::start().map(|s| Box::new(s) as Box<dyn IdleSource>),
                _ => None,
            };
            if let Some(source) = found {
                return Some((kind, source));
            }
        }
        None
    }

    mod wayland {
        //! `ext-idle-notify-v1`: told when the seat has had no input for a second, and when it has again, on a
        //! connection and thread of its own. Version 2's input idle is used where offered, so a video playing
        //! elsewhere (which holds the system's idle off) doesn't read as someone using the computer.

        use super::super::IdleSource;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::{wl_registry, wl_seat};
        use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notification_v1::{self, ExtIdleNotificationV1};
        use wayland_protocols::ext::idle_notify::v1::client::ext_idle_notifier_v1::ExtIdleNotifierV1;

        /// Told of idle after this long without input (so idle times are this late at most).
        const AFTER: Duration = Duration::from_secs(1);

        #[derive(Default)]
        struct Shared {
            /// When the seat went idle (AFTER since its last input), while it is.
            idled: Mutex<Option<Instant>>,
            /// The connection still answers.
            alive: AtomicBool,
        }

        struct State(Arc<Shared>);

        impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
            fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
        }

        impl Dispatch<wl_seat::WlSeat, ()> for State {
            fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }

        impl Dispatch<ExtIdleNotifierV1, ()> for State {
            fn event(_: &mut Self, _: &ExtIdleNotifierV1, _: <ExtIdleNotifierV1 as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
        }

        impl Dispatch<ExtIdleNotificationV1, ()> for State {
            fn event(state: &mut Self, _: &ExtIdleNotificationV1, event: ext_idle_notification_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
                if let Ok(mut idled) = state.0.idled.lock() {
                    match event {
                        ext_idle_notification_v1::Event::Idled => *idled = Some(Instant::now()),
                        ext_idle_notification_v1::Event::Resumed => *idled = None,
                        _ => {}
                    }
                }
            }
        }

        pub struct Source(Arc<Shared>);

        impl IdleSource for Source {
            fn idle(&self) -> Option<Duration> {
                if !self.0.alive.load(Ordering::SeqCst) {
                    return None;
                }
                let idled = *self.0.idled.lock().ok()?;
                Some(idled.map_or(Duration::ZERO, |at| at.elapsed() + AFTER))
            }
        }

        pub fn start() -> Option<Source> {
            let connection = Connection::connect_to_env().ok()?;
            let (globals, mut queue) = registry_queue_init::<State>(&connection).ok()?;
            let qh = queue.handle();
            let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).ok()?;
            let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=2, ()).ok()?;
            let ms = AFTER.as_millis() as u32;
            let notification = if notifier.version() >= 2 {
                notifier.get_input_idle_notification(ms, &seat, &qh, ())
            } else {
                notifier.get_idle_notification(ms, &seat, &qh, ())
            };
            let shared = Arc::new(Shared { alive: AtomicBool::new(true), ..Shared::default() });
            let mut state = State(shared.clone());
            queue.roundtrip(&mut state).ok()?;
            std::thread::Builder::new()
                .name(String::from("idle (Wayland)"))
                .spawn(move || {
                    let _kept = (notification, notifier, seat, connection);
                    while queue.blocking_dispatch(&mut state).is_ok() {}
                    state.0.alive.store(false, Ordering::SeqCst);
                })
                .ok()?;
            Some(Source(shared))
        }
    }

    mod x11 {
        //! The XScreenSaver extension's time since the last input.

        use super::super::IdleSource;
        use std::time::Duration;
        use x11rb::connection::Connection;
        use x11rb::protocol::screensaver::ConnectionExt;
        use x11rb::rust_connection::RustConnection;

        pub struct Source {
            connection: RustConnection,
            root: u32,
        }

        impl IdleSource for Source {
            fn idle(&self) -> Option<Duration> {
                let info = self.connection.screensaver_query_info(self.root).ok()?.reply().ok()?;
                Some(Duration::from_millis(u64::from(info.ms_since_user_input)))
            }
        }

        pub fn start() -> Option<Source> {
            let (connection, screen) = x11rb::connect(None).ok()?;
            let root = connection.setup().roots.get(screen)?.root;
            connection.screensaver_query_version(1, 1).ok()?.reply().ok()?;
            let source = Source { connection, root };
            source.idle().map(|_| source)
        }
    }

    mod mutter {
        //! GNOME's `org.gnome.Mutter.IdleMonitor`, on X11 and Wayland alike.

        use super::super::IdleSource;
        use std::time::Duration;

        pub struct Source(zbus::blocking::Connection);

        impl IdleSource for Source {
            fn idle(&self) -> Option<Duration> {
                let reply = self
                    .0
                    .call_method(Some("org.gnome.Mutter.IdleMonitor"), "/org/gnome/Mutter/IdleMonitor/Core", Some("org.gnome.Mutter.IdleMonitor"), "GetIdletime", &())
                    .ok()?;
                reply.body().deserialize::<u64>().ok().map(Duration::from_millis)
            }
        }

        pub fn start() -> Option<Source> {
            let source = Source(zbus::blocking::Connection::session().ok()?);
            source.idle().map(|_| source)
        }
    }
}

#[cfg(windows)]
mod os {
    use super::{IdleSource, Kind};
    use std::time::Duration;
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    struct Source;

    impl IdleSource for Source {
        fn idle(&self) -> Option<Duration> {
            let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            // SAFETY: `info` is a LASTINPUTINFO with its size set, as GetLastInputInfo asks.
            if unsafe { GetLastInputInfo(&mut info) } == 0 {
                return None;
            }
            // SAFETY: takes nothing.
            let now = unsafe { GetTickCount() };
            // (Both wrap after 49.7 days)
            Some(Duration::from_millis(u64::from(now.wrapping_sub(info.dwTime))))
        }
    }

    pub fn system() -> Option<(Kind, Box<dyn IdleSource>)> {
        Source.idle().map(|_| (Kind::Windows, Box::new(Source) as Box<dyn IdleSource>))
    }
}

#[cfg(target_os = "macos")]
mod os {
    use super::{IdleSource, Kind};
    use std::time::Duration;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }

    /// `kCGEventSourceStateHIDSystemState`, and `kCGAnyInputEventType`.
    const HID_SYSTEM_STATE: i32 = 1;
    const ANY_INPUT: u32 = u32::MAX;

    struct Source;

    impl IdleSource for Source {
        fn idle(&self) -> Option<Duration> {
            // SAFETY: takes and returns plain values.
            let seconds = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) };
            (seconds.is_finite() && seconds >= 0.0).then(|| Duration::from_secs_f64(seconds))
        }
    }

    pub fn system() -> Option<(Kind, Box<dyn IdleSource>)> {
        Source.idle().map(|_| (Kind::MacOs, Box::new(Source) as Box<dyn IdleSource>))
    }
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
mod os {
    pub fn system() -> Option<(super::Kind, Box<dyn super::IdleSource>)> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_asks_its_sessions_own_way_first_then_gnomes_and_never_x11_under_wayland() {
        assert_eq!(linux_order(true, true), vec![Kind::WaylandIdleNotify, Kind::Mutter]);
        assert_eq!(linux_order(false, true), vec![Kind::XScreenSaver, Kind::Mutter]);
        assert_eq!(linux_order(false, false), vec![Kind::Mutter]);
    }

    #[test]
    fn what_was_found_is_kept_for_settings() {
        for kind in KINDS {
            assert_eq!(from_code(code(kind)), Some(kind));
        }
        assert_eq!(from_code(0), None, "not looked yet");
        assert!(Unknown.idle().is_none(), "the window stands in");
    }
}
