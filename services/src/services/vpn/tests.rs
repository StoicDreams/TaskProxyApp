use super::profile::tests::{aws_profile, sample_key};
use super::test_server::{self, ECHO, ECHO_PORT, Setup};
use super::*;
use crate::datatypes::CurrentProject;
use std::time::Instant;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Retries `check` until it gives an answer, failing after a minute.
async fn until<T>(what: &str, mut check: impl AsyncFnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = check().await {
            return found;
        }
        assert!(started.elapsed() < Duration::from_secs(60), "{what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

struct World {
    app: AppCtx,
    host: crate::app::tests::TestHost,
    server: test_server::Running,
    dir: tempfile::TempDir,
}

/// A project, a profile shaped like AWS Client VPN's pointing at the tests' server on loopback, and the server.
async fn world(password: &str) -> World {
    world_over(password, false).await
}

async fn world_over(password: &str, tcp: bool) -> World {
    let dir = tempfile::tempdir().unwrap();
    let (app, host) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    {
        let mut project = app.state::<CurrentProject>().lock().unwrap();
        project.id = String::from("p1");
        project.path = root.to_string_lossy().to_string();
        project.data.insert(String::from("vpnPassword"), json!(password));
        project.variables = vec![String::from("vpnPassword|secret|")];
    }
    let pki = super::certs::tests::pki("server");
    let text = aws_profile(&pki.ca_pem, &sample_key());
    let setup = Setup {
        tls: test_server::server_tls(&pki, false),
        tls_crypt: super::profile::read(&text).unwrap().tls_crypt,
        username: String::from("pat@corp"),
        password: String::from("right"),
        ekm: true,
        push: String::from("route 10.20.0.0 255.255.0.0,route-gateway 10.8.0.1,topology subnet,ping 10,ping-restart 60,dhcp-option DNS 10.8.0.1,dhcp-option DOMAIN corp.example,ifconfig 10.8.0.2 255.255.255.0"),
        peer_id: 1,
    };
    let names = vec![(String::from("db.corp.example"), ECHO)];
    let server = if tcp { test_server::run_tcp(setup, names).await } else { test_server::run(setup, names).await };
    let text = text.replace("remote cvpn-endpoint-0123456789abcdef.prod.clientvpn.us-east-1.amazonaws.com 443", &format!("remote 127.0.0.1 {}{}", server.port, if tcp { " tcp-client" } else { "" }));
    let file = dir.path().join("corp.ovpn");
    std::fs::write(&file, text).unwrap();
    *host.picked.lock().unwrap() = Some(file);
    World { app, host, server, dir }
}

async fn echo_through(port: u16, text: &[u8]) -> Vec<u8> {
    let mut socket = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    socket.write_all(text).await.unwrap();
    let mut got = vec![0u8; text.len()];
    socket.read_exact(&mut got).await.unwrap();
    got
}

/// The whole way: a profile imported through the file dialog, the password from a secret variable, connecting to an
/// OpenVPN server (tls-crypt, TLS with its own authority, key method 2, PUSH_REPLY, AES-256-GCM, keys from TLS's
/// exporter), then a port forward to a private name (looked up with the VPN's DNS, inside the tunnel) reaching the
/// echo behind it, Task Proxy's own connections sent the same way, and disconnecting.
#[tokio::test(flavor = "multi_thread")]
async fn a_port_forward_reaches_a_private_host_through_the_tunnel() {
    let w = world("right").await;
    let imported = vpn_import(&w.app).await.unwrap();
    assert!(imported["profile"]["summary"].as_str().unwrap().contains("tls-crypt, username and password"), "{imported}");
    assert_eq!(imported["settings"]["profileName"], "corp.ovpn");
    let given = VpnSettings {
        username: String::from("pat@corp"),
        password: String::from("VPN_PASSWORD"),
        forwards: vec![PortForward { id: String::from("f1"), name: String::from("Echo"), local_port: 0, host: String::from("db.corp.example"), port: ECHO_PORT }],
        ..VpnSettings::default()
    };
    vpn_save(&w.app, given).await.unwrap();
    let connected = vpn_connect(&w.app, None, None).await.unwrap();
    assert_eq!(connected["state"], "connected", "{connected}");
    assert_eq!(connected["routes"], json!(["10.20.0.0/16"]));
    assert_eq!(connected["address"], "10.8.0.2/24");
    assert_eq!(w.server.seen.lock().unwrap().credentials, vec![(String::from("pat@corp"), String::from("right"))]);
    // The forward listens once connected
    let port = until("the forward", async || vpn_status(&w.app).await.ok().and_then(|s| s["forwards"][0]["port"].as_u64())).await as u16;
    assert_eq!(echo_through(port, b"hello through the tunnel").await, b"hello through the tunnel");
    assert_eq!(echo_through(port, b"and again").await, b"and again");
    // What the server pushed is kept for next time
    assert_eq!(settings(&w.app).routes, vec![String::from("10.20.0.0/16")]);
    // Task Proxy's own connection to a host the VPN reaches goes through a forward of its own; others go directly
    let (host, own) = through(&w.app, "db.corp.example", ECHO_PORT).await.unwrap().unwrap();
    assert_eq!(host, "127.0.0.1");
    assert_eq!(echo_through(own, b"own").await, b"own");
    assert_eq!(through(&w.app, "db.corp.example", ECHO_PORT).await.unwrap(), Some((host, own)), "the same forward again");
    assert_eq!(through(&w.app, "127.0.0.1", 5432).await.unwrap(), None);
    assert_eq!(through(&w.app, "8.8.8.8", 53).await.unwrap(), None);
    assert_eq!(through(&w.app, "unknown.example.com", 443).await.unwrap(), None, "a name the VPN doesn't know");
    assert!(settings(&w.app).names.contains(&String::from("db.corp.example")));
    // A database query to it is sent to the forward (where the echo answers PostgreSQL's TLS request with nonsense,
    // so it fails at once)
    let root = w.dir.path().join("repo");
    std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
    std::fs::write(root.join(crate::services::databases::DATABASES_FILE), json!({ "connections": [{ "id": "pg", "name": "Orders", "kind": "postgres", "environments": { "*": { "host": "db.corp.example", "port": ECHO_PORT, "tls": "require" } } }] }).to_string()).unwrap();
    w.app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([root.to_string_lossy()]));
    let played = crate::os::play(&w.app);
    let refused = crate::services::databases::db_query(&w.app, String::from("SELECT 1"), None, None, false, false, false).await.unwrap_err();
    assert!(!refused.contains("longer than"), "{refused}");
    assert_eq!(played.connects(), vec![(String::from("127.0.0.1"), own)]);
    // A page's request to it goes to the forward too, still named as written
    let url = format!("https://db.corp.example:{ECHO_PORT}/health");
    played.reply(&url, crate::os::HttpReply { status: 200, ..Default::default() });
    crate::services::page_requests::page_request(&w.app, format!("GET {url}"), None, false).await.unwrap();
    let sent = played.sent();
    assert_eq!(sent.last().map(|s| (s.url.clone(), s.via)), Some((url, Some(std::net::SocketAddr::from(([127, 0, 0, 1], own))))));
    // Its changes were said
    assert!(w.host.events.lock().unwrap().iter().any(|(event, payload, _)| event == CHANGED && payload["state"] == "connected"));
    let off = vpn_disconnect(&w.app).await.unwrap();
    assert_eq!(off["state"], "off");
    until("the server told", async || w.server.seen.lock().unwrap().exited.then_some(())).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(), "the forward stopped listening");
}

/// A host that isn't a name the VPN's DNS can be asked for (a typo, `db..corp.example`) is answered at once, never
/// waited on for good: Task Proxy's own connection to it goes directly, as for a name the VPN doesn't know.
#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_cant_be_looked_up_is_answered_at_once() {
    let w = world("right").await;
    vpn_import(&w.app).await.unwrap();
    vpn_save(&w.app, VpnSettings { username: String::from("pat@corp"), password: String::from("vpnPassword"), ..VpnSettings::default() }).await.unwrap();
    assert_eq!(vpn_connect(&w.app, None, None).await.unwrap()["state"], "connected");
    for bad in ["db..corp.example", &format!("{}.corp.example", "x".repeat(64))] {
        let answered = tokio::time::timeout(Duration::from_secs(60), through(&w.app, bad, 5432)).await;
        assert_eq!(answered.expect("answered, never waited on for good").unwrap(), None, "{bad}");
    }
}

/// A wrong password is refused by the server and said, and nothing stays connected.
#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_password_is_refused() {
    let w = world("wrong").await;
    vpn_import(&w.app).await.unwrap();
    vpn_save(&w.app, VpnSettings { username: String::from("pat@corp"), password: String::from("vpnPassword"), ..VpnSettings::default() }).await.unwrap();
    let refused = vpn_connect(&w.app, None, None).await.unwrap_err();
    assert!(refused.contains("refused the username or password"), "{refused}");
    let status = vpn_status(&w.app).await.unwrap();
    assert_eq!(status["state"], "off");
    assert!(status["message"].as_str().unwrap().contains("refused"), "{status}");
    assert_eq!(w.server.seen.lock().unwrap().refused, 1);
}

/// A password asked each time is given with Connect, never kept.
#[tokio::test(flavor = "multi_thread")]
async fn a_password_asked_each_time_is_given_when_connecting() {
    let w = world("unused").await;
    vpn_import(&w.app).await.unwrap();
    vpn_save(&w.app, VpnSettings { username: String::from("pat@corp"), ..VpnSettings::default() }).await.unwrap();
    let asked = vpn_connect(&w.app, None, None).await.unwrap_err();
    assert!(asked.contains("asks for its password each time"), "{asked}");
    // (A query doesn't connect it either: it says to connect first)
    let query = through(&w.app, "db.corp.example", 5432).await.unwrap_err();
    assert!(query.contains("password each time"), "{query}");
    let connected = vpn_connect(&w.app, Some(String::from("right")), None).await.unwrap();
    assert_eq!(connected["state"], "connected");
    assert!(!settings(&w.app).password.contains("right"));
}

#[tokio::test]
async fn a_profile_task_proxy_cant_use_is_refused_on_import_and_cancel_keeps_what_was() {
    let w = world("right").await;
    let cancelled = {
        *w.host.picked.lock().unwrap() = None;
        vpn_import(&w.app).await.unwrap()
    };
    assert_eq!(cancelled["profile"], Value::Null);
    let saml = w.dir.path().join("saml.ovpn");
    std::fs::write(&saml, "remote a 443\nauth-federate\n<ca>\nx\n</ca>\n").unwrap();
    *w.host.picked.lock().unwrap() = Some(saml);
    assert!(vpn_import(&w.app).await.unwrap_err().contains("SAML"));
    assert!(through(&w.app, "db.corp.example", 5432).await.unwrap().is_none(), "no profile: directly");
}

/// A file too large to be a profile is refused by its size, before it's read (one that isn't text said it couldn't
/// be read, after reading all of it).
#[tokio::test]
async fn a_file_too_large_to_be_a_profile_is_refused_unread() {
    let w = world("right").await;
    let big = w.dir.path().join("video.ovpn");
    std::fs::write(&big, vec![0xffu8; 1024 * 1024 + 1]).unwrap();
    *w.host.picked.lock().unwrap() = Some(big);
    assert!(vpn_import(&w.app).await.unwrap_err().contains("too large"));
}

#[test]
fn a_host_looks_routed_by_last_times_routes_names_and_domains() {
    let mut s = VpnSettings::default();
    assert!(looks_routed(&s, "db.corp.example"), "never connected: try it");
    assert!(!looks_routed(&s, "localhost"));
    assert!(!looks_routed(&s, "127.0.0.1"));
    s.routes = vec![String::from("10.20.0.0/16")];
    s.domains = vec![String::from("corp.example")];
    s.names = vec![String::from("orders.internal")];
    assert!(looks_routed(&s, "10.20.3.4"));
    assert!(!looks_routed(&s, "10.21.3.4"));
    assert!(looks_routed(&s, "db.corp.example"));
    assert!(looks_routed(&s, "ORDERS.internal"));
    assert!(!looks_routed(&s, "github.com"));
    s.everything = true;
    assert!(looks_routed(&s, "github.com"));
}

/// New keys the server asks for mid-session keep the forward working, and the server ending the session is said.
#[tokio::test(flavor = "multi_thread")]
async fn new_keys_keep_it_going_and_the_servers_end_is_said() {
    let w = world("right").await;
    vpn_import(&w.app).await.unwrap();
    let forward = PortForward { id: String::from("f1"), name: String::from("Echo"), local_port: 0, host: ECHO.to_string(), port: ECHO_PORT };
    vpn_save(&w.app, VpnSettings { username: String::from("pat@corp"), password: String::from("vpnPassword"), forwards: vec![forward], ..VpnSettings::default() }).await.unwrap();
    vpn_connect(&w.app, None, None).await.unwrap();
    let port = until("the forward", async || vpn_status(&w.app).await.ok().and_then(|s| s["forwards"][0]["port"].as_u64())).await as u16;
    assert_eq!(echo_through(port, b"before").await, b"before");
    w.server.ask.send(test_server::Ask::Renew).unwrap();
    until("new keys", async || (w.server.seen.lock().unwrap().keys_made == 2).then_some(())).await;
    assert_eq!(echo_through(port, b"after new keys").await, b"after new keys");
    w.server.ask.send(test_server::Ask::Say(String::from("HALT"))).unwrap();
    let ended = until("ended", async || vpn_status(&w.app).await.ok().filter(|s| s["state"] == "off")).await;
    assert_eq!(ended["message"], "The server ended the session.");
    assert!(w.host.events.lock().unwrap().iter().any(|(event, payload, _)| event == CHANGED && payload["message"] == "The server ended the session."));
}

/// Over TCP (`proto tcp-client`), each packet framed by its length, the same tunnel carries a forward.
#[tokio::test(flavor = "multi_thread")]
async fn it_connects_over_tcp_too() {
    let w = world_over("right", true).await;
    vpn_import(&w.app).await.unwrap();
    let forward = PortForward { id: String::from("f1"), name: String::from("Echo"), local_port: 0, host: String::from("db.corp.example"), port: ECHO_PORT };
    vpn_save(&w.app, VpnSettings { username: String::from("pat@corp"), password: String::from("vpnPassword"), forwards: vec![forward], ..VpnSettings::default() }).await.unwrap();
    let connected = vpn_connect(&w.app, None, None).await.unwrap();
    assert_eq!(connected["profile"]["proto"], "TCP");
    let port = until("the forward", async || vpn_status(&w.app).await.ok().and_then(|s| s["forwards"][0]["port"].as_u64())).await as u16;
    assert_eq!(echo_through(port, b"over tcp").await, b"over tcp");
}

/// A browser can't change the project's VPN settings (where it connects, which ports open here).
#[test]
fn a_browser_cant_change_the_vpn() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let set = crate::services::shared_data::DataPatch { set: HashMap::from([(String::from(SETTINGS_KEY), json!({}))]), ..Default::default() };
    assert!(crate::remote::dispatch::check_project_patch(&app, &set).unwrap_err().contains("VPN"));
    let removed = crate::services::shared_data::DataPatch { remove: vec![String::from(SETTINGS_KEY)], ..Default::default() };
    assert!(crate::remote::dispatch::check_project_patch(&app, &removed).is_err());
    let other = crate::services::shared_data::DataPatch { set: HashMap::from([(String::from("dbPassword"), json!("x"))]), ..Default::default() };
    assert!(crate::remote::dispatch::check_project_patch(&app, &other).is_ok());
}

/// Idle minutes too many to count in seconds (`vpn_save` takes any number) are waited for as long as can be counted,
/// never an overflow multiplying them.
#[test]
fn idle_minutes_too_many_to_count_never_overflow() {
    assert_eq!(idle_for(15), Duration::from_secs(15 * 60));
    assert_eq!(idle_for(u64::MAX), Duration::from_secs(u64::MAX));
}

/// Removing the profile while an older save of it (an import) is still writing waits for it, so the removal is what's
/// left: written at once, the import landing after it put the removed profile back.
#[tokio::test]
async fn removing_the_profile_lands_after_an_older_save_of_it() {
    let w = world("right").await;
    vpn_import(&w.app).await.unwrap();
    let project = open_project(&w.app).unwrap();
    let file: &'static str = Box::leak(profile_file(&project).into_boxed_str());
    let older = {
        let app = w.app.clone();
        async move {
            crate::appdata::save_json_to_local_storage("VPN profile", &app, json!({ "profile": "older" }).to_string(), file).await.unwrap();
        }
    };
    let removed = {
        let app = w.app.clone();
        async move { vpn_remove_profile(&app).await }
    };
    crate::appdata::tests::lands_after_an_older_save(&w.app, file, older, removed).await.unwrap();
    assert_eq!(read_profile_text(&w.app, &project).await.unwrap(), None, "the removal is what's left");
}
