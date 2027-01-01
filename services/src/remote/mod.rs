//! Remote Connections: using this computer's Task Proxy from a browser on www.taskproxy.com, signed in to the same
//! MyFi account. The two talk directly over WebRTC, and api.myfi.ws only passes one offer and one answer between
//! them. The contract with the website is the Remote Connections Protocol page in the Api repository.
//!
//! - `keys.rs` signs and verifies, and `signal.rs` reads a browser's signed offer and writes this computer's signed
//!   answer.
//! - `browsers.rs` keeps the approved browsers and the ones waiting, only on this computer.
//! - `stun.rs` asks the STUN server for this computer's public address, `turn.rs` gets a relayed address from the
//!   TURN server for when the two sides can't reach each other directly, and `webrtc.rs` answers an offer and runs
//!   the connection with `str0m`.
//! - `client.rs` is the other side: this computer connecting to another of the account's computers, as a browser
//!   does, and `peers.rs` keeps those computers and the connections to them (Computer to Computer).
//! - `protocol.rs` says what crosses the data channel, and how messages are split into frames.
//! - `dispatch.rs` runs a browser's commands at its level, with secrets redacted.
//! - `hub.rs` sends events to the window and to browsers, and `audit.rs` logs every command a browser sends.
//! - `screens.rs` runs the app's own screens for a browser, drawn on this computer and shown in the browser.
//! - `sync.rs` merges synced variables' values, and `variable_sync.rs` keeps them and passes them between the
//!   computers approved for sync.
//! - `awake.rs` keeps the computer from sleeping while Remote Connections is on.
//! - `service.rs` talks to api.myfi.ws, turns Remote Connections on and off, and has the Settings panel's commands.
//!
//! Once a browser's data channel opens, its connection calls `Remote::open`, passes each message to `receive`, and
//! sends what the returned receiver yields.

pub(crate) mod audit;
pub(crate) mod awake;
pub(crate) mod browsers;
pub(crate) mod client;
pub(crate) mod dispatch;
pub(crate) mod keys;
pub(crate) mod peers;
pub(crate) mod protocol;
pub mod screens;
pub(crate) mod service;
pub(crate) mod signal;
pub(crate) mod stun;
pub(crate) mod sync;
pub(crate) mod turn;
pub(crate) mod variable_sync;
pub(crate) mod webrtc;

use crate::prelude::*;
use browsers::Level;
use dispatch::Caller;
use protocol::{BrowserMessage, DesktopMessage, Reply};
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
#[cfg(test)]
use tokio::sync::mpsc::error::TryRecvError;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// About how many bytes of events may wait to be sent to one connection. Past it, events are left out until what
/// waits has been sent (each still takes its number, so the other side can tell it missed some): a connection slower
/// than what this computer has to say, such as a phone on a weak signal while a script prints fast, would otherwise
/// have everything it couldn't take yet kept in memory without end. Replies are never left out.
pub(crate) const MOST_EVENTS_WAITING: usize = 32 * 1024 * 1024;
/// The most commands one connection may have running at once. Another is refused until one ends, so a connection
/// can't start work here without end.
pub(crate) const MOST_RUNNING: usize = 256;
/// About how many bytes of replies (and answers to pings) may wait to be sent to one connection. These are never left
/// out, so a connection that has more than this waiting and is to be sent another is ended: one that takes nothing it
/// is sent while it keeps asking would otherwise have every answer kept in memory without end.
pub(crate) const MOST_REPLIES_WAITING: usize = 64 * 1024 * 1024;

/// How many connections one browser or computer may have open at once.
pub(crate) const MOST_CONNECTIONS: usize = 16;

/// A message waiting to be sent to a connection, and about how many bytes it counts for, as an event or as a reply.
struct Queued {
    message: DesktopMessage,
    size: usize,
    event: bool,
}

/// What a connection is to be sent, in order. Ends once the connection is closed here.
pub(crate) struct Outgoing {
    receiver: UnboundedReceiver<Queued>,
    /// About how many bytes of events wait, shared with what sends them.
    waiting: Arc<AtomicUsize>,
    /// About how many bytes of everything else wait, shared with what sends them.
    replies: Arc<AtomicUsize>,
}

impl Outgoing {
    /// Nothing to send, ended already: what a connection refused as it opened is given, which ends it.
    pub(crate) fn ended() -> Outgoing {
        let (_, receiver) = unbounded_channel();
        Outgoing { receiver, waiting: Arc::default(), replies: Arc::default() }
    }

    fn took(&self, queued: Queued) -> DesktopMessage {
        let counted = if queued.event { &self.waiting } else { &self.replies };
        counted.fetch_sub(queued.size, Ordering::SeqCst);
        queued.message
    }

    /// The next message to send, or None once the connection was closed here.
    pub(crate) async fn recv(&mut self) -> Option<DesktopMessage> {
        let next = self.receiver.recv().await?;
        Some(self.took(next))
    }

    /// Whether the connection was closed here, whatever still waits to be sent.
    pub(crate) fn closed(&self) -> bool {
        self.receiver.is_closed()
    }

    /// The next message when one waits.
    #[cfg(test)]
    pub(crate) fn try_recv(&mut self) -> Result<DesktopMessage, TryRecvError> {
        let next = self.receiver.try_recv()?;
        Ok(self.took(next))
    }
}

/// About how many bytes `value` is as JSON, without writing it.
fn size_of(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) | Value::Number(_) => 8,
        Value::String(text) => text.len() + 2,
        Value::Array(items) => 2 + items.iter().map(|item| size_of(item) + 1).sum::<usize>(),
        Value::Object(fields) => 2 + fields.iter().map(|(name, item)| name.len() + 4 + size_of(item)).sum::<usize>(),
    }
}

/// About how many bytes a message is as JSON, without writing it.
fn message_size(message: &DesktopMessage) -> usize {
    match message {
        DesktopMessage::Reply(reply) => {
            32 + size_of(&reply.id) + reply.value.as_ref().map_or(0, size_of) + reply.error.as_ref().map_or(0, String::len)
        }
        DesktopMessage::Pong { pong } => 16 + size_of(pong),
        DesktopMessage::Event { event, payload, .. } => 32 + event.len() + size_of(payload),
        DesktopMessage::Hello { .. } | DesktopMessage::Reload { .. } => 32,
    }
}

/// A connected browser.
struct Connection {
    caller: Caller,
    sender: UnboundedSender<Queued>,
    /// About how many bytes of events wait to be sent to it.
    waiting: Arc<AtomicUsize>,
    /// About how many bytes of everything else wait to be sent to it.
    replies: Arc<AtomicUsize>,
    /// Whether the browser said hello with this computer's protocol version. Until then it may only say hello.
    ready: bool,
    /// The last event's number.
    seq: u64,
    /// How it reached this computer, such as Direct (same network).
    route: String,
    /// How many of its commands are running now.
    running: usize,
}

impl Connection {
    /// Sends it an event with the next number, unless too much waits for it already.
    fn send_event(&mut self, event: &str, payload: &Value, size: usize) {
        self.seq += 1;
        if self.waiting.load(Ordering::SeqCst) > MOST_EVENTS_WAITING {
            return;
        }
        let message = DesktopMessage::Event { event: event.into(), payload: payload.clone(), seq: self.seq };
        self.waiting.fetch_add(size, Ordering::SeqCst);
        if self.sender.send(Queued { message, size, event: true }).is_err() {
            self.waiting.fetch_sub(size, Ordering::SeqCst);
        }
    }
}

/// Remote Connections' state: the approved and waiting browsers, the log, and the browsers connected now.
#[derive(Default)]
pub(crate) struct Remote {
    pub store: Mutex<browsers::Store>,
    pub waiting: Mutex<browsers::Waiting>,
    pub log: Mutex<audit::AuditLog>,
    connections: Mutex<HashMap<u64, Connection>>,
    next: AtomicU64,
    /// Asking api.myfi.ws for connection requests, while Remote Connections is on.
    pub poller: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pub reachability: Mutex<service::Reachability>,
    /// Held while the computer is kept awake, and why it couldn't be when it failed.
    pub awake: Mutex<Option<crate::os::AwakeHold>>,
    pub awake_error: Mutex<Option<String>>,
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|time| time.as_millis() as u64)
        .unwrap_or(0)
}

impl Remote {
    pub(crate) fn has_connections(&self) -> bool {
        self.connections
            .lock()
            .is_ok_and(|connections| !connections.is_empty())
    }

    /// Starts serving a browser whose data channel opened. Returns the connection's id, and what to send it.
    pub(crate) fn open(&self, caller: Caller) -> (u64, Outgoing) {
        let (sender, receiver) = unbounded_channel();
        let (waiting, replies) = (Arc::<AtomicUsize>::default(), Arc::<AtomicUsize>::default());
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut connections) = self.connections.lock() {
            // (Its oldest is ended for a new one past the most, as a page reloaded without closing leaves one behind)
            let mut its: Vec<u64> = connections.iter().filter(|(_, open)| open.caller.key == caller.key).map(|(id, _)| *id).collect();
            its.sort_unstable();
            for oldest in its.iter().take((its.len() + 1).saturating_sub(MOST_CONNECTIONS)) {
                connections.remove(oldest);
            }
            connections.insert(
                id,
                Connection {
                    caller,
                    sender,
                    waiting: waiting.clone(),
                    replies: replies.clone(),
                    ready: false,
                    seq: 0,
                    route: String::new(),
                    running: 0,
                },
            );
        }
        (id, Outgoing { receiver, waiting, replies })
    }

    pub(crate) fn close(&self, id: u64) {
        if let Ok(mut connections) = self.connections.lock() {
            connections.remove(&id);
        }
    }

    /// Notes how a connection reached this computer, shown with its browser.
    pub(crate) fn set_route(&self, id: u64, route: &str) {
        if let Ok(mut connections) = self.connections.lock()
            && let Some(connection) = connections.get_mut(&id)
        {
            connection.route = route.into();
        }
    }

    /// How each connected browser reached this computer, by its key.
    pub(crate) fn routes(&self) -> HashMap<String, String> {
        self.connections
            .lock()
            .map(|connections| {
                connections
                    .values()
                    .map(|connection| (connection.caller.key.clone(), connection.route.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn disconnect_all(&self) {
        if let Ok(mut connections) = self.connections.lock() {
            connections.clear();
        }
    }

    /// Ends every connection of a browser, as when it is removed. Dropping what it is sent ends its WebRTC loop.
    pub(crate) fn disconnect_browser(&self, key: &str) {
        if let Ok(mut connections) = self.connections.lock() {
            connections.retain(|_, connection| connection.caller.key != key);
        }
    }

    /// Changes a connected browser's level at once, so a lowered level applies to its next command.
    pub(crate) fn set_level(&self, key: &str, level: Level) {
        if let Ok(mut connections) = self.connections.lock() {
            for connection in connections
                .values_mut()
                .filter(|connection| connection.caller.key == key)
            {
                connection.caller.level = level;
            }
        }
    }

    /// Sends an event to every connection that said hello.
    pub(crate) fn send_event(&self, event: &str, payload: &Value) {
        if let Ok(mut connections) = self.connections.lock() {
            let size = event.len() + size_of(payload);
            for connection in connections
                .values_mut()
                .filter(|connection| connection.ready)
            {
                connection.send_event(event, payload, size);
            }
        }
    }

    /// Sends an event only to the connections, said hello, of the browsers or computers with these keys.
    pub(crate) fn send_event_to(&self, keys: &[String], event: &str, payload: &Value) {
        if let Ok(mut connections) = self.connections.lock() {
            let size = event.len() + size_of(payload);
            for connection in connections
                .values_mut()
                .filter(|connection| connection.ready && keys.contains(&connection.caller.key))
            {
                connection.send_event(event, payload, size);
            }
        }
    }

    /// Sends a connection what isn't an event: a reply, an answer to a ping or a hello, which is never left out.
    fn send(&self, id: u64, message: DesktopMessage) {
        let size = message_size(&message);
        self.send_counted(id, message, size);
    }

    /// Sends `message` as `send` does, counted as `size` bytes waiting until it's taken. A connection that has more
    /// than `MOST_REPLIES_WAITING` waiting already is ended instead (and logged so), as dropping what it's sent ends it.
    fn send_counted(&self, id: u64, message: DesktopMessage, size: usize) {
        let ended = {
            let Ok(mut connections) = self.connections.lock() else {
                return;
            };
            let Some(connection) = connections.get(&id) else {
                return;
            };
            if connection.replies.load(Ordering::SeqCst) > MOST_REPLIES_WAITING {
                connections.remove(&id).map(|connection| connection.caller)
            } else {
                connection.replies.fetch_add(size, Ordering::SeqCst);
                if connection.sender.send(Queued { message, size, event: false }).is_err() {
                    connection.replies.fetch_sub(size, Ordering::SeqCst);
                }
                None
            }
        };
        if let Some(caller) = ended {
            self.record(
                &caller.key,
                &caller.name,
                "disconnect",
                Err(String::from("It wasn't taking what it was sent, so the connection was ended.")),
            );
        }
    }

    /// The connection's browser as it is now, and whether it said hello.
    fn caller(&self, id: u64) -> Option<(Caller, bool)> {
        let connections = self.connections.lock().ok()?;
        connections
            .get(&id)
            .map(|connection| (connection.caller.clone(), connection.ready))
    }

    /// Adds a line to the log of what browsers did, except a remote screen's own frames and input, and its opening and
    /// closing when they work: a screen asks for frames many times a second, and its lines pushed every command that
    /// mattered out of the log's last entries (2026-12-09). What a screen runs is logged as it runs (`screens::command`).
    pub(crate) fn record(&self, key: &str, name: &str, cmd: &str, result: Result<(), String>) {
        if result.is_ok() && SCREEN_PLUMBING.contains(&cmd) {
            return;
        }
        if let Ok(mut log) = self.log.lock() {
            log.record(audit::Entry {
                at: now_ms(),
                browser: keys::browser_code(key).unwrap_or_default(),
                browser_name: name.into(),
                cmd: cmd.into(),
                ok: result.is_ok(),
                error: result.err(),
            });
        }
    }
}

/// A remote screen's own commands, which aren't logged when they work (`Remote::record`).
const SCREEN_PLUMBING: [&str; 4] = ["remote_screen_open", "remote_screen_frame", "remote_screen_input", "remote_screen_close"];

/// A command a browser may run: the browser as it is now, and the request.
#[derive(Debug, PartialEq)]
pub(crate) struct Command {
    pub caller: Caller,
    pub request: Value,
    pub cmd: String,
    pub args: Value,
    /// The computers the command passed through, when another computer sent it (`dispatch::check_via`).
    pub via: Vec<String>,
}

impl Remote {
    /// Answers what needs no command, such as a hello or a ping, and returns a request to run.
    pub(crate) fn handle(&self, id: u64, message: BrowserMessage) -> Option<Command> {
        let (caller, ready) = self.caller(id)?;
        match message {
            BrowserMessage::Hello { hello } => {
                let answer = protocol::answer_hello(&hello);
                if let Ok(mut connections) = self.connections.lock()
                    && let Some(connection) = connections.get_mut(&id)
                {
                    connection.ready = matches!(answer, DesktopMessage::Hello { .. });
                }
                self.send(id, answer);
                None
            }
            BrowserMessage::Ping { ping } => {
                self.send(id, DesktopMessage::Pong { pong: ping });
                None
            }
            BrowserMessage::Request {
                id: request,
                cmd,
                args,
                via,
            } => {
                if !ready {
                    let refused = Err(String::from(
                        "Say hello with this computer's version first.",
                    ));
                    self.send(id, DesktopMessage::Reply(Reply::new(request, refused)));
                    return None;
                }
                // (Counted as running until `finish` sends its reply)
                let started = self.connections.lock().ok().is_some_and(|mut connections| {
                    connections.get_mut(&id).is_some_and(|connection| {
                        let room = connection.running < MOST_RUNNING;
                        if room {
                            connection.running += 1;
                        }
                        room
                    })
                });
                if !started {
                    let refused = Err(format!(
                        "{} commands from this connection are still running here. Wait for one to end.",
                        MOST_RUNNING
                    ));
                    self.send(id, DesktopMessage::Reply(Reply::new(request, refused)));
                    return None;
                }
                Some(Command {
                    caller,
                    request,
                    cmd,
                    args,
                    via,
                })
            }
        }
    }

    /// Logs a command's result and sends it to the browser.
    pub(crate) fn finish(&self, id: u64, command: &Command, result: Result<Value, String>) {
        self.record(
            &command.caller.key,
            &command.caller.name,
            &command.cmd,
            result.as_ref().map(|_| ()).map_err(String::clone),
        );
        if let Ok(mut connections) = self.connections.lock()
            && let Some(connection) = connections.get_mut(&id)
        {
            connection.running = connection.running.saturating_sub(1);
        }
        self.send(
            id,
            DesktopMessage::Reply(Reply::new(command.request.clone(), result)),
        );
    }
}

/// Handles a message from a connected browser. A command runs in the background, and its reply is sent when it
/// finishes, so a slow one, such as a pull, doesn't hold up the rest.
pub(crate) fn receive(app: &AppCtx, id: u64, message: BrowserMessage) {
    let Some(mut command) = app.state::<Remote>().handle(id, message) else {
        return;
    };
    let app = app.clone();
    let in_order = command.cmd == "remote_screen_input";
    let mut work = Box::pin(async move {
        let result = dispatch::dispatch(
            &app,
            &command.caller,
            &command.cmd,
            // (Given over, not copied: they can be megabytes, for as long as the command runs)
            std::mem::take(&mut command.args),
            &command.via,
        )
        .await;
        app.state::<Remote>().finish(id, &command, result);
    });
    // A screen's input runs here and now, so it's taken in the order it was sent without the browser waiting for each
    // answer: an answer waits behind the frame being sent, and a tap waited with it (2027-01-01). It only hands the
    // input over, so it's done in one go; if it ever weren't, it goes on as the rest do.
    if in_order && work.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())).is_ready() {
        return;
    }
    crate::app::spawn(work);
}

/// Loads the approved browsers and the log, at startup, and carries on if Remote Connections was on.
pub(crate) async fn load(app: AppCtx) {
    match browsers::load(&app).await {
        Ok(store) => {
            if let Ok(mut current) = app.state::<Remote>().store.lock() {
                *current = store;
            }
        }
        // A file that couldn't be parsed was moved aside, so starting blank loses nothing. Any other failure leaves
        // the store unread, which is never saved, and Remote Connections can't be turned on.
        Err(err) => {
            eprintln!("{}", err);
            if !err.starts_with(crate::appdata::PRESERVED)
                && let Ok(mut current) = app.state::<Remote>().store.lock()
            {
                current.unread = true;
            }
        }
    }
    audit::load_into(&app, &app.state::<Remote>().log).await;
    variable_sync::load(&app).await;
    service::resume(app).await;
}

/// Saves the log of remote commands, if it changed.
pub(crate) async fn save_log(app: &AppCtx) -> Result<(), String> {
    match app.try_state::<Remote>() {
        Some(remote) => audit::save(app, &remote.log).await,
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests;
