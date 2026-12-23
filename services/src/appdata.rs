use crate::prelude::*;
use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, Generate, KeyInit, Nonce};
use keyring::Entry;
use std::sync::Mutex;

const KEYCHAIN_SERVICE_NAME: &str = "com.task-proxy.app";
const KEYCHAIN_USERNAME: &str = "task_proxy_user";
const PROJECTS_FILENAME: &str = "projects.data.enc";
pub(crate) const APPDATA_FILENAME: &str = "app.data.enc";

const NONCE_LENGTH: usize = 12;
/// How a data file whose key is made with Argon2id starts, followed by the salt, the nonce and the encrypted data. One
/// from before 2026-12-22 is only the nonce and the data, its key the security key's plain SHA-256, which a stolen
/// file's key could be guessed against billions of times a second. Those are still read, and written this way.
const STRONG: &[u8; 8] = b"TPXDATA2";
const SALT_LENGTH: usize = 16;
/// What making a key costs, in KiB and passes: RFC 9106's choice for a computer whose memory is shared, about a tenth
/// of a second, once per salt while the app runs (`key_for`). Changing either needs a `STRONG` of its own.
const KEY_MEMORY: u32 = 64 * 1024;
const KEY_PASSES: u32 = 3;
const KEY_LANES: u32 = 4;
const UNREADABLE_SUFFIX: &str = ".unreadable";
/// What the name of a file a restored one took the place of ends with (before an id), kept beside it.
const REPLACED_SUFFIX: &str = ".replaced";

static MEMORY_PASSPHRASE: Mutex<Option<String>> = Mutex::new(None);

/// Held while an encrypted file is written, from reading the security key on, and all through a change of that key: a
/// file is never written with the key just replaced, nor converted (`strengthen_older_files`) over a newer save.
static WRITING: Mutex<()> = Mutex::new(());

fn writing() -> std::sync::MutexGuard<'static, ()> {
    WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Set once a test or recording forgot the key (`forget_memory_passphrase`), so the process has none, as on a first
/// run; until then it has the throwaway key (see `memory_only`).
#[cfg(feature = "test-support")]
static FORGOTTEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The one key a test process uses. Every test shares it, since the key is the whole process's: tests that each set
/// a key of their own would change it under one another while they run at the same time.
#[cfg(any(test, feature = "test-support"))]
pub(crate) const THROWAWAY_KEY: &str = "task-proxy-throwaway-key-not-a-secret";

/// Whether this process keeps its key in memory only and never reaches the OS keychain: in this crate's own tests, and
/// whenever `test-support` is on (other crates' tests, snapshots and recordings), so tests act the same on a computer
/// with a keychain as on CI, which has none. Those start with the throwaway key (`kept_key`).
fn memory_only() -> bool {
    cfg!(any(test, feature = "test-support"))
}

/// The key a memory-only process has: the one kept, else the throwaway key unless it was forgotten.
#[cfg(any(test, feature = "test-support"))]
fn kept_key(cache: &Option<String>, forgotten: bool) -> Option<String> {
    cache.clone().or_else(|| (!forgotten).then(|| String::from(THROWAWAY_KEY)))
}

/// Uses `key` as this process's security key, as if read from the keychain: see `shell_view::testing`.
#[cfg(feature = "test-support")]
pub(crate) fn use_memory_passphrase(key: &str) {
    FORGOTTEN.store(false, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut cache) = MEMORY_PASSPHRASE.lock() {
        *cache = Some(key.to_string());
    }
}

/// Forgets a key kept in memory only, so the process has no security key (a first run), the keychain still unread.
#[cfg(feature = "test-support")]
pub(crate) fn forget_memory_passphrase() {
    FORGOTTEN.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut cache) = MEMORY_PASSPHRASE.lock() {
        *cache = None;
    }
}

pub(crate) async fn has_securitykey() -> bool {
    task::spawn_blocking(|| match get_passphrase() {
        Ok(_) => true,
        Err(err) => {
            println!("Does not have security key: {}", err);
            false
        }
    })
    .await
    .unwrap_or(false)
}

pub(crate) async fn get_app_data(
    app_handle: AppCtx,
    state: &SharedAppData,
) -> Result<TaskProxyData, String> {
    {
        let app_data = state
            .lock()
            .map_err(|err| format!("get_app_data State failure: {}", err))?;
        if app_data.is_saved {
            return Ok(app_data.to_owned());
        }
    }
    let mut data = match get_app_data_from_local_storage(&app_handle).await {
        Ok(data) => data,
        // A file that couldn't be parsed has been moved aside, so starting blank loses nothing.
        Err(err) if err.starts_with(PRESERVED) => TaskProxyData::new(),
        // Anything else, such as a keychain that didn't answer, leaves the data unloaded: carrying on blank would
        // let the next save write over what is on disk.
        Err(err) => {
            return Err(format!(
                "Task Proxy couldn't read its saved data, so it was left as it is. Restart Task Proxy to try again. {}",
                err
            ));
        }
    };
    let first_run = !data.is_saved;
    data.is_saved = true;
    let revs = app_handle.try_state::<crate::services::shared_data::DataRevs>();
    let (data, adopted) = adopt_read(state, revs, data)?;
    // (A first run's data is saved as it is in memory once adopted, in the order saves are made: saved from this
    // read's own copy, it could land after a later save and put the blank data back on disk)
    if first_run && adopted {
        _ = save_app_data_now(&app_handle).await;
    }
    Ok(data)
}

/// Makes `read` (app data just read from disk) the app's data, with the changes made while it was being read applied
/// to it, unless another read was adopted meanwhile: then the app's data is kept, since it holds every change made
/// since, which this older read doesn't (two screens asking as the app starts each read the file, and the second
/// one's copy replaced the first's with the changes made to it). The app's data now, and whether `read` became it.
fn adopt_read(
    state: &SharedAppData,
    revs: Option<&crate::services::shared_data::DataRevs>,
    mut read: TaskProxyData,
) -> Result<(TaskProxyData, bool), String> {
    let mut app_data = state
        .lock()
        .map_err(|err| format!("get_app_data State failure: {}", err))?;
    if app_data.is_saved {
        return Ok((app_data.to_owned(), false));
    }
    // (What was changed while it was being read is kept, not replaced by what was on disk)
    if let Some(revs) = revs {
        revs.replay_before_load(&mut read);
    }
    *app_data = read.clone();
    Ok((read, true))
}

/// The gate of each saved file (by its path), held from reading what to save until it is written (`in_save_order`).
static SAVE_GATES: std::sync::LazyLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> =
    std::sync::LazyLock::new(Mutex::default);

/// Runs `save`, which reads what to save and then writes it to `file` (in the app's data folder), once every save of
/// that file begun before it has finished. Saves that each copied the state and then wrote it on their own could
/// land out of order: the older copy written last stayed on disk, losing the newer change (an autosave as the window
/// closed, a browser's level lowered while another was approved). `save` must read the state inside itself (an
/// `async` block does: it runs only once it's this save's turn), and must not save the same file through here again.
pub(crate) async fn in_save_order<T>(app: &AppCtx, file: &str, save: impl Future<Output = T>) -> T {
    let _turn = save_turn(app, file).await;
    save.await
}

/// The turn `in_save_order` takes for `file`, held until it's dropped: for work that must hold more than one file's
/// turn at once (`project_save_turns`).
async fn save_turn(app: &AppCtx, file: &str) -> tokio::sync::OwnedMutexGuard<()> {
    let gate = {
        let mut gates = SAVE_GATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // (Gates nobody holds or waits for are forgotten)
        gates.retain(|_, gate| Arc::strong_count(gate) > 1);
        gates.entry(gate_key(app, file)).or_default().clone()
    };
    gate.lock_owned().await
}

/// The turns of the saved data of the projects `ids` (blank ones left out), held together until dropped, as
/// `in_project_save_order` takes one: taken in one order whatever order they're named in, so two takers of the same
/// two can't each hold one and wait for the other.
pub(crate) async fn project_save_turns(app: &AppCtx, ids: &[&str]) -> Vec<tokio::sync::OwnedMutexGuard<()>> {
    let mut ids: Vec<&str> = ids.iter().copied().filter(|id| !id.is_empty()).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut turns = Vec::with_capacity(ids.len());
    for id in ids {
        turns.push(save_turn(app, &format!("{}.enc", id)).await);
    }
    turns
}

/// The gate a save of `file` (in the app's data folder) takes its turn at: by the file's path.
fn gate_key(app: &AppCtx, file: &str) -> String {
    match app.data_dir() {
        Ok(dir) => dir.join(file).to_string_lossy().into_owned(),
        Err(_) => file.to_string(),
    }
}

/// As `in_save_order`, for the saved data of the project with id `id`.
pub(crate) async fn in_project_save_order<T>(app: &AppCtx, id: &str, save: impl Future<Output = T>) -> T {
    in_save_order(app, &format!("{}.enc", id), save).await
}

/// Saves the app's data as it is in memory now, after every save of it begun before.
pub(crate) async fn save_app_data_now(app_handle: &AppCtx) -> Result<String, String> {
    in_save_order(app_handle, APPDATA_FILENAME, async {
        let data = get_state_data::<TaskProxyData>(app_handle)?;
        save_app_data_to_local_storage(app_handle, &data).await
    })
    .await
}

pub(crate) async fn save_app_data(
    app_handle: AppCtx,
    state: &SharedAppData,
    data: TaskProxyData,
) -> Result<String, String> {
    in_save_order(&app_handle, APPDATA_FILENAME, async {
        let data = {
            let mut app_data = state
                .lock()
                .map_err(|err| format!("save_app_data State failure: {}", err))?;
            let mut data = data;
            if !data.is_saved {
                data.is_saved = true;
            }
            *app_data = data.clone();
            data
        };
        save_app_data_to_local_storage(&app_handle, &data).await
    })
    .await
}

/// Set the encryption passphrase to the keychain, carrying existing data over to it.
pub(crate) async fn set_securitykey(
    app_handle: AppCtx,
    state: &SharedProjects,
    security_key: &str,
) -> Result<String, String> {
    let new_key = security_key.to_owned();
    let data_dir = app_data_dir(&app_handle)?;
    let needs_reload = task::spawn_blocking(move || apply_new_passphrase(&data_dir, new_key))
        .await
        .map_err(|err| format!("{}", err))??;
    if needs_reload {
        // Memory holds blank defaults while disk holds real data. Restart without saving.
        // If no new copy starts, exit anyway, since autosaves from this copy would replace the real data.
        if crate::services::updates::restart_app(&app_handle)
            .await
            .is_err()
        {
            app_handle.exit(0);
        }
        return Ok(String::from("Security Key Saved! Restarting..."));
    }
    _ = save_projects_if_any(&app_handle, &state).await;
    Ok(String::from("Security Key Saved!"))
}

pub(crate) async fn delete_securitykey() -> Result<String, String> {
    let result = task::spawn_blocking(move || {
        if !memory_only() {
            let entry = Entry::new(KEYCHAIN_SERVICE_NAME, KEYCHAIN_USERNAME)
                .map_err(|e| format!("Failed to create keychain entry: {:?}", e))?;
            entry
                .delete_credential()
                .map_err(|e| format!("Failed to delete security key from keychain: {:?}", e))?;
        }
        if let Ok(mut cache) = MEMORY_PASSPHRASE.lock() {
            *cache = None;
        }
        Ok(String::from("Security Key Deleted!"))
    })
    .await;

    result.map_err(|err| format!("{}", err))?
}

pub(crate) fn get_state_data<T: Clone + Send + Sync + 'static>(
    app_handle: &AppCtx,
) -> Result<T, String> {
    if let Some(state) = app_handle.try_state::<Arc<Mutex<T>>>() {
        let app_data = state
            .lock()
            .map_err(|_| "Failed to acquire lock".to_string())?;
        Ok(app_data.clone())
    } else {
        Err("Failed to load state".to_string())
    }
}

/// Get encryption passphrase from the keychain
fn get_passphrase() -> Result<SecretString, String> {
    // This crate's tests share one key and never read the keychain (see `memory_only`).
    #[cfg(test)]
    return Ok(SecretString::from(THROWAWAY_KEY));
    #[cfg(not(test))]
    {
        let mut cache = MEMORY_PASSPHRASE
            .lock()
            .map_err(|_| "Failed to lock passphrase cache")?;
        #[cfg(feature = "test-support")]
        if let Some(key) = kept_key(&cache, FORGOTTEN.load(std::sync::atomic::Ordering::SeqCst)) {
            return Ok(SecretString::from(key));
        }
        passphrase_from(&mut cache, memory_only(), keychain_password)
    }
}

/// The key: the one kept in memory, else, unless this process keeps its key in memory only, the keychain's, which is
/// then kept in memory.
fn passphrase_from(
    cache: &mut Option<String>,
    memory_only: bool,
    keychain: impl FnOnce() -> Result<String, String>,
) -> Result<SecretString, String> {
    if let Some(cached_pass) = cache.as_ref() {
        return Ok(SecretString::from(cached_pass.clone()));
    }
    if memory_only {
        return Err(String::from("No security key: this process keeps its key in memory only."));
    }
    let password = keychain()?;
    *cache = Some(password.clone());
    Ok(SecretString::from(password))
}

#[cfg(not(test))]
fn keychain_password() -> Result<String, String> {
    Entry::new(KEYCHAIN_SERVICE_NAME, KEYCHAIN_USERNAME)
        .map_err(|e| format!("Failed to create keychain entry: {:?}", e))?
        .get_password()
        .map_err(|e| format!("Failed to retrieve security key from keychain: {:?}", e))
}

async fn save_projects_if_any(
    app_handle: &AppCtx,
    state: &&SharedProjects,
) -> Result<String, String> {
    let projects = {
        let projects = state
            .lock()
            .map_err(|err| format!("save_projects_if_any State failure: {}", err))?;
        let projects = projects.to_vec();
        if projects.is_empty() {
            return Ok(String::from("Projects is empty"));
        }
        projects
    };
    save_projects_to_local_storage(app_handle, &projects).await
}

/// Save projects to local data storage
pub(crate) async fn save_projects_to_local_storage(
    app_handle: &AppCtx,
    projects: &Vec<Project>,
) -> Result<String, String> {
    let json = serde_json::to_string(projects)
        .map_err(|err| format!("Failed to serialize projects: {}", err))?;
    save_json_to_local_storage("Projects", app_handle, json, PROJECTS_FILENAME).await
}

pub(crate) async fn save_app_data_to_local_storage(
    app_handle: &AppCtx,
    app_data: &TaskProxyData,
) -> Result<String, String> {
    // Data that was never loaded is the blank default, and would write over what is on disk.
    if !app_data.is_saved {
        return Err(String::from("App data wasn't loaded, so it wasn't saved."));
    }
    let json = serde_json::to_string(app_data)
        .map_err(|err| format!("Failed to serialize app data: {}", err))?;
    save_json_to_local_storage("app data", app_handle, json, APPDATA_FILENAME).await
}

/// Get projects from local data storage
pub(crate) async fn get_projects_from_local_storage(
    app_handle: &AppCtx,
) -> Result<Vec<Project>, String> {
    let decrypted = get_data_from_local_storage(app_handle, PROJECTS_FILENAME).await?;
    if decrypted.is_empty() {
        return Ok(Vec::new());
    }
    parse_or_preserve(
        &app_data_dir(app_handle)?.join(PROJECTS_FILENAME),
        &decrypted,
    )
}

pub(crate) async fn get_app_data_from_local_storage(
    app_handle: &AppCtx,
) -> Result<TaskProxyData, String> {
    let decrypted = get_data_from_local_storage(app_handle, APPDATA_FILENAME).await?;
    if decrypted.is_empty() {
        return Ok(TaskProxyData::new());
    }
    parse_or_preserve(
        &app_data_dir(app_handle)?.join(APPDATA_FILENAME),
        &decrypted,
    )
}

/// How an error from `parse_or_preserve` starts: the file was moved aside, so blank data can take its place.
pub(crate) const PRESERVED: &str = "Failed to read";

/// The app carries on with blank data when a file cannot be parsed, and its next save would
/// replace that file. It decrypts fine, so the save would not move it aside on its own.
pub(crate) fn parse_or_preserve<T: DeserializeOwned>(
    path: &Path,
    decrypted: &[u8],
) -> Result<T, String> {
    serde_json::from_slice::<T>(decrypted).map_err(|err| match quarantine_file(path) {
        Ok(()) => format!("{} {:?}, so it was kept aside: {}", PRESERVED, path, err),
        // (Not moved aside: it's still where the next save would write, so it must not read as blank)
        Err(moved) => format!("{:?} couldn't be read ({}), nor kept aside ({}), so it was left as it is.", path, err, moved),
    })
}

pub(crate) async fn save_json_to_local_storage(
    data_type: &str,
    app_handle: &AppCtx,
    json: String,
    file_name: &str,
) -> Result<String, String> {
    let file_path = get_app_data_path(app_handle, file_name).await?;
    let data_type_string = data_type.to_string();
    let result = task::spawn_blocking(move || {
        let _writing = writing();
        let passphrase = get_passphrase()?;
        store_encrypted(&file_path, passphrase.expose_secret(), json.as_bytes())
            .map_err(|err| format!("Error saving {}: {}", data_type_string, err))?;
        Ok(format!("{} saved", data_type_string))
    })
    .await;
    let result = result.map_err(|err| format!("Task failed: {}", err))?;
    match result {
        Ok(msg) => Ok(msg),
        Err(err) => {
            eprintln!("Failed to save {}!", data_type);
            Err(err)
        }
    }
}

pub(crate) async fn get_data_from_local_storage(
    app_handle: &AppCtx,
    file_path: &str,
) -> Result<Vec<u8>, String> {
    let file_path = get_app_data_path(app_handle, file_path).await?;
    let result = task::spawn_blocking(move || {
        let encrypted_data = match fs::read(&file_path) {
            Ok(data) => data,
            // Nothing saved yet, as on a first run or a fresh data folder: read as empty, which is not worth a line
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => {
                return Err(format!("Error reading data file {:?}: {}", file_path, e));
            }
        };
        if encrypted_data.is_empty() {
            return Ok(Vec::new());
        }
        let passphrase = get_passphrase()?;
        decrypt_bytes(passphrase.expose_secret(), &encrypted_data)
            .map_err(|err| format!("{} ({:?})", err, file_path))
    })
    .await;
    result.map_err(|err| format!("Task failed: {}", err))?
}

/// Reads and decrypts an encrypted file now, on this thread (the computer's task items, `tasks::encrypted`): None when
/// there's none yet. A file the key can't read is an error, and is never written over (`write_encrypted_now` moves it
/// aside first).
pub(crate) fn read_encrypted_now(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{:?} can't be read: {}", path, e)),
    };
    if bytes.is_empty() {
        return Ok(None);
    }
    let passphrase = get_passphrase()?;
    decrypt_bytes(passphrase.expose_secret(), &bytes).map(Some).map_err(|err| format!("{} ({:?})", err, path))
}

/// Encrypts and writes a file now, on this thread, as the other `.enc` files are written.
pub(crate) fn write_encrypted_now(path: &Path, plain: &[u8]) -> Result<(), String> {
    let _writing = writing();
    let passphrase = get_passphrase()?;
    store_encrypted(path, passphrase.expose_secret(), plain)
}

async fn get_app_data_path(app_handle: &AppCtx, file_name: &str) -> Result<PathBuf, String> {
    Ok(app_data_dir(app_handle)?.join(file_name))
}

pub(crate) fn app_data_dir(app_handle: &AppCtx) -> Result<PathBuf, String> {
    app_handle.data_dir()
}

/// The cipher of a file from before Argon2id (see `STRONG`): only ever read with.
fn older_cipher(passphrase: &str) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(&Sha256::digest(passphrase.as_bytes())).expect("SHA-256 output is always 32 bytes")
}

type Salt = [u8; SALT_LENGTH];

/// A key made: the hash of the security key it's of, its salt, and the key.
type MadeKey = ([u8; 32], Salt, [u8; 32]);
/// The keys made, the newest last.
static KEYS: Mutex<Vec<MadeKey>> = Mutex::new(Vec::new());
/// The salt files are written with: the one of the first file read, so all of them come to share it and the app makes
/// one key as it starts, or a new random one.
static SALT: Mutex<Option<Salt>> = Mutex::new(None);

/// The key `passphrase` gives with `salt`, made once and kept while the app runs. Held while it's made, so files read
/// at the same time wait for the one key rather than each making it.
fn key_for(passphrase: &str, salt: &Salt) -> Result<[u8; 32], String> {
    const MOST_KEPT: usize = 16;
    let of: [u8; 32] = Sha256::digest(passphrase.as_bytes()).into();
    let mut keys = KEYS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((.., key)) = keys.iter().find(|(whose, with, _)| *whose == of && with == salt) {
        return Ok(*key);
    }
    let unmade = |err: argon2::Error| format!("The encryption key couldn't be made: {err}");
    let cost = argon2::Params::new(KEY_MEMORY, KEY_PASSES, KEY_LANES, Some(32)).map_err(unmade)?;
    let mut key = [0u8; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, cost).hash_password_into(passphrase.as_bytes(), salt, &mut key).map_err(unmade)?;
    if keys.len() >= MOST_KEPT {
        keys.remove(0);
    }
    keys.push((of, *salt, key));
    Ok(key)
}

fn cipher_for(passphrase: &str, salt: &Salt) -> Result<Aes256Gcm, String> {
    Ok(Aes256Gcm::new_from_slice(&key_for(passphrase, salt)?).expect("the key is 32 bytes"))
}

/// Whether `encrypted` is a file from before Argon2id.
fn is_older(encrypted: &[u8]) -> bool {
    !encrypted.is_empty() && !encrypted.starts_with(STRONG)
}

fn encrypt_bytes(passphrase: &str, plain: &[u8]) -> Result<Vec<u8>, String> {
    let salt = *SALT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert_with(rand::random);
    let cipher = cipher_for(passphrase, &salt)?;
    let nonce = Nonce::<Aes256Gcm>::generate(); // 96-bits; 12 bytes
    let ciphertext = cipher
        .encrypt(&nonce, plain)
        .map_err(|err| format!("Failed to encrypt: {}", err))?;
    let mut encrypted = [STRONG.as_slice(), &salt, &nonce].concat();
    encrypted.extend_from_slice(&ciphertext);
    Ok(encrypted)
}

fn decrypt_bytes(passphrase: &str, encrypted: &[u8]) -> Result<Vec<u8>, String> {
    let Some(strong) = encrypted.strip_prefix(STRONG) else {
        return decrypt_with(older_cipher(passphrase), encrypted);
    };
    let Some((salt, sealed)) = strong.split_first_chunk::<SALT_LENGTH>() else {
        return Err(String::from("Data file is corrupted."));
    };
    let plain = decrypt_with(cipher_for(passphrase, salt)?, sealed)?;
    SALT.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get_or_insert(*salt);
    Ok(plain)
}

/// What `encrypted`, a nonce and what was encrypted with it, holds.
fn decrypt_with(cipher: Aes256Gcm, encrypted: &[u8]) -> Result<Vec<u8>, String> {
    if encrypted.len() < NONCE_LENGTH {
        return Err(String::from("Data file is corrupted."));
    }
    let (nonce_bytes, ciphertext) = encrypted.split_at(NONCE_LENGTH);
    cipher
        .decrypt(&Nonce::<Aes256Gcm>::try_from(nonce_bytes).map_err(|_| String::from("Data file is corrupted."))?, ciphertext)
        .map_err(|err| format!("Failed to decrypt file: {}", err))
}

/// Encrypt and write a file without ever destroying data the current key cannot read.
/// An existing file that fails to decrypt is moved aside so that re-entering the
/// original key can recover it, see `restore_unreadable_files`.
fn store_encrypted(path: &Path, passphrase: &str, plain: &[u8]) -> Result<(), String> {
    if let Ok(existing) = fs::read(path)
        && !existing.is_empty()
        && decrypt_bytes(passphrase, &existing).is_err()
    {
        quarantine_file(path).map_err(|err| err.to_string())?;
    }
    let encrypted = encrypt_bytes(passphrase, plain)?;
    crate::common::write_private(path, &encrypted).map_err(|err| err.to_string())
}

fn quarantine_file(path: &Path) -> io::Result<()> {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut target = path.with_file_name(format!("{}{}", name, UNREADABLE_SUFFIX));
    if target.exists() {
        target = path.with_file_name(format!(
            "{}{}-{}",
            name,
            UNREADABLE_SUFFIX,
            Uuid::now_v7().simple()
        ));
    }
    eprintln!("Preserving unreadable data file at {:?}", target);
    fs::rename(path, target)
}

fn encrypted_files(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = data_folders(dir)
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "enc"))
        .collect();
    files.sort();
    files
}

/// The data folder and those in it, which keep encrypted files of their own (AI chats, agents' memory, test history), a
/// few deep (2026-12-22: only the data folder's own files were given a new security key, and the rest couldn't be read
/// from then on). A link to a folder is never followed.
fn data_folders(dir: &Path) -> Vec<PathBuf> {
    const DEEPEST: usize = 3;
    let mut all = vec![dir.to_path_buf()];
    let mut from = 0;
    for _ in 0..DEEPEST {
        let to = all.len();
        for at in from..to {
            let Ok(entries) = fs::read_dir(&all[at]) else { continue };
            all.extend(entries.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir())).map(|entry| entry.path()));
        }
        from = to;
    }
    all
}

/// Writes the data files from before Argon2id again with it (`STRONG`), as the app starts: the ones it wouldn't save
/// soon too. One the key can't read is left as it is.
pub fn strengthen_older_files(dir: &Path) {
    let older = |path: &Path| {
        let mut start = Vec::new();
        fs::File::open(path).and_then(|file| io::Read::read_to_end(&mut io::Read::take(file, STRONG.len() as u64), &mut start)).is_ok() && is_older(&start)
    };
    for path in encrypted_files(dir).into_iter().filter(|path| older(path)) {
        // (Read again under the lock: it may have been saved since)
        let _writing = writing();
        let Ok(passphrase) = get_passphrase() else { return };
        let Ok(existing) = fs::read(&path) else { continue };
        if !is_older(&existing) {
            continue;
        }
        let Ok(plain) = decrypt_bytes(passphrase.expose_secret(), &existing) else { continue };
        let written = encrypt_bytes(passphrase.expose_secret(), &plain).and_then(|bytes| crate::common::write_private(&path, &bytes).map_err(|err| err.to_string()));
        if let Err(err) = written {
            eprintln!("{path:?} keeps its older encryption: {err}");
        }
    }
}

/// Decrypt every data file with the old key and encrypt it with the new one, without
/// writing anything, so a failure before the keychain update changes nothing on disk.
fn reencrypt_files(
    dir: &Path,
    old_key: &str,
    new_key: &str,
) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
    let mut rekeyed = Vec::new();
    for path in encrypted_files(dir) {
        let existing = fs::read(&path).map_err(|err| err.to_string())?;
        if existing.is_empty() {
            continue;
        }
        match decrypt_bytes(old_key, &existing) {
            Ok(plain) => rekeyed.push((path, encrypt_bytes(new_key, &plain)?)),
            Err(_) => eprintln!("Skipping {:?}: not readable with the current key", path),
        }
    }
    Ok(rekeyed)
}

/// Put quarantined files back when the given key can read them. Returns how many were restored.
fn restore_unreadable_files(dir: &Path, passphrase: &str) -> usize {
    let mut quarantined: Vec<PathBuf> = data_folders(dir)
        .iter()
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().contains(UNREADABLE_SUFFIX))
        })
        .collect();
    quarantined.sort();
    let mut restored = 0;
    for path in quarantined {
        let readable = fs::read(&path)
            .map(|bytes| decrypt_bytes(passphrase, &bytes).is_ok())
            .unwrap_or(false);
        if !readable {
            continue;
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let original = name.split(UNREADABLE_SUFFIX).next().unwrap_or_default();
        if original.is_empty() {
            continue;
        }
        // What's in its place now is kept aside, never written over: it may hold everything saved since under
        // another key, not the blank data of a moment with the wrong key.
        let place = path.with_file_name(original);
        if place.exists() {
            let aside = path.with_file_name(format!("{}{}-{}", original, REPLACED_SUFFIX, Uuid::now_v7().simple()));
            if fs::rename(&place, &aside).is_err() {
                continue;
            }
            eprintln!("Kept the data file a restored one replaces at {:?}", aside);
        }
        if fs::rename(&path, &place).is_ok() {
            restored += 1;
        }
    }
    restored
}

fn has_readable_files(dir: &Path, passphrase: &str) -> bool {
    encrypted_files(dir).iter().any(|path| {
        fs::read(path)
            .map(|bytes| !bytes.is_empty() && decrypt_bytes(passphrase, &bytes).is_ok())
            .unwrap_or(false)
    })
}

/// Switch to a new passphrase, carrying all stored data over to it.
/// Returns true when data on disk now differs from what the app has in memory.
fn apply_new_passphrase(dir: &Path, new_key: String) -> Result<bool, String> {
    let _writing = writing();
    let old_key = get_passphrase()
        .ok()
        .map(|key| key.expose_secret().to_string());
    let rekeyed = match &old_key {
        Some(old_key) if *old_key != new_key => reencrypt_files(dir, old_key, &new_key)?,
        _ => Vec::new(),
    };
    let secret = SecretString::from(new_key.clone());
    // A process that keeps its key in memory only (a test, or a recording's first run) keeps a new key there too
    if !memory_only() {
        let entry = Entry::new(KEYCHAIN_SERVICE_NAME, KEYCHAIN_USERNAME)
            .map_err(|e| format!("Failed to create keychain entry: {:?}", e))?;
        entry
            .set_password(secret.expose_secret())
            .map_err(|e| format!("Failed to store new security key in keychain: {:?}", e))?;
    }
    if let Ok(mut cache) = MEMORY_PASSPHRASE.lock() {
        *cache = Some(new_key.clone());
    }
    for (path, bytes) in rekeyed {
        crate::common::write_private(&path, &bytes)
            .map_err(|err| format!("Failed to re-encrypt {:?}: {}", path, err))?;
    }
    let restored = restore_unreadable_files(dir, &new_key);
    Ok(restored > 0 || (old_key.is_none() && has_readable_files(dir, &new_key)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// How many saves of `file` hold its turn or wait for it (`in_save_order`).
    pub(crate) fn saves_of(app: &AppCtx, file: &str) -> usize {
        SAVE_GATES.lock().unwrap().get(&gate_key(app, file)).map_or(0, |gate| Arc::strong_count(gate) - 1)
    }

    /// Waits on a test's runtime until `done`, failing the test when it never is (a minute).
    pub(crate) async fn until(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "{what} never happened");
            tokio::task::yield_now().await;
        }
    }

    /// Runs `save` (a save of `file` begun now) while a save of `file` begun before it is still writing, which writes
    /// with `older` once let go, and gives what `save` answered. `save` must wait its turn and write after the older
    /// one, so the newer state is what's left on disk; writing at once, it's written over by the older one.
    pub(crate) async fn lands_after_an_older_save<T: Send + 'static>(
        app: &AppCtx,
        file: &'static str,
        older: impl Future<Output = ()> + Send + 'static,
        save: impl Future<Output = T> + Send + 'static,
    ) -> T {
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let older = {
            let app = app.clone();
            tokio::spawn(async move {
                in_save_order(&app, file, async move {
                    let _ = held.await;
                    older.await;
                })
                .await
            })
        };
        until("the older save taking its turn", || saves_of(app, file) == 1).await;
        let save = tokio::spawn(save);
        until("the save waiting its turn or done", || save.is_finished() || saves_of(app, file) == 2).await;
        release.send(()).unwrap();
        older.await.unwrap();
        save.await.unwrap()
    }

    /// App data read a second time while the first read was adopted and changed since never replaces it: the app's
    /// data holds every change made since, which the older read doesn't.
    #[test]
    fn a_second_read_never_replaces_app_data_adopted_and_changed_since() {
        let state: SharedAppData = Arc::new(Mutex::new(TaskProxyData::new()));
        let on_disk = || {
            let mut read = TaskProxyData::new();
            read.is_saved = true;
            read.data.insert(String::from("region"), serde_json::json!("eu"));
            read
        };
        let (first, adopted) = adopt_read(&state, None, on_disk()).unwrap();
        assert!(adopted && first.is_saved);
        state.lock().unwrap().data.insert(String::from("region"), serde_json::json!("changed since"));
        let (second, adopted) = adopt_read(&state, None, on_disk()).unwrap();
        assert!(!adopted, "the older read isn't adopted");
        assert_eq!(second.data["region"], serde_json::json!("changed since"));
        assert_eq!(state.lock().unwrap().data["region"], serde_json::json!("changed since"));
    }

    /// A save begun while another of the same file is between reading its state and writing it waits its turn, and
    /// reads the state only then: so the newest state is always the one written last. Another file's saves don't wait.
    #[tokio::test(flavor = "current_thread")]
    async fn saves_of_one_file_are_written_in_the_order_their_state_was_read() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let state = Arc::new(Mutex::new(String::from("old")));
        let written = Arc::new(Mutex::new(Vec::new()));
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        // The first save has read the state and waits to write it (as on a slow disk)
        let first = {
            let (app, state, written) = (app.clone(), state.clone(), written.clone());
            tokio::spawn(async move {
                in_save_order(&app, "one.enc", async {
                    let read = state.lock().unwrap().clone();
                    let _ = held.await;
                    written.lock().unwrap().push(read);
                })
                .await
            })
        };
        tokio::task::yield_now().await;
        // The state changes, and a second save of it begins; so does a save of another file
        *state.lock().unwrap() = String::from("new");
        let second = {
            let (app, state, written) = (app.clone(), state.clone(), written.clone());
            tokio::spawn(async move {
                in_save_order(&app, "one.enc", async {
                    let read = state.lock().unwrap().clone();
                    written.lock().unwrap().push(read);
                })
                .await
            })
        };
        let other = {
            let (app, written) = (app.clone(), written.clone());
            tokio::spawn(async move { in_save_order(&app, "other.enc", async { written.lock().unwrap().push(String::from("other")) }).await })
        };
        other.await.unwrap();
        assert_eq!(*written.lock().unwrap(), ["other"], "another file's save doesn't wait, and the second of this one does");
        release.send(()).unwrap();
        first.await.unwrap();
        second.await.unwrap();
        assert_eq!(*written.lock().unwrap(), ["other", "old", "new"]);
    }

    /// A key kept in memory is used as it is; with none, a process that keeps its key in memory only has no key and
    /// never asks the keychain, and any other asks the keychain once and keeps what it gave.
    #[test]
    fn a_memory_only_process_without_a_key_has_none_and_never_asks_the_keychain() {
        let key = |k: Result<SecretString, String>| k.map(|k| k.expose_secret().to_string());
        let never = || -> Result<String, String> { panic!("the keychain was asked") };
        assert_eq!(key(passphrase_from(&mut Some(String::from("kept")), true, never)), Ok(String::from("kept")));
        assert!(key(passphrase_from(&mut None, true, never)).unwrap_err().contains("memory only"));
        let mut cache = None;
        assert_eq!(key(passphrase_from(&mut cache, false, || Ok(String::from("from keychain")))), Ok(String::from("from keychain")));
        assert_eq!(cache.as_deref(), Some("from keychain"));
        assert!(key(passphrase_from(&mut None, false, || Err(String::from("no keychain")))).is_err());
    }

    /// This crate's tests never reach the keychain, so a test that saves acts the same here as on CI, which has none,
    /// and every test shares one key, so one test's key never changes under another's.
    /// With `test-support` (another crate's tests, snapshots, recordings), the process starts with the throwaway key
    /// rather than reading the keychain, keeps a key it was given, and has none once one was forgotten (a first run).
    /// (2026-12-07: native Settings tests read this computer's keychain, so they passed here and failed on CI.)
    #[test]
    fn a_test_support_process_starts_with_the_throwaway_key() {
        assert_eq!(kept_key(&None, false).as_deref(), Some(THROWAWAY_KEY));
        assert_eq!(kept_key(&Some(String::from("given")), false).as_deref(), Some("given"));
        assert_eq!(kept_key(&None, true), None);
    }

    #[test]
    fn tests_share_one_key_and_never_reach_the_keychain() {
        assert!(memory_only());
        assert_eq!(get_passphrase().unwrap().expose_secret(), THROWAWAY_KEY);
    }

    /// `plain` encrypted as the app did before 2026-12-22.
    fn older_bytes(passphrase: &str, plain: &[u8]) -> Vec<u8> {
        let nonce = Nonce::<Aes256Gcm>::generate();
        [nonce.to_vec(), older_cipher(passphrase).encrypt(&nonce, plain).unwrap()].concat()
    }

    /// Files are encrypted with a key made by Argon2id and never by the older way, which is still read; a file whose
    /// salt was changed isn't.
    #[test]
    fn a_file_is_written_with_a_key_that_is_slow_to_guess() {
        assert_eq!(decrypt_bytes("key", &older_bytes("key", b"before")).unwrap(), b"before");
        let mut sealed = encrypt_bytes("key", b"now").unwrap();
        assert!(sealed.starts_with(STRONG) && is_older(&older_bytes("key", b"before")) && !is_older(&sealed));
        let salt: Salt = sealed[STRONG.len()..][..SALT_LENGTH].try_into().unwrap();
        assert_ne!(key_for("key", &salt).unwrap().as_slice(), Sha256::digest(b"key").as_slice());
        assert_ne!(key_for("key", &salt).unwrap(), key_for("key", &[7; SALT_LENGTH]).unwrap(), "another salt, another key");
        assert_eq!(decrypt_bytes("key", &sealed).unwrap(), b"now");
        sealed[STRONG.len()] ^= 1;
        assert!(decrypt_bytes("key", &sealed).is_err());
        assert!(decrypt_bytes("key", STRONG).unwrap_err().contains("corrupted"));
    }

    /// As the app starts, files from before are written again with the stronger key, those in folders too, with what
    /// they hold kept; one the key can't read stays as it was.
    #[test]
    fn older_files_are_converted_and_unreadable_ones_left() {
        let dir = tempfile::tempdir().unwrap();
        let (chats, other) = (dir.path().join("ai-chats"), dir.path().join("other.enc"));
        fs::create_dir(&chats).unwrap();
        let files = [dir.path().join("app.data.enc"), chats.join("one.enc")];
        for file in &files {
            fs::write(file, older_bytes(THROWAWAY_KEY, b"kept")).unwrap();
        }
        let unreadable = older_bytes("another key", b"theirs");
        fs::write(&other, &unreadable).unwrap();
        strengthen_older_files(dir.path());
        for file in &files {
            assert!(!is_older(&fs::read(file).unwrap()), "{file:?}");
            assert_eq!(read_encrypted_now(file).unwrap().unwrap(), b"kept");
        }
        assert_eq!(fs::read(&other).unwrap(), unreadable);
        // Converted once: the next start leaves them alone
        let before = fs::read(&files[0]).unwrap();
        strengthen_older_files(dir.path());
        assert_eq!(fs::read(&files[0]).unwrap(), before);
    }

    #[test]
    fn encrypted_round_trip_requires_the_right_key() {
        let encrypted = encrypt_bytes("right", b"secret").unwrap();
        assert_eq!(decrypt_bytes("right", &encrypted).unwrap(), b"secret");
        assert!(decrypt_bytes("wrong", &encrypted).is_err());
        assert!(decrypt_bytes("right", b"short").is_err());
    }

    #[test]
    fn saving_with_a_different_key_preserves_the_unreadable_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.data.enc");
        store_encrypted(&path, "original", b"precious").unwrap();
        store_encrypted(&path, "other", b"blank").unwrap();
        let current = fs::read(&path).unwrap();
        assert_eq!(decrypt_bytes("other", &current).unwrap(), b"blank");
        assert_eq!(restore_unreadable_files(dir.path(), "wrong"), 0);
        assert_eq!(restore_unreadable_files(dir.path(), "original"), 1);
        let restored = fs::read(&path).unwrap();
        assert_eq!(decrypt_bytes("original", &restored).unwrap(), b"precious");
    }

    /// A file kept aside is restored without destroying what was saved in its place since: that is kept aside in
    /// turn, readable with the key again.
    #[test]
    fn restoring_a_file_kept_aside_keeps_what_was_saved_in_its_place() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.data.enc");
        store_encrypted(&path, "original", b"precious").unwrap();
        store_encrypted(&path, "other", b"weeks of work since").unwrap();
        // The first key is entered again: what's there is carried over to it, then the file kept aside comes back
        for (file, bytes) in reencrypt_files(dir.path(), "other", "original").unwrap() {
            write_atomic(&file, &bytes).unwrap();
        }
        assert_eq!(restore_unreadable_files(dir.path(), "original"), 1);
        assert_eq!(decrypt_bytes("original", &fs::read(&path).unwrap()).unwrap(), b"precious");
        let aside: Vec<PathBuf> = fs::read_dir(dir.path()).unwrap().flatten().map(|entry| entry.path()).filter(|file| file.to_string_lossy().contains(REPLACED_SUFFIX)).collect();
        assert_eq!(aside.len(), 1, "what was in its place is kept");
        assert_eq!(decrypt_bytes("original", &fs::read(&aside[0]).unwrap()).unwrap(), b"weeks of work since");
        // (Kept aside under a name that is neither a data file's nor one to restore)
        assert!(encrypted_files(dir.path()).iter().all(|file| *file != aside[0]));
        assert_eq!(restore_unreadable_files(dir.path(), "original"), 0);
    }

    #[test]
    fn saving_with_the_same_key_creates_no_quarantine_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.data.enc");
        store_encrypted(&path, "key", b"one").unwrap();
        store_encrypted(&path, "key", b"two").unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn rekeying_covers_every_data_file_and_writes_nothing_itself() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["app.data.enc", "projects.data.enc", "abc.enc", "abc.cp.enc"] {
            store_encrypted(&dir.path().join(name), "old", name.as_bytes()).unwrap();
        }
        fs::create_dir_all(dir.path().join("ai-chats/shop")).unwrap();
        for name in ["ai-chats/list.enc", "ai-chats/shop/chat.enc"] {
            store_encrypted(&dir.path().join(name), "old", Path::new(name).file_name().unwrap().to_string_lossy().as_bytes()).unwrap();
        }
        let rekeyed = reencrypt_files(dir.path(), "old", "new").unwrap();
        assert_eq!(rekeyed.len(), 6, "those in its folders too");
        assert!(has_readable_files(dir.path(), "old"));
        for (path, bytes) in rekeyed {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            assert_eq!(decrypt_bytes("new", &bytes).unwrap(), name.as_bytes());
        }
    }

    #[test]
    fn data_that_cannot_be_parsed_is_kept_aside_instead_of_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(APPDATA_FILENAME);
        store_encrypted(&path, "key", b"{\"unexpected\": true").unwrap();
        let result = parse_or_preserve::<TaskProxyData>(&path, b"{\"unexpected\": true");
        assert!(result.is_err());
        assert!(!path.exists());
        assert!(
            dir.path()
                .join(format!("{}{}", APPDATA_FILENAME, UNREADABLE_SUFFIX))
                .exists()
        );
    }

    /// Data that can't be parsed nor moved aside isn't said to be kept aside: the callers would carry on blank, and
    /// their next save would write over it.
    #[test]
    fn data_that_cannot_be_parsed_nor_moved_aside_is_never_said_to_be_kept() {
        let dir = tempfile::tempdir().unwrap();
        // (A folder that is a file: nothing in it can be moved, whoever runs the test)
        let not_a_folder = dir.path().join("not-a-folder");
        fs::write(&not_a_folder, b"").unwrap();
        let result = parse_or_preserve::<TaskProxyData>(&not_a_folder.join(APPDATA_FILENAME), b"{\"unexpected\": true");
        let err = result.unwrap_err();
        assert!(!err.starts_with(PRESERVED), "{err}");
    }

    #[test]
    fn data_that_parses_is_returned_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(PROJECTS_FILENAME);
        let json = br#"[{"name":"A","path":"/a"}]"#;
        store_encrypted(&path, "key", json).unwrap();
        let projects = parse_or_preserve::<Vec<Project>>(&path, json).unwrap();
        assert_eq!(projects[0].name, "A");
        assert!(path.exists());
    }
}
