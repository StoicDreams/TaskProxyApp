//! Ollama on this computer: whether it's installed and running, and its version; the steps that install or update it
//! (run in Terminals, as language packs' are); starting it; and its models: listed with what `/api/show`
//! says of each, pulled with progress and cancelled, deleted, loaded ones unloaded, and how long one stays loaded after
//! its last request (`app-ollama-keep-alive`).
//!
//! Everything goes to Ollama's own API on this computer (`http://127.0.0.1:11434`). Nothing here reaches the internet
//! but the model catalog (`ollama_catalog.rs`): pulls are Ollama's own downloads.
//!
//! How long a model stays loaded is applied where it really works: Ollama keeps a model for the `keep_alive` of the
//! last request that used it, so Task Proxy's own requests carry it (`ai.rs` asks Ollama's `/api/chat`), a change is
//! applied to the models loaded now (an empty `/api/generate` with it), and Ollama started by Task Proxy gets it as
//! `OLLAMA_KEEP_ALIVE`, for other programs' requests too.

use super::languages::{PackStep, find_program, run_check};
use crate::prelude::*;
use serde_json::json;
use std::sync::LazyLock;

#[path = "ollama_catalog.rs"]
mod catalog;
#[path = "ollama_fit.rs"]
pub(crate) mod fit;

/// Where Ollama listens unless told otherwise.
pub(crate) const DEFAULT_BASE: &str = "http://127.0.0.1:11434";
/// How long a model stays loaded after its last request, in app data: a duration Ollama reads (`5m`, `1h`), `0` to
/// unload at once, or `-1` to keep it until Ollama stops.
pub const KEEP_ALIVE_KEY: &str = "app-ollama-keep-alive";
/// Ollama's own default.
pub const DEFAULT_KEEP_ALIVE: &str = "5m";
/// What the most a pull's or a list's answer may be, so a broken server can't fill the memory.
const BODY_LIMIT: usize = 16 * 1024 * 1024;
/// The instructions and the answer's share of a model's context, in tokens.
const ROOM_FOR_ANSWER: u64 = 4096;
/// Characters of code to a token, on the low side, so what's sent fits.
const CHARS_PER_TOKEN: u64 = 3;
/// The most characters suggested for a model on this computer, however long its context: more is slow there.
const MOST_SUGGESTED: u64 = 120_000;
const LEAST_CHARS: u64 = 2_000;

static CLIENT: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
    crate::common::use_tls();
    // (Only this computer is asked, never through a proxy)
    reqwest::Client::builder().user_agent("TaskProxy").no_proxy().build().ok()
});

fn client() -> Result<&'static reqwest::Client, String> {
    CLIENT.as_ref().ok_or_else(|| String::from("Task Proxy could not start its web client."))
}

/// Ollama's state in the app: where it listens, the pulls going, and made-up answers for recordings.
pub(crate) struct OllamaState {
    base: Mutex<String>,
    pulls: Mutex<HashMap<String, Pull>>,
    /// Set only by `shell_view::testing::show_ollama`: Ollama, its models and this computer as a recording shows them.
    shown: Mutex<Option<Shown>>,
}

/// Where a test's Ollama is unless the test serves one: an address nothing answers at, so no test reaches an Ollama
/// running on the computer.
const PLAYED_BASE: &str = "http://127.0.0.1:0";

impl Default for OllamaState {
    fn default() -> Self {
        let base = if crate::os::played_by_default() { PLAYED_BASE } else { DEFAULT_BASE };
        OllamaState { base: Mutex::new(String::from(base)), pulls: Mutex::default(), shown: Mutex::default() }
    }
}

impl OllamaState {
    fn base(&self) -> String {
        self.base.lock().map(|b| b.clone()).unwrap_or_else(|_| String::from(DEFAULT_BASE))
    }
    fn shown(&self) -> Option<Shown> {
        self.shown.lock().ok().and_then(|s| s.clone())
    }
}

struct Pull {
    /// Which pull of its model this is, so a pull that ends forgets only itself, never one started after it.
    id: u64,
    progress: PullProgress,
    stop: Option<tokio::task::AbortHandle>,
}

/// The pulls started, numbered.
static PULLS_STARTED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Forgets pull `id` of `model`, once it ended: one cancelled and started again is another pull, kept.
fn forget_pull(state: &OllamaState, model: &str, id: u64) {
    if let Ok(mut pulls) = state.pulls.lock()
        && pulls.get(model).is_some_and(|pull| pull.id == id)
    {
        pulls.remove(model);
    }
}

/// A pull's progress, as `ollama-pull` events and `ollama_pulls` say it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PullProgress {
    pub model: String,
    /// What it's doing, in words.
    pub phase: String,
    pub completed: u64,
    pub total: u64,
    pub done: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub cancelled: bool,
}

/// A model name Ollama takes, such as `qwen2.5-coder:7b` or `hf.co/user/repo:Q4_K_M`.
pub(crate) fn valid_model_name(name: &str) -> Result<String, String> {
    static NAME: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._\-/:]{0,199}$").expect("a valid pattern"));
    let name = name.trim();
    if NAME.is_match(name) && !name.contains("..") {
        Ok(name.to_string())
    } else {
        Err(format!("\"{name}\" isn't a model name. Type one as Ollama's library names it, such as qwen2.5-coder:7b."))
    }
}

/// A keep-alive as Ollama's JSON reads it: a number of seconds (negative to keep it loaded), or a duration such as
/// `30m`. Anything else is Ollama's default.
pub(crate) fn keep_alive_json(value: &str) -> Value {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<i64>() {
        return Value::from(seconds);
    }
    if valid_keep_alive(value) { Value::from(value) } else { Value::from(DEFAULT_KEEP_ALIVE) }
}

/// A duration Ollama reads: whole numbers with `s`, `m` or `h`, such as `90s`, `1h30m`, or a number of seconds.
pub(crate) fn valid_keep_alive(value: &str) -> bool {
    static DURATION: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^(-?\d{1,6}|(\d{1,4}h)?(\d{1,4}m)?(\d{1,6}s)?)$").expect("a valid pattern"));
    !value.is_empty() && DURATION.is_match(value)
}

/// The keep-alive chosen in app data, which Task Proxy's own requests to Ollama carry.
pub(crate) fn keep_alive_of(app: &AppCtx) -> String {
    crate::shell_view::app_value(app, KEEP_ALIVE_KEY).as_str().filter(|v| valid_keep_alive(v)).unwrap_or(DEFAULT_KEEP_ALIVE).to_string()
}

/* ---- Context length and limits ---- */

/// The most characters suggested for a model whose context is `tokens` long: what fits beside the instructions and the
/// answer, at most `MOST_SUGGESTED`. Settings' AI tab shows it as the model's suggestion.
pub fn chars_for_context(tokens: u64) -> u64 {
    (tokens.saturating_sub(ROOM_FOR_ANSWER) * CHARS_PER_TOKEN).clamp(LEAST_CHARS, MOST_SUGGESTED)
}

/// What a model on this computer with a context of `tokens` is suggested: its name and limits.
pub fn suggestion_for_context(tokens: u64) -> (String, u64, u64) {
    let shown = if tokens >= 1024 { format!("{}K", tokens / 1024) } else { tokens.to_string() };
    (format!("Its own context ({shown} tokens, on your computer)"), 300, chars_for_context(tokens))
}

/// The context Task Proxy asks Ollama to run a model with, to read `chars` characters and answer: as much as needed,
/// in whole kilotokens, never more than the model reads. The same for every request with the same limit, so Ollama
/// doesn't load the model again for each.
pub(crate) fn context_for(chars: usize, model_context: u64) -> u64 {
    let wanted = (chars as u64).div_ceil(CHARS_PER_TOKEN) + ROOM_FOR_ANSWER;
    wanted.div_ceil(1024).saturating_mul(1024).clamp(2048, model_context.max(2048))
}

/// A model's context length in `/api/show`'s `model_info`: `<architecture>.context_length`.
pub(crate) fn context_length_of(show: &Value) -> Option<u64> {
    let info = show.get("model_info")?.as_object()?;
    let arch = info.get("general.architecture").and_then(Value::as_str);
    arch.and_then(|arch| info.get(&format!("{arch}.context_length")))
        .or_else(|| info.iter().find(|(key, _)| key.ends_with(".context_length")).map(|(_, v)| v))
        .and_then(Value::as_u64)
}

/// The address of Ollama's own API for an OpenAI-compatible address of it, such as `http://localhost:11434/v1`.
pub(crate) fn api_of(base_url: &str) -> Option<String> {
    let url = reqwest::Url::parse(base_url.trim_end_matches('/')).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.path().trim_end_matches('/') != "/v1" || url.query().is_some() {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

/// Whether `base_url` is Ollama at `base`, the one on this computer.
pub(crate) fn is_this_ollama(base_url: &str, base: &str) -> bool {
    let local = |url: &str| {
        reqwest::Url::parse(url).ok().map(|url| {
            let host = url.host_str().unwrap_or_default().to_string();
            let host = if matches!(host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "::1") { String::from("local") } else { host };
            (host, url.port_or_known_default())
        })
    };
    api_of(base_url).is_some_and(|api| local(&api).is_some() && local(&api) == local(base))
}

/// Each model's context length, when `base_url` is an Ollama's: asked of its own API (no key is sent). A server that
/// isn't Ollama's is left as it is.
pub(crate) async fn context_lengths(base_url: &str, models: &[String]) -> HashMap<String, u64> {
    let mut found = HashMap::new();
    let Some(api) = api_of(base_url) else { return found };
    if version_of(&api).await.is_err() {
        return found;
    }
    for model in models {
        if let Ok(show) = show(&api, model).await
            && let Some(length) = context_length_of(&show)
        {
            found.insert(model.clone(), length);
        }
    }
    found
}

/* ---- Asking Ollama ---- */

async fn read_json(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    let mut response = response;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|err| format!("Ollama stopped answering: {}", err.without_url()))? {
        if body.len() + chunk.len() > BODY_LIMIT {
            return Err(String::from("Ollama's answer was too large to read."));
        }
        body.extend_from_slice(&chunk);
    }
    let json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if !status.is_success() {
        let said = json["error"].as_str().map(String::from).unwrap_or_else(|| String::from_utf8_lossy(&body).chars().take(300).collect());
        return Err(format!("Ollama answered {status}. {said}").trim().to_string());
    }
    Ok(json)
}

fn unreachable(err: reqwest::Error) -> String {
    if err.is_connect() {
        String::from("Ollama isn't running.")
    } else if err.is_timeout() {
        String::from("Ollama took too long to answer.")
    } else {
        format!("Ollama can't be reached: {}", crate::common::with_causes(&err.without_url()))
    }
}

async fn get(base: &str, path: &str, timeout: Duration) -> Result<Value, String> {
    let response = client()?.get(format!("{base}{path}")).timeout(timeout).send().await.map_err(unreachable)?;
    read_json(response).await
}

async fn post(base: &str, path: &str, body: Value, timeout: Duration) -> Result<Value, String> {
    let response = client()?.post(format!("{base}{path}")).json(&body).timeout(timeout).send().await.map_err(unreachable)?;
    read_json(response).await
}

async fn version_of(base: &str) -> Result<String, String> {
    let json = get(base, "/api/version", Duration::from_secs(3)).await?;
    json["version"].as_str().map(String::from).ok_or_else(|| String::from("That server isn't Ollama."))
}

async fn show(base: &str, model: &str) -> Result<Value, String> {
    post(base, "/api/show", json!({ "model": model }), Duration::from_secs(15)).await
}

/* ---- Status ---- */

/// Whether Ollama is installed and running, its version, and the steps for this computer.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OllamaStatus {
    /// Where its program is, when it's installed.
    pub installed: Option<String>,
    pub version: Option<String>,
    pub running: bool,
    pub install: Vec<PackStep>,
    pub update: Vec<PackStep>,
    /// The steps that start it, when it's a service Task Proxy can't start itself; empty when Start does.
    pub start: Vec<PackStep>,
    pub keep_alive: String,
    pub os: String,
}

fn step(title: &str, command: &str) -> PackStep {
    PackStep { title: title.to_string(), command: command.to_string() }
}

/// macOS's install: the app is copied out of its disk image with ditto, which keeps the bundle as it was signed
/// (Copy-Item lost its links and attributes, so macOS called the app damaged, 2026-12-09), into a folder beside the
/// one installed, and checked, before the installed one is touched. The installed one is moved aside, not removed,
/// and put back when the new one can't take its place, so a failed download, mount or copy never leaves Ollama
/// missing or half copied. Every path is the run's own, and every program's exit is checked.
const MACOS_APP: &str = r#"$ErrorActionPreference = 'Stop'
$run = [guid]::NewGuid().ToString('N')
$work = Join-Path ([IO.Path]::GetTempPath()) "taskproxy-ollama-$run"
$mount = Join-Path $work 'mount'
$dmg = Join-Path $work 'Ollama.dmg'
$app = '/Applications/Ollama.app'
$staged = "/Applications/.Ollama-new-$run.app"
$old = "/Applications/.Ollama-old-$run.app"
New-Item -ItemType Directory -Path $mount | Out-Null
try {
    Invoke-WebRequest https://ollama.com/download/Ollama.dmg -OutFile $dmg
    hdiutil attach $dmg -nobrowse -readonly -mountpoint $mount
    if ($LASTEXITCODE) { throw "Ollama's disk image couldn't be opened, so the Ollama installed was left as it was." }
    try {
        ditto (Join-Path $mount 'Ollama.app') $staged
        if ($LASTEXITCODE) { throw "Ollama.app couldn't be copied from its disk image, so the Ollama installed was left as it was." }
    } finally {
        hdiutil detach $mount -quiet
        if ($LASTEXITCODE) { Write-Warning "Ollama's disk image is still open at $mount." }
    }
    if (-not (Test-Path (Join-Path $staged 'Contents/Info.plist'))) { throw "The Ollama.app copied isn't whole, so the Ollama installed was left as it was." }
    codesign --verify --strict $staged
    if ($LASTEXITCODE) { throw "The Ollama.app downloaded isn't signed as it should be, so the Ollama installed was left as it was." }
    Get-Process -Name Ollama -ErrorAction SilentlyContinue | Stop-Process -Force
    if (Test-Path $app) { Move-Item -LiteralPath $app -Destination $old }
    try {
        Move-Item -LiteralPath $staged -Destination $app
    } catch {
        if (Test-Path $old) { Move-Item -LiteralPath $old -Destination $app }
        throw
    }
    if (Test-Path $old) { Remove-Item -LiteralPath $old -Recurse -Force -ErrorAction Continue }
} finally {
    if (Test-Path $staged) { Remove-Item -LiteralPath $staged -Recurse -Force -ErrorAction Continue }
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction Continue
}
open -a Ollama
if ($LASTEXITCODE) { throw 'Ollama was installed but couldn''t be opened. Open it from Applications.' }"#;

/// Ollama's official installs: its install script on Linux, its app on macOS, and its installer through winget on
/// Windows. Updating is installing again.
pub(crate) fn install_steps(os: &str) -> (Vec<PackStep>, Vec<PackStep>) {
    match os {
        "windows" => (
            vec![step("Install Ollama with winget", "winget install --exact --id Ollama.Ollama")],
            vec![step("Update Ollama with winget", "winget upgrade --exact --id Ollama.Ollama")],
        ),
        "macos" => (
            vec![step("Download Ollama's app into Applications and open it", MACOS_APP)],
            vec![step("Download Ollama's newest app into Applications and open it", MACOS_APP)],
        ),
        _ => {
            let script = "sh -c \"curl -fsSL https://ollama.com/install.sh | sh\"";
            (vec![step("Install Ollama with its install script", script)], vec![step("Update Ollama with its install script", script)])
        }
    }
}

/// Where Ollama's program may be besides the PATH.
fn ollama_paths() -> Vec<String> {
    ["~/AppData/Local/Programs/Ollama/ollama", "/usr/local/bin/ollama", "/opt/homebrew/bin/ollama", "/Applications/Ollama.app/Contents/Resources/ollama"]
        .map(String::from)
        .to_vec()
}

/// The service Ollama's Linux install script sets up, which runs as its own user with its own models: started with
/// systemd, never as `ollama serve` here, which would keep models elsewhere.
const LINUX_SERVICE: &str = "/etc/systemd/system/ollama.service";

/// The version in what `ollama --version` says, such as "ollama version is 0.12.3" or, without a server, "Warning:
/// client version is 0.12.3".
pub(crate) fn version_in(text: &str) -> Option<String> {
    static VERSION: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(\d+\.\d+\.\d+[\w.\-]*)").expect("a valid pattern"));
    text.lines().rev().find_map(|line| VERSION.captures(line).map(|c| c[1].to_string()))
}

pub(crate) async fn ollama_status(app: AppCtx) -> Result<OllamaStatus, String> {
    let keep_alive = keep_alive_of(&app);
    let state = app.state::<OllamaState>();
    let system = std::env::consts::OS.to_string();
    let (install, update) = install_steps(&system);
    if let Some(shown) = state.shown() {
        return Ok(OllamaStatus { installed: shown.installed.then(|| String::from("/usr/local/bin/ollama")), version: shown.installed.then(|| shown.version.clone()), running: shown.running, install, update, start: Vec::new(), keep_alive, os: system });
    }
    let base = state.base();
    let running = version_of(&base).await;
    let os = crate::os::of(&app);
    let looking = os.clone();
    let found = task::spawn_blocking(move || find_program(looking.as_ref(), "ollama", &ollama_paths())).await.map_err(|err| err.to_string())?;
    let version = match (&running, &found) {
        (Ok(version), _) => Some(version.clone()),
        (Err(_), Some(program)) => {
            let (program, os) = (program.clone(), os.clone());
            task::spawn_blocking(move || {
                let said = run_check(os.as_ref(), &program, &[String::from("--version")], "ollama");
                version_in(&said.unwrap_or_else(|err| err))
            })
            .await
            .unwrap_or_default()
        }
        _ => None,
    };
    let start = if system == "linux" && found.is_some() && os.exists(Path::new(LINUX_SERVICE)) {
        vec![step("Start Ollama's service", "sudo systemctl start ollama")]
    } else {
        Vec::new()
    };
    Ok(OllamaStatus { installed: found.map(|p| p.to_string_lossy().into_owned()), version, running: running.is_ok(), install, update, start, keep_alive, os: system })
}

/// Starts Ollama, installed but not running, with the user's environment and the keep-alive chosen, and waits for it
/// to answer.
pub(crate) async fn ollama_start(app: AppCtx) -> Result<OllamaStatus, String> {
    let keep_alive = keep_alive_of(&app);
    let state = app.state::<OllamaState>();
    if state.shown().is_some() {
        if let Ok(mut shown) = state.shown.lock()
            && let Some(shown) = shown.as_mut()
        {
            shown.running = true;
        }
        crate::events::send(&app, "ollama-changed", json!({}));
        return ollama_status(app).await;
    }
    let base = state.base();
    if version_of(&base).await.is_ok() {
        return ollama_status(app).await;
    }
    let os = crate::os::of(&app);
    let looking = os.clone();
    let program = task::spawn_blocking(move || find_program(looking.as_ref(), "ollama", &ollama_paths()))
        .await
        .map_err(|err| err.to_string())?
        .ok_or_else(|| String::from("Ollama isn't installed. Install it with the steps above first."))?;
    task::spawn_blocking(move || {
        let spec = if cfg!(target_os = "macos") && os.exists(Path::new("/Applications/Ollama.app")) {
            crate::os::Spec::new("open").args(["-a", "Ollama"])
        } else {
            crate::os::Spec::new(program.to_string_lossy()).arg("serve").env("OLLAMA_KEEP_ALIVE", &keep_alive)
        };
        // In its own group, so it carries on when Task Proxy closes.
        let mut started = os.start_blocking(&spec.own_group()).map_err(|err| format!("Ollama couldn't be started: {err}"))?;
        // (Waited for on a thread of its own, so it's never left a zombie)
        std::thread::spawn(move || started.process.wait());
        Ok::<_, String>(())
    })
    .await
    .map_err(|err| err.to_string())??;
    for _ in 0..60 {
        if version_of(&base).await.is_ok() {
            crate::events::send(&app, "ollama-changed", json!({}));
            return ollama_status(app).await;
        }
        sleep(Duration::from_millis(250)).await;
    }
    Err(String::from("Ollama was started but hasn't answered yet. Check again in a moment."))
}

/* ---- Models ---- */

/// A model pulled, as `/api/tags` and `/api/show` say it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct LocalModel {
    pub name: String,
    pub size: u64,
    pub digest: String,
    pub modified: String,
    pub family: String,
    pub parameters: String,
    pub quantization: String,
    pub context_length: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelList {
    pub models: Vec<LocalModel>,
    /// The disk space they take, together.
    pub disk_used: u64,
}

/// The models in `/api/tags`' answer, without their context length.
pub(crate) fn models_in(tags: &Value) -> Vec<LocalModel> {
    let mut models: Vec<LocalModel> = tags["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let details = &m["details"];
            Some(LocalModel {
                name: m["name"].as_str().or(m["model"].as_str())?.to_string(),
                size: m["size"].as_u64().unwrap_or_default(),
                digest: m["digest"].as_str().unwrap_or_default().to_string(),
                modified: m["modified_at"].as_str().unwrap_or_default().to_string(),
                family: details["family"].as_str().unwrap_or_default().to_string(),
                parameters: details["parameter_size"].as_str().unwrap_or_default().to_string(),
                quantization: details["quantization_level"].as_str().unwrap_or_default().to_string(),
                context_length: None,
            })
        })
        .collect();
    models.sort_by(|a, b| a.name.cmp(&b.name));
    models
}

async fn list_at(base: &str) -> Result<ModelList, String> {
    let mut models = models_in(&get(base, "/api/tags", Duration::from_secs(15)).await?);
    for model in &mut models {
        if let Ok(show) = show(base, &model.name).await {
            model.context_length = context_length_of(&show);
        }
    }
    let disk_used = models.iter().map(|m| m.size).sum();
    Ok(ModelList { models, disk_used })
}

pub(crate) async fn ollama_models(app: AppCtx) -> Result<ModelList, String> {
    let state = app.state::<OllamaState>();
    if let Some(shown) = state.shown() {
        return Ok(ModelList { disk_used: shown.models.iter().map(|m| m.size).sum(), models: shown.models });
    }
    list_at(&state.base()).await
}

/// A model loaded now, as `/api/ps` says it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct LoadedModel {
    pub name: String,
    /// The memory it takes, and how much of it is graphics memory.
    pub size: u64,
    pub size_vram: u64,
    /// When Ollama unloads it, unless it's used again.
    pub expires_at: String,
    pub context_length: Option<u64>,
}

pub(crate) fn loaded_in(ps: &Value) -> Vec<LoadedModel> {
    ps["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| {
            Some(LoadedModel {
                name: m["name"].as_str().or(m["model"].as_str())?.to_string(),
                size: m["size"].as_u64().unwrap_or_default(),
                size_vram: m["size_vram"].as_u64().unwrap_or_default(),
                expires_at: m["expires_at"].as_str().unwrap_or_default().to_string(),
                context_length: m["context_length"].as_u64(),
            })
        })
        .collect()
}

pub(crate) async fn ollama_loaded(app: AppCtx) -> Result<Vec<LoadedModel>, String> {
    let state = app.state::<OllamaState>();
    if let Some(shown) = state.shown() {
        return Ok(shown.loaded);
    }
    Ok(loaded_in(&get(&state.base(), "/api/ps", Duration::from_secs(10)).await?))
}

/// Unloads a model now.
pub(crate) async fn ollama_unload(app: AppCtx, model: String) -> Result<(), String> {
    let model = valid_model_name(&model)?;
    let state = app.state::<OllamaState>();
    if state.shown().is_some() {
        if let Ok(mut shown) = state.shown.lock()
            && let Some(shown) = shown.as_mut()
        {
            shown.loaded.retain(|m| m.name != model);
        }
    } else {
        post(&state.base(), "/api/generate", json!({ "model": model, "keep_alive": 0 }), Duration::from_secs(30)).await?;
    }
    crate::events::send(&app, "ollama-changed", json!({}));
    Ok(())
}

/// Deletes a pulled model, and offers the models left in AI settings.
pub(crate) async fn ollama_delete(app: AppCtx, model: String) -> Result<(), String> {
    let model = valid_model_name(&model)?;
    let state = app.state::<OllamaState>();
    if state.shown().is_some() {
        if let Ok(mut shown) = state.shown.lock()
            && let Some(shown) = shown.as_mut()
        {
            shown.models.retain(|m| m.name != model);
            shown.loaded.retain(|m| m.name != model);
        }
    } else {
        let response = client()?
            .delete(format!("{}/api/delete", state.base()))
            .json(&json!({ "model": model }))
            .timeout(Duration::from_secs(60))
            .send()
            .await
            .map_err(unreachable)?;
        read_json(response).await?;
    }
    super::ai::refresh_ollama_providers(&app, &state.base()).await;
    crate::events::send(&app, "ollama-changed", json!({}));
    Ok(())
}

/// Applies how long a model stays loaded after its last request to the models loaded now. (The window saves it in
/// app data, where Task Proxy's own requests read it.)
pub(crate) async fn ollama_keep_alive(app: AppCtx, value: String) -> Result<(), String> {
    let value = value.trim().to_string();
    if !valid_keep_alive(&value) {
        return Err(format!("\"{value}\" isn't a time Ollama reads, such as 5m or 1h."));
    }
    let state = app.state::<OllamaState>();
    if state.shown().is_some() {
        return Ok(());
    }
    let base = state.base();
    let Ok(ps) = get(&base, "/api/ps", Duration::from_secs(10)).await else { return Ok(()) };
    for model in loaded_in(&ps) {
        post(&base, "/api/generate", json!({ "model": model.name, "keep_alive": keep_alive_json(&value) }), Duration::from_secs(30)).await?;
    }
    crate::events::send(&app, "ollama-changed", json!({}));
    Ok(())
}

/* ---- Pulls ---- */

/// What a line of `/api/pull`'s stream says it's doing, in words.
pub(crate) fn phase_of(status: &str) -> String {
    let phase = match status {
        "pulling manifest" => "Starting",
        "verifying sha256 digest" => "Checking the download",
        "writing manifest" | "removing any unused layers" | "removing unused layers" => "Finishing",
        "success" => "Done",
        s if s.starts_with("pulling ") || s.starts_with("downloading ") => "Downloading",
        other => other,
    };
    phase.to_string()
}

/// Reads `/api/pull`'s lines into the pull's progress: each layer's bytes added up.
#[derive(Default)]
pub(crate) struct PullReader {
    layers: Vec<(String, u64, u64)>,
    partial: Vec<u8>,
}

impl PullReader {
    /// Reads a chunk of the stream, telling `progress` of each whole line. Ollama's error ends it.
    pub(crate) fn read(&mut self, chunk: &[u8], progress: &mut PullProgress) -> Result<(), String> {
        self.partial.extend_from_slice(chunk);
        while let Some(end) = self.partial.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=end).collect();
            let Ok(json) = serde_json::from_slice::<Value>(&line) else { continue };
            if let Some(error) = json["error"].as_str() {
                return Err(error.to_string());
            }
            let status = json["status"].as_str().unwrap_or_default();
            if let Some(digest) = json["digest"].as_str() {
                let total = json["total"].as_u64().unwrap_or_default();
                let completed = json["completed"].as_u64().unwrap_or_default();
                match self.layers.iter_mut().find(|(d, ..)| d == digest) {
                    Some(layer) => *layer = (digest.to_string(), completed.max(layer.1), total.max(layer.2)),
                    None => self.layers.push((digest.to_string(), completed, total)),
                }
            }
            progress.phase = phase_of(status);
            progress.total = self.layers.iter().map(|l| l.2).sum();
            progress.completed = self.layers.iter().map(|l| l.1.min(l.2)).sum();
            if status == "success" {
                progress.done = true;
                progress.completed = progress.total;
            }
        }
        // (A line never ended: a broken server can't fill the memory)
        if self.partial.len() > BODY_LIMIT {
            return Err(String::from("Ollama's answer was too large to read."));
        }
        Ok(())
    }
}

fn tell(app: &AppCtx, progress: &PullProgress) {
    if let Ok(mut pulls) = app.state::<OllamaState>().pulls.lock()
        && let Some(pull) = pulls.get_mut(&progress.model)
    {
        pull.progress = progress.clone();
    }
    crate::events::send(app, "ollama-pull", progress);
}

/// Pulls from `base`, telling its progress as it goes.
async fn pull_from(app: &AppCtx, base: &str, model: &str) -> Result<(), String> {
    let mut response = client()?
        .post(format!("{base}/api/pull"))
        .json(&json!({ "model": model, "stream": true }))
        .send()
        .await
        .map_err(unreachable)?;
    if !response.status().is_success() {
        return read_json(response).await.map(|_| ());
    }
    let mut reader = PullReader::default();
    let mut progress = PullProgress { model: model.to_string(), phase: String::from("Starting"), ..Default::default() };
    let mut last = std::time::Instant::now();
    while let Some(chunk) = response.chunk().await.map_err(|err| format!("Ollama stopped answering: {}", err.without_url()))? {
        reader.read(&chunk, &mut progress)?;
        // (A few times a second at most)
        if progress.done || last.elapsed() >= Duration::from_millis(200) {
            last = std::time::Instant::now();
            tell(app, &progress);
        }
    }
    reader.read(b"\n", &mut progress)?;
    if !progress.done {
        return Err(String::from("Ollama stopped before the model was pulled."));
    }
    Ok(())
}

/// A recording's pull: progress in steps, then the model is there.
async fn play_pull(app: &AppCtx, model: &str) -> Result<(), String> {
    let listed = catalog::built_in().into_iter().find(|m| m.name == model);
    let size = listed.as_ref().map(|m| m.size).unwrap_or(4_683_000_000);
    let pace = app.state::<OllamaState>().shown().and_then(|s| s.pace_ms).unwrap_or(150);
    for step in 0..=20u64 {
        let progress = PullProgress { model: model.to_string(), phase: String::from(if step < 20 { "Downloading" } else { "Done" }), completed: size * step / 20, total: size, done: step == 20, ..Default::default() };
        tell(app, &progress);
        if step < 20 {
            sleep(Duration::from_millis(pace)).await;
        }
    }
    if let Ok(mut shown) = app.state::<OllamaState>().shown.lock()
        && let Some(shown) = shown.as_mut()
        && !shown.models.iter().any(|m| m.name == model)
    {
        shown.models.push(LocalModel {
            name: model.to_string(),
            size,
            family: model.split([':', '.']).next().unwrap_or_default().to_string(),
            parameters: listed.as_ref().map(|m| m.parameters.clone()).unwrap_or_default(),
            quantization: String::from("Q4_K_M"),
            context_length: listed.map(|m| m.context_length).filter(|c| *c > 0),
            ..Default::default()
        });
        shown.models.sort_by(|a, b| a.name.cmp(&b.name));
    }
    Ok(())
}

/// Starts pulling a model (or pulling it again, which gets its newest version when there is one), in the background:
/// its progress goes out as `ollama-pull`, and once pulled it's offered in AI settings.
pub(crate) fn ollama_pull(app: AppCtx, model: String) -> Result<PullProgress, String> {
    let model = valid_model_name(&model)?;
    let state = app.state::<OllamaState>();
    let mut pulls = state.pulls.lock().map_err(|err| err.to_string())?;
    if let Some(going) = pulls.get(&model).filter(|p| p.stop.is_some()) {
        return Ok(going.progress.clone());
    }
    let progress = PullProgress { model: model.clone(), phase: String::from("Starting"), ..Default::default() };
    let id = PULLS_STARTED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    pulls.insert(model.clone(), Pull { id, progress: progress.clone(), stop: None });
    let (worker, name) = (app.clone(), model.clone());
    let base = state.base();
    let played = state.shown().is_some();
    let handle = tokio::spawn(async move {
        let result = if played { play_pull(&worker, &name).await } else { pull_from(&worker, &base, &name).await };
        let mut end = PullProgress { model: name.clone(), ..Default::default() };
        match result {
            Ok(()) => {
                end.done = true;
                end.phase = String::from("Done");
            }
            Err(err) => {
                end.phase = String::from("Failed");
                end.error = Some(err);
            }
        }
        forget_pull(worker.state::<OllamaState>(), &name, id);
        if end.done {
            super::ai::refresh_ollama_providers(&worker, &base).await;
        }
        crate::events::send(&worker, "ollama-pull", &end);
        crate::events::send(&worker, "ollama-changed", json!({}));
    });
    if let Some(pull) = pulls.get_mut(&model) {
        pull.stop = Some(handle.abort_handle());
    }
    Ok(progress)
}

/// Stops a pull. Ollama keeps what it downloaded, so pulling it again carries on from there.
pub(crate) fn ollama_pull_cancel(app: AppCtx, model: String) -> Result<(), String> {
    let model = valid_model_name(&model)?;
    let pull = app.state::<OllamaState>().pulls.lock().map_err(|err| err.to_string())?.remove(&model);
    if let Some(stop) = pull.and_then(|p| p.stop) {
        stop.abort();
    }
    crate::events::send(&app, "ollama-pull", PullProgress { model, phase: String::from("Cancelled"), cancelled: true, ..Default::default() });
    crate::events::send(&app, "ollama-changed", json!({}));
    Ok(())
}

/// The pulls going now.
pub(crate) fn ollama_pulls(app: AppCtx) -> Result<Vec<PullProgress>, String> {
    let pulls = app.state::<OllamaState>().pulls.lock().map_err(|err| err.to_string())?.values().map(|p| p.progress.clone()).collect::<Vec<_>>();
    Ok(pulls)
}

/* ---- The catalog, and what fits ---- */

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CatalogView {
    pub models: Vec<Value>,
    pub computer: fit::Computer,
    /// Why the CDN's catalog wasn't used, when it wasn't.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The catalog's models, each with whether it fits this computer, and the computer as it was read.
pub(crate) fn with_fit(models: Vec<catalog::CatalogModel>, computer: &fit::Computer) -> Vec<Value> {
    models
        .into_iter()
        .map(|model| {
            let fits = fit::fit(model.size, computer);
            let mut value = serde_json::to_value(&model).unwrap_or(Value::Null);
            value["fit"] = serde_json::to_value(fits).unwrap_or(Value::Null);
            value
        })
        .collect()
}

pub(crate) async fn ollama_catalog(app: AppCtx) -> Result<CatalogView, String> {
    if let Some(shown) = app.state::<OllamaState>().shown() {
        return Ok(CatalogView { models: with_fit(catalog::built_in(), &shown.computer), computer: shown.computer, note: None });
    }
    let (models, note) = catalog::catalog(&app).await;
    let os = crate::os::of(&app);
    let computer = task::spawn_blocking(move || fit::Computer::from(os.hardware())).await.map_err(|err| err.to_string())?;
    Ok(CatalogView { models: with_fit(models, &computer), computer, note })
}

/* ---- Recordings ---- */

/// Ollama as a recording shows it, in place of this computer's (see `shell_view::testing::show_ollama`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Shown {
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub running: bool,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub models: Vec<LocalModel>,
    #[serde(default)]
    pub loaded: Vec<LoadedModel>,
    #[serde(default)]
    pub computer: fit::Computer,
    /// Between a played pull's steps, in milliseconds: 150 unless set.
    #[serde(default)]
    pub pace_ms: Option<u64>,
}

/// Shows `shown` as Ollama and this computer from now on, never asking either.
#[cfg(feature = "test-support")]
pub(crate) fn show_as(state: &OllamaState, shown: Value) -> Result<(), String> {
    let shown: Shown = serde_json::from_value(shown).map_err(|err| err.to_string())?;
    *state.shown.lock().map_err(|err| err.to_string())? = Some(shown);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// What `found` finds once the work started has brought it, waited for (a minute at most, only to end a test
    /// that would hang).
    async fn within_a_minute<T>(what: &str, found: impl Fn() -> Option<T>) -> T {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                if let Some(it) = found() {
                    return it;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what}: never happened"))
    }

    /// An HTTP server that answers each request with the first of `answers` whose path its request line starts with,
    /// and hands back what it was sent: Ollama's API, without Ollama.
    pub(crate) async fn fake_ollama(answers: Vec<(&'static str, &'static str)>, requests: usize) -> (String, tokio::task::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let handle = tokio::spawn(async move {
            let mut seen = Vec::new();
            for _ in 0..requests {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut received = Vec::new();
                let mut buffer = [0u8; 8192];
                loop {
                    let read = socket.read(&mut buffer).await.unwrap();
                    received.extend_from_slice(&buffer[..read]);
                    let text = String::from_utf8_lossy(&received).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let length = text[..end].lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                        if received.len() >= end + 4 + length || read == 0 {
                            break;
                        }
                    }
                    if read == 0 {
                        break;
                    }
                }
                let request = String::from_utf8_lossy(&received).to_string();
                let body = answers.iter().find(|(start, _)| request.starts_with(start)).map(|(_, body)| *body).unwrap_or(r#"{"error":"not found"}"#);
                let status = if body.contains("\"error\"") { "404 Not Found" } else { "200 OK" };
                let reply = format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                socket.write_all(reply.as_bytes()).await.unwrap();
                let _ = socket.shutdown().await;
                seen.push(request);
            }
            seen
        });
        (address, handle)
    }

    fn app_at(base: &str) -> (AppCtx, crate::app::tests::TestHost, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(dir.path());
        *app.state::<OllamaState>().base.lock().unwrap() = base.to_string();
        (app, host, dir)
    }

    const TAGS: &str = r#"{"models":[{"name":"qwen2.5-coder:7b","model":"qwen2.5-coder:7b","modified_at":"2026-11-01T10:00:00Z","size":4683087332,"digest":"abc","details":{"family":"qwen2","parameter_size":"7.6B","quantization_level":"Q4_K_M"}},{"name":"llama3.2:3b","size":2019393189,"digest":"def","details":{"family":"llama","parameter_size":"3.2B","quantization_level":"Q4_K_M"}}]}"#;
    const SHOW: &str = r#"{"details":{"family":"qwen2"},"model_info":{"general.architecture":"qwen2","qwen2.context_length":32768,"qwen2.embedding_length":3584}}"#;

    #[tokio::test]
    async fn models_are_listed_with_their_details_context_length_and_the_disk_they_take() {
        let (base, sent) = fake_ollama(vec![("GET /api/tags", TAGS), ("POST /api/show", SHOW)], 3).await;
        let (app, _host, _dir) = app_at(&base);
        let list = ollama_models(app).await.unwrap();
        assert_eq!(list.models.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["llama3.2:3b", "qwen2.5-coder:7b"]);
        let qwen = &list.models[1];
        assert_eq!((qwen.family.as_str(), qwen.parameters.as_str(), qwen.quantization.as_str(), qwen.context_length), ("qwen2", "7.6B", "Q4_K_M", Some(32768)));
        assert_eq!(list.disk_used, 4683087332 + 2019393189);
        let sent = sent.await.unwrap();
        assert!(sent[1].contains(r#"{"model":"llama3.2:3b"}"#), "{}", sent[1]);
    }

    #[test]
    fn a_models_context_length_is_its_architectures() {
        assert_eq!(context_length_of(&serde_json::from_str(SHOW).unwrap()), Some(32768));
        let other = json!({ "model_info": { "gemma3.context_length": 131072 } });
        assert_eq!(context_length_of(&other), Some(131072));
        assert_eq!(context_length_of(&json!({})), None);
    }

    #[tokio::test]
    async fn loaded_models_are_listed_with_their_memory_and_unloaded_with_keep_alive_zero() {
        let ps = r#"{"models":[{"name":"qwen2.5-coder:7b","size":6000000000,"size_vram":5000000000,"expires_at":"2026-12-06T10:05:00Z","context_length":8192}]}"#;
        let (base, sent) = fake_ollama(vec![("GET /api/ps", ps), ("POST /api/generate", r#"{"done":true,"done_reason":"unload"}"#)], 2).await;
        let (app, host, _dir) = app_at(&base);
        let loaded = ollama_loaded(app.clone()).await.unwrap();
        assert_eq!(loaded, vec![LoadedModel { name: "qwen2.5-coder:7b".into(), size: 6_000_000_000, size_vram: 5_000_000_000, expires_at: "2026-12-06T10:05:00Z".into(), context_length: Some(8192) }]);
        ollama_unload(app, "qwen2.5-coder:7b".into()).await.unwrap();
        let sent = sent.await.unwrap();
        assert!(sent[1].contains(r#""keep_alive":0"#) && sent[1].contains(r#""model":"qwen2.5-coder:7b""#), "{}", sent[1]);
        assert!(host.events.lock().unwrap().iter().any(|e| e.0 == "ollama-changed"));
    }

    #[tokio::test]
    async fn a_new_keep_alive_is_applied_to_the_models_loaded_now() {
        let ps = r#"{"models":[{"name":"llama3.2:3b","size":1,"size_vram":1}]}"#;
        let (base, sent) = fake_ollama(vec![("GET /api/ps", ps), ("POST /api/generate", r#"{"done":true}"#)], 2).await;
        let (app, _host, _dir) = app_at(&base);
        assert!(ollama_keep_alive(app.clone(), "forever".into()).await.is_err());
        ollama_keep_alive(app, "-1".into()).await.unwrap();
        let sent = sent.await.unwrap();
        assert!(sent[1].contains(r#""keep_alive":-1"#), "a number of seconds, as Ollama reads -1: {}", sent[1]);
        assert_eq!(keep_alive_json("30m"), json!("30m"));
        assert_eq!(keep_alive_json("1h30m"), json!("1h30m"));
        assert_eq!(keep_alive_json("0"), json!(0));
        assert_eq!(keep_alive_json("soon"), json!("5m"));
    }

    #[tokio::test]
    async fn deleting_a_model_asks_ollama_and_a_name_that_isnt_one_is_refused() {
        let (base, sent) = fake_ollama(vec![("DELETE /api/delete", "{}")], 1).await;
        let (app, _host, _dir) = app_at(&base);
        assert!(ollama_delete(app.clone(), "x; rm -rf ~".into()).await.is_err());
        assert!(ollama_delete(app.clone(), "../x".into()).await.is_err());
        ollama_delete(app, "llama3.2:3b".into()).await.unwrap();
        let sent = sent.await.unwrap();
        assert!(sent[0].ends_with(r#"{"model":"llama3.2:3b"}"#), "{}", sent[0]);
        assert_eq!(valid_model_name(" hf.co/bartowski/Qwen2.5-7B-GGUF:Q4_K_M ").unwrap(), "hf.co/bartowski/Qwen2.5-7B-GGUF:Q4_K_M");
    }

    #[test]
    fn a_pulls_stream_adds_up_each_layers_bytes_across_chunks() {
        let mut reader = PullReader::default();
        let mut progress = PullProgress::default();
        let stream = "{\"status\":\"pulling manifest\"}\n{\"status\":\"pulling aa\",\"digest\":\"aa\",\"total\":100,\"completed\":40}\n{\"status\":\"pulling bb\",\"digest\":\"bb\",\"total\":50}\n{\"status\":\"pulling aa\",\"digest\":\"aa\",\"total\":100,\"completed\":100}\n";
        let cut = stream.find("40}\n").unwrap() + 4 + 10;
        let (first, second) = stream.split_at(cut);
        reader.read(first.as_bytes(), &mut progress).unwrap();
        assert_eq!(progress.phase, "Downloading");
        reader.read(second.as_bytes(), &mut progress).unwrap();
        assert_eq!((progress.completed, progress.total, progress.done), (100, 150, false));
        reader.read(b"{\"status\":\"verifying sha256 digest\"}\n{\"status\":\"success\"}\n", &mut progress).unwrap();
        assert_eq!((progress.completed, progress.done, progress.phase.as_str()), (150, true, "Done"));
        let mut failed = PullReader::default();
        assert_eq!(failed.read(b"{\"error\":\"pull model manifest: file does not exist\"}\n", &mut progress).unwrap_err(), "pull model manifest: file does not exist");
    }

    #[tokio::test]
    async fn a_pull_streams_its_progress_and_ends_done() {
        let stream = "{\"status\":\"pulling manifest\"}\n{\"status\":\"pulling aa\",\"digest\":\"aa\",\"total\":10,\"completed\":10}\n{\"status\":\"success\"}\n";
        // (The pull, then the AI providers asked for none)
        let (base, sent) = fake_ollama(vec![("POST /api/pull", stream)], 1).await;
        let (app, host, _dir) = app_at(&base);
        ollama_pull(app.clone(), "llama3.2:3b".into()).unwrap();
        // (Its end is said after it's forgotten, with `ollama-changed`: the progress saying done comes before that, so
        // the pull was still listed when the test went on from it)
        let ended = || {
            let events = host.events.lock().unwrap();
            events.iter().any(|e| e.0 == "ollama-changed").then(|| events.iter().rev().find(|e| e.0 == "ollama-pull").map(|e| e.1.clone())).flatten()
        };
        let end = within_a_minute("the pull ended", ended).await;
        assert_eq!(end["done"], true, "{end}");
        assert!(sent.await.unwrap()[0].contains(r#""model":"llama3.2:3b""#));
        assert!(ollama_pulls(app).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_cancelled_pull_stops_and_says_so() {
        // (A server that never answers)
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (app, host, _dir) = app_at(&base);
        ollama_pull(app.clone(), "gemma3:4b".into()).unwrap();
        assert_eq!(ollama_pulls(app.clone()).unwrap().len(), 1);
        ollama_pull_cancel(app.clone(), "gemma3:4b".into()).unwrap();
        assert!(ollama_pulls(app).unwrap().is_empty());
        assert!(host.events.lock().unwrap().iter().any(|e| e.0 == "ollama-pull" && e.1["cancelled"] == true));
        drop(listener);
    }

    /// A pull's stream that never ends a line is refused once it's larger than an answer may be, never kept growing.
    #[test]
    fn a_pull_line_that_never_ends_is_refused() {
        let mut reader = PullReader::default();
        let mut progress = PullProgress::default();
        let chunk = vec![b'x'; 1024 * 1024];
        let mut refused = None;
        for _ in 0..(BODY_LIMIT / chunk.len() + 2) {
            if let Err(err) = reader.read(&chunk, &mut progress) {
                refused = Some(err);
                break;
            }
        }
        assert_eq!(refused.as_deref(), Some("Ollama's answer was too large to read."));
        assert!(reader.partial.len() <= BODY_LIMIT + chunk.len());
    }

    /// A pull cancelled and started again is a new pull: the first one ending (it can, once past its last wait, before
    /// the cancel stops it) never forgets the second.
    #[tokio::test]
    async fn a_pull_that_ends_never_forgets_one_started_after_it() {
        // (A server that never answers)
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (app, _host, _dir) = app_at(&base);
        ollama_pull(app.clone(), "gemma3:4b".into()).unwrap();
        let first = app.state::<OllamaState>().pulls.lock().unwrap()["gemma3:4b"].id;
        ollama_pull_cancel(app.clone(), "gemma3:4b".into()).unwrap();
        ollama_pull(app.clone(), "gemma3:4b".into()).unwrap();
        forget_pull(app.state::<OllamaState>(), "gemma3:4b", first);
        assert_eq!(ollama_pulls(app.clone()).unwrap().len(), 1, "the second pull is still going");
        ollama_pull_cancel(app, "gemma3:4b".into()).unwrap();
        drop(listener);
    }

    #[tokio::test]
    async fn a_tests_ollama_is_never_the_computers_and_one_installed_but_not_running_says_its_version() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        assert_eq!(app.state::<OllamaState>().base(), PLAYED_BASE);
        let played = crate::os::play(&app);
        // (Found as its program, `.exe` on Windows)
        let program = if cfg!(windows) { "/usr/local/bin/ollama.exe" } else { "/usr/local/bin/ollama" };
        played.program(program, |mut call| {
            call.print("Warning: could not connect to a running Ollama instance\nWarning: client version is 2.12.3\n");
            0
        });
        let status = ollama_status(app).await.unwrap();
        assert!(!status.running);
        assert_eq!(status.installed.as_deref().map(|p| p.replace('\\', "/")).as_deref(), Some(program));
        assert_eq!(status.version.as_deref(), Some("2.12.3"));
        assert_eq!(played.calls()[0].args, ["--version"]);
    }

    #[tokio::test]
    async fn status_says_whether_it_runs_and_its_version_with_this_computers_steps() {
        let (base, _sent) = fake_ollama(vec![("GET /api/version", r#"{"version":"2.13.1"}"#)], 1).await;
        let (app, _host, _dir) = app_at(&base);
        let status = ollama_status(app).await.unwrap();
        assert!(status.running);
        assert_eq!(status.version.as_deref(), Some("2.13.1"));
        assert!(!status.install.is_empty() && !status.update.is_empty());
        assert_eq!(status.keep_alive, DEFAULT_KEEP_ALIVE);
        assert_eq!(version_in("Warning: could not connect to a running Ollama instance\nWarning: client version is 2.12.3\n").as_deref(), Some("2.12.3"));
        assert_eq!(version_in("ollama version is 2.13.0-rc1").as_deref(), Some("2.13.0-rc1"));
        for os in ["linux", "macos", "windows"] {
            let (install, update) = install_steps(os);
            assert!(install[0].command.contains("ollama") || install[0].command.contains("Ollama"), "{os}");
            assert!(!update.is_empty());
        }
    }

    /// macOS's app is copied whole, as it was signed (2026-12-09: Copy-Item lost the bundle's links and attributes,
    /// and macOS said Ollama.app was damaged).
    #[test]
    fn macos_copies_ollamas_app_with_ditto() {
        let (install, update) = install_steps("macos");
        for command in [&install[0].command, &update[0].command] {
            assert!(command.contains("ditto (Join-Path $mount 'Ollama.app') $staged"), "{command}");
            assert!(!command.contains("Copy-Item"), "{command}");
        }
    }

    /// The installed app is touched only once the new one is mounted, copied and checked, and is put back when the
    /// new one can't take its place (2026-12-09: it was removed before the mount or copy was known to work, so a
    /// failed one left no Ollama).
    #[test]
    fn macos_keeps_the_installed_app_until_the_new_one_is_copied_and_checked() {
        let (install, _) = install_steps("macos");
        let command = &install[0].command;
        let at = |text: &str| command.find(text).unwrap_or_else(|| panic!("{text} in {command}"));
        let mounted_checked = at("hdiutil attach $dmg -nobrowse -readonly -mountpoint $mount\n    if ($LASTEXITCODE) { throw");
        let copied_checked = at("ditto (Join-Path $mount 'Ollama.app') $staged\n        if ($LASTEXITCODE) { throw");
        let signed_checked = at("codesign --verify --strict $staged\n    if ($LASTEXITCODE) { throw");
        let moved_aside = at("Move-Item -LiteralPath $app -Destination $old");
        assert!(mounted_checked < copied_checked && copied_checked < signed_checked && signed_checked < moved_aside, "{command}");
        assert!(command.contains("} catch {\n        if (Test-Path $old) { Move-Item -LiteralPath $old -Destination $app }\n        throw"), "put back on failure");
        assert!(!command.contains("Remove-Item -Recurse -Force /Applications/Ollama.app"), "never removed before the new one is in place");
        assert!(command.find("Remove-Item -LiteralPath $old").unwrap() > at("Move-Item -LiteralPath $staged -Destination $app"));
        // The run's own paths, so two runs, or one left behind, can't meet.
        assert!(command.contains("$run = [guid]::NewGuid()") && command.contains("taskproxy-ollama-$run"), "{command}");
        assert!(!command.contains("/Volumes/Ollama"), "mounted in the run's own folder");
        assert!(command.contains("hdiutil detach $mount -quiet\n        if ($LASTEXITCODE)"), "detach checked");
        assert!(command.trim_end().ends_with("open -a Ollama\nif ($LASTEXITCODE) { throw 'Ollama was installed but couldn''t be opened. Open it from Applications.' }"), "open checked");
    }

    #[test]
    fn limits_come_from_a_models_own_context_and_its_context_fits_what_is_sent() {
        assert_eq!(chars_for_context(32768), (32768 - 4096) * 3);
        assert_eq!(chars_for_context(131072), MOST_SUGGESTED);
        assert_eq!(chars_for_context(2048), LEAST_CHARS);
        assert_eq!(suggestion_for_context(32768).0, "Its own context (32K tokens, on your computer)");
        let ctx = context_for(chars_for_context(32768) as usize, 32768);
        assert_eq!(ctx, 32768);
        assert_eq!(context_for(12_000, 131072), 8192);
        assert_eq!(context_for(1_000_000, 16384), 16384);
    }

    #[test]
    fn ollamas_own_api_is_found_from_its_openai_address() {
        assert_eq!(api_of("http://localhost:11434/v1").as_deref(), Some("http://localhost:11434"));
        assert_eq!(api_of("http://my-pc.local:11434/v1/").as_deref(), Some("http://my-pc.local:11434"));
        assert_eq!(api_of("https://api.openai.com/v1/chat"), None);
        assert_eq!(api_of("https://example.com/v1?key=1"), None);
        assert!(is_this_ollama("http://localhost:11434/v1", DEFAULT_BASE));
        assert!(!is_this_ollama("http://my-pc.local:11434/v1", DEFAULT_BASE));
        assert!(!is_this_ollama("http://localhost:1234/v1", DEFAULT_BASE));
    }

    #[tokio::test]
    async fn context_lengths_are_asked_only_of_an_ollama() {
        let (base, _sent) = fake_ollama(vec![("GET /api/version", r#"{"version":"2.13.1"}"#), ("POST /api/show", SHOW)], 2).await;
        let found = context_lengths(&format!("{base}/v1"), &[String::from("qwen2.5-coder:7b")]).await;
        assert_eq!(found.get("qwen2.5-coder:7b"), Some(&32768));
        let (other, _sent) = fake_ollama(vec![], 1).await;
        assert!(context_lengths(&format!("{other}/v1"), &[String::from("gpt")]).await.is_empty());
    }

    /// Shown for a recording, nothing is asked of Ollama (none answers here): a pull plays its progress and the model
    /// is then listed with what the catalog says of it, and deleting or unloading changes only what's shown.
    #[tokio::test]
    async fn a_recordings_ollama_plays_pulls_and_never_asks_ollama() {
        let (app, host, _dir) = app_at("http://127.0.0.1:9");
        let shown = Shown { installed: true, running: true, version: "2.13.1".into(), loaded: vec![LoadedModel { name: "llama3.2:3b".into(), ..Default::default() }], pace_ms: Some(0), ..Default::default() };
        *app.state::<OllamaState>().shown.lock().unwrap() = Some(shown);
        assert!(ollama_status(app.clone()).await.unwrap().running);
        ollama_pull(app.clone(), "gemma3:12b".into()).unwrap();
        within_a_minute("the played pull ended", || host.events.lock().unwrap().iter().any(|e| e.0 == "ollama-changed").then_some(())).await;
        let progress: Vec<Value> = host.events.lock().unwrap().iter().filter(|e| e.0 == "ollama-pull").map(|e| e.1.clone()).collect();
        assert!(progress.len() > 2 && progress.last().unwrap()["done"] == true);
        let models = ollama_models(app.clone()).await.unwrap();
        assert_eq!((models.models[0].name.as_str(), models.models[0].context_length), ("gemma3:12b", Some(131072)));
        ollama_unload(app.clone(), "llama3.2:3b".into()).await.unwrap();
        assert!(ollama_loaded(app.clone()).await.unwrap().is_empty());
        ollama_delete(app.clone(), "gemma3:12b".into()).await.unwrap();
        assert!(ollama_models(app).await.unwrap().models.is_empty());
    }

    #[test]
    fn the_catalog_marks_whether_each_model_fits() {
        let computer = fit::Computer { memory: 32 << 30, gpus: vec![fit::Gpu { name: "Card".into(), memory: 12 << 30, kind: fit::GpuKind::Nvidia }] };
        let models = with_fit(catalog::built_in(), &computer);
        let small = models.iter().find(|m| m["name"] == "qwen2.5-coder:7b").unwrap();
        assert_eq!(small["fit"]["text"], "Fits in your 12 GB of graphics memory");
        let large = models.iter().find(|m| m["name"] == "qwen2.5-coder:32b").unwrap();
        assert_eq!(large["fit"]["level"], "cpu");
    }
}
