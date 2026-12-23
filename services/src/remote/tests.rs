//! What a connection is sent, and a browser's request from its offer to its first command.

use super::browsers::{Decision, Level, Store, Waiting};
use super::keys::{self, SigningKey, fixed};
use super::protocol::{
    Assembler, BrowserMessage, DesktopMessage, MAX_BROWSER_MESSAGE, VERSION, split,
};
use super::signal::{self, Status};
use super::*;
use serde_json::json;

fn caller(level: Level) -> Caller {
    Caller {
        key: fixed::PUBLIC_KEY.into(),
        name: "Firefox".into(),
        level,
    }
}

fn hello(version: u32) -> BrowserMessage {
    serde_json::from_value(json!({ "hello": { "version": version } })).unwrap()
}

fn request(id: u64, cmd: &str) -> BrowserMessage {
    serde_json::from_value(json!({ "id": id, "cmd": cmd, "args": {} })).unwrap()
}

fn drain(receiver: &mut Outgoing) -> Vec<DesktopMessage> {
    let mut messages = Vec::new();
    while let Ok(message) = receiver.try_recv() {
        messages.push(message);
    }
    messages
}

/// A message as it crosses the data channel: split into frames, and put back together.
fn over_the_channel(message: &impl Serialize) -> Value {
    let mut assembler = Assembler::new(MAX_BROWSER_MESSAGE);
    let bytes = split(&serde_json::to_vec(message).unwrap())
        .iter()
        .filter_map(|frame| assembler.push(frame).unwrap())
        .next()
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn a_new_browser_is_added_then_connects_says_hello_and_sends_a_command() {
    const DESK: &str = "3160d8e4-e8dd-43c7-a397-43b17ef46cbc";
    let mut store = Store::default();
    let mut waiting = Waiting::default();
    let computer = store.signing_key().unwrap();
    let browser = SigningKey::generate().unwrap();
    let now = 1_795_000_000_000;
    let text = signal::tests::signed_offer(&browser, DESK, "Firefox on Android", now, "v=0\r\n")
        .to_string();

    // A browser signed in to the account is added the first time it asks, with everything. A computer not allowed
    // is answered with a signed `approval` and no SDP.
    let offer = signal::read_offer(&text, DESK, now).unwrap();
    assert_eq!(waiting.decide(&mut store, &offer, now), Decision::Added);
    let answer: Value = serde_json::from_str(
        &signal::answer(&computer, "c-1", Status::Approval, &offer.sdp_hash(), None).unwrap(),
    )
    .unwrap();
    assert_eq!(answer["status"], "approval");
    assert!(answer.get("sdp").is_none());
    let lines = signal::answer_lines("c-1", Status::Approval, &offer.sdp_hash(), None);
    assert!(keys::verify(
        &computer.public_key(),
        &lines.each_ref().map(String::as_str),
        answer["sig"].as_str().unwrap()
    ));

    // Its next offer connects.
    let Decision::Connect(level) = waiting.decide(&mut store, &offer, now + 3000) else {
        panic!("an added browser connects");
    };
    let remote = Remote::default();
    let (id, mut outgoing) = remote.open(Caller {
        key: offer.key.clone(),
        name: offer.name.clone(),
        level,
    });
    let deliver = |message: &BrowserMessage| {
        remote.handle(
            id,
            serde_json::from_value(over_the_channel(message)).unwrap(),
        )
    };
    assert_eq!(deliver(&hello(VERSION)), None);
    let command = deliver(&request(7, "get_runs")).expect("a command to run");
    assert_eq!(
        (&command.request, command.cmd.as_str(), command.caller.level),
        (&json!(7), "get_runs", Level::Commit)
    );
    remote.finish(id, &command, Ok(json!([])));
    let replies: Vec<Value> = drain(&mut outgoing).iter().map(over_the_channel).collect();
    assert_eq!(
        replies,
        vec![
            json!({ "hello": { "version": 3 } }),
            json!({ "id": 7, "ok": true, "value": [] }),
        ]
    );
    let logged = remote.log.lock().unwrap().latest();
    assert_eq!(logged[0].cmd, "get_runs");
    assert_eq!(
        logged[0].browser,
        keys::browser_code(&browser.public_key()).unwrap()
    );
}

#[test]
fn nothing_runs_before_a_hello_with_this_version() {
    let remote = Remote::default();
    let (id, mut outgoing) = remote.open(caller(Level::Commit));
    assert_eq!(remote.handle(id, request(1, "get_runs")), None);
    assert_eq!(remote.handle(id, hello(VERSION + 1)), None);
    assert_eq!(remote.handle(id, hello(1)), None);
    assert_eq!(remote.handle(id, request(2, "get_runs")), None);
    let sent = drain(&mut outgoing);
    assert!(matches!(&sent[0], DesktopMessage::Reply(reply) if !reply.ok && reply.id == json!(1)));
    assert_eq!(sent[1], DesktopMessage::Reload { reload: true });
    assert_eq!(sent[2], DesktopMessage::Reload { reload: true });
    assert!(matches!(&sent[3], DesktopMessage::Reply(reply) if !reply.ok && reply.id == json!(2)));
    remote.handle(id, hello(VERSION));
    assert!(remote.handle(id, request(3, "get_runs")).is_some());
}

#[test]
fn pings_are_answered_and_ids_come_back_as_they_were_sent() {
    let remote = Remote::default();
    let (id, mut outgoing) = remote.open(caller(Level::View));
    remote.handle(id, serde_json::from_value(json!({ "ping": 42 })).unwrap());
    assert_eq!(
        drain(&mut outgoing),
        vec![DesktopMessage::Pong { pong: json!(42) }]
    );
    remote.handle(id, hello(VERSION));
    let command = remote
        .handle(
            id,
            serde_json::from_value(json!({ "id": "r-1", "cmd": "get_runs" })).unwrap(),
        )
        .unwrap();
    remote.finish(id, &command, Err("No.".into()));
    assert_eq!(
        over_the_channel(&drain(&mut outgoing)[1]),
        json!({ "id": "r-1", "ok": false, "error": "No." })
    );
}

#[test]
fn events_are_numbered_from_1_for_each_connection_that_said_hello() {
    let remote = Remote::default();
    let (first, mut first_out) = remote.open(caller(Level::View));
    let (_second, mut second_out) = remote.open(Caller {
        key: "another".into(),
        ..caller(Level::View)
    });
    remote.handle(first, hello(VERSION));
    drain(&mut first_out);
    remote.send_event("run-changed", &json!({ "a": 1 }));
    remote.send_event("terminal-data", &json!({ "b": 2 }));
    let sent: Vec<Value> = drain(&mut first_out).iter().map(over_the_channel).collect();
    assert_eq!(
        sent,
        vec![
            json!({ "event": "run-changed", "payload": { "a": 1 }, "seq": 1 }),
            json!({ "event": "terminal-data", "payload": { "b": 2 }, "seq": 2 }),
        ]
    );
    assert!(
        drain(&mut second_out).is_empty(),
        "a browser that has not said hello is sent no events"
    );
    assert!(remote.has_connections());
}

#[test]
fn a_lowered_level_applies_to_the_next_command_and_a_removed_browser_is_cut_off() {
    let remote = Remote::default();
    let (id, mut outgoing) = remote.open(caller(Level::Commit));
    let (other, _other_out) = remote.open(Caller {
        key: "another".into(),
        ..caller(Level::View)
    });
    remote.handle(id, hello(VERSION));
    remote.set_level(fixed::PUBLIC_KEY, Level::View);
    assert_eq!(
        remote
            .handle(id, request(1, "git_push"))
            .unwrap()
            .caller
            .level,
        Level::View
    );
    assert!(dispatch::allowed(Level::View, "git_push").is_err());
    drain(&mut outgoing);
    remote.disconnect_browser(fixed::PUBLIC_KEY);
    assert_eq!(remote.handle(id, request(2, "get_runs")), None);
    // What it is sent has ended, which is what ends its connection.
    assert!(matches!(
        outgoing.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
    ));
    assert!(remote.has_connections(), "other browsers stay connected");
    remote.close(other);
    assert!(!remote.has_connections());
}

/// A remote screen's frames, input, opening and closing aren't logged when they work, so the commands that matter
/// stay in the log; a failed one is.
#[test]
fn a_screens_own_commands_stay_out_of_the_log_unless_they_fail() {
    let remote = Remote::default();
    let (id, _outgoing) = remote.open(caller(Level::View));
    remote.handle(id, hello(VERSION));
    let pull = remote.handle(id, request(1, "git_pull")).unwrap();
    remote.finish(id, &pull, Ok(Value::Null));
    for (n, cmd) in ["remote_screen_open", "remote_screen_frame", "remote_screen_input", "remote_screen_frame", "remote_screen_close"].into_iter().enumerate() {
        let command = remote.handle(id, request(n as u64 + 2, cmd)).unwrap();
        remote.finish(id, &command, Ok(Value::Null));
    }
    let failed = remote.handle(id, request(9, "remote_screen_frame")).unwrap();
    remote.finish(id, &failed, Err(String::from("No such screen.")));
    let logged: Vec<String> = remote.log.lock().unwrap().latest().iter().map(|entry| entry.cmd.clone()).collect();
    assert_eq!(logged.len(), 2, "{logged:?}");
    assert!(logged.contains(&String::from("git_pull")) && logged.contains(&String::from("remote_screen_frame")), "{logged:?}");
}

#[test]
fn the_log_records_failures_with_their_reason() {
    let remote = Remote::default();
    let (id, _outgoing) = remote.open(caller(Level::View));
    remote.handle(id, hello(VERSION));
    let command = remote.handle(id, request(1, "git_push")).unwrap();
    remote.finish(
        id,
        &command,
        dispatch::allowed(Level::View, "git_push").map(|_| Value::Null),
    );
    let entry = &remote.log.lock().unwrap().latest()[0];
    assert!(!entry.ok);
    assert!(entry.error.as_ref().unwrap().contains("Commit"));
    assert_eq!(entry.browser_name, "Firefox");
    assert_eq!(entry.browser, fixed::CODE);
}

/// A connection that doesn't take what it's sent has only so much kept for it: past that, events are left out (each
/// still numbered, so it can tell), and sent again once what waited was taken. Replies are never left out.
#[test]
fn events_for_a_connection_that_falls_behind_are_left_out_until_it_catches_up() {
    let remote = Remote::default();
    let (id, mut outgoing) = remote.open(caller(Level::View));
    remote.handle(id, hello(VERSION));
    drain(&mut outgoing);
    let chunk = json!({ "data": "x".repeat(MOST_EVENTS_WAITING / 4) });
    for _ in 0..20 {
        remote.send_event("terminal-data", &chunk);
    }
    let command = remote.handle(id, request(1, "get_runs")).unwrap();
    remote.finish(id, &command, Ok(json!([])));
    let sent = drain(&mut outgoing);
    let events: Vec<u64> = sent.iter().filter_map(|message| match message {
        DesktopMessage::Event { seq, .. } => Some(*seq),
        _ => None,
    }).collect();
    assert_eq!(events, [1, 2, 3, 4], "only what fits waits");
    assert!(matches!(sent.last(), Some(DesktopMessage::Reply(reply)) if reply.ok), "the reply is still sent");
    // Caught up, it's sent events again, numbered after the ones it missed
    remote.send_event("run-changed", &json!({}));
    assert!(matches!(drain(&mut outgoing)[..], [DesktopMessage::Event { seq: 21, .. }]));
}

/// A connection may have only so many commands running at once: another is refused, with a reply saying so, until
/// one ends.
#[test]
fn a_connection_runs_only_so_many_commands_at_once() {
    let remote = Remote::default();
    let (id, mut outgoing) = remote.open(caller(Level::View));
    remote.handle(id, hello(VERSION));
    let running: Vec<Command> = (0..MOST_RUNNING as u64).map(|n| remote.handle(id, request(n, "remote_screen_frame")).expect("room for it")).collect();
    drain(&mut outgoing);
    assert_eq!(remote.handle(id, request(9000, "get_runs")), None);
    let refused = drain(&mut outgoing);
    assert!(matches!(&refused[..], [DesktopMessage::Reply(reply)] if !reply.ok && reply.id == json!(9000) && reply.error.as_deref().is_some_and(|e| e.contains("still running"))), "{refused:?}");
    remote.finish(id, &running[0], Ok(Value::Null));
    assert!(remote.handle(id, request(9001, "get_runs")).is_some(), "room again once one ended");
}

/// A connection that takes none of its replies has only so many kept for it: past that it's ended (a reply can't be
/// left out, as an event can), and the log says why. One that takes them keeps going however many it's sent.
#[test]
fn a_connection_that_takes_none_of_its_replies_is_ended_once_too_many_wait() {
    let remote = Remote::default();
    let (id, mut outgoing) = remote.open(caller(Level::View));
    remote.handle(id, hello(VERSION));
    drain(&mut outgoing);
    let pong = || DesktopMessage::Pong { pong: json!(1) };
    let half = MOST_REPLIES_WAITING / 2 + 1;
    for _ in 0..4 {
        remote.send_counted(id, pong(), half);
        assert_eq!(drain(&mut outgoing).len(), 1, "taken as it's sent");
    }
    remote.send_counted(id, pong(), half);
    remote.send_counted(id, pong(), half);
    assert!(remote.has_connections(), "more than the most waits only now");
    remote.send_counted(id, pong(), 1);
    assert!(!remote.has_connections(), "ended");
    assert_eq!(drain(&mut outgoing).len(), 2, "what waited is still taken");
    assert!(matches!(outgoing.try_recv(), Err(TryRecvError::Disconnected)), "and then nothing: its loop ends");
    let logged = remote.log.lock().unwrap().latest();
    assert_eq!((logged[0].cmd.as_str(), logged[0].ok), ("disconnect", false));
}

/// A connection that takes nothing it's sent still learns it was closed here, whatever waits for it.
#[test]
fn a_connection_closed_while_messages_wait_knows_its_closed() {
    let remote = Remote::default();
    let (id, outgoing) = remote.open(caller(Level::View));
    remote.handle(id, hello(VERSION));
    assert!(!outgoing.closed());
    remote.disconnect_browser(fixed::PUBLIC_KEY);
    assert!(outgoing.closed(), "with the hello's answer still waiting");
}

#[test]
fn one_browser_keeps_only_so_many_connections_its_newest() {
    let remote = Remote::default();
    let (_other, other) = remote.open(Caller { key: "another".into(), ..caller(Level::View) });
    let open: Vec<_> = (0..MOST_CONNECTIONS + 2).map(|_| remote.open(caller(Level::View)).1).collect();
    let ended: Vec<bool> = open.iter().map(Outgoing::closed).collect();
    assert!(ended[..2].iter().all(|ended| *ended) && ended[2..].iter().all(|ended| !ended), "{ended:?}");
    assert!(!other.closed(), "another's stay");
}
