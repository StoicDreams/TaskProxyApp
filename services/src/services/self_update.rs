//! The app's updates: `update.json` on the CDN (`UPDATE_ENDPOINT`) gives the newest version, its notes, and a signed
//! download per platform (`linux-x86_64`, `windows-x86_64`, `darwin-aarch64`), each checked with `UPDATE_KEY`
//! (minisign, as `tools/sign-update` signs them) before it's installed. The list is the one the Tauri app read, in the
//! same form, so the Tauri app's last update installs the native app over it.

use crate::prelude::*;
use minisign_verify::{PublicKey, Signature};

/// Where the list of releases is.
pub const UPDATE_ENDPOINT: &str = "https://cdn.myfi.ws/apps/task-proxy/update.json";

/// The key app updates, plugins and language packs are signed with (minisign's public key, as base64).
pub const UPDATE_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDIzMEM2NTAwMUY4MjFGRTMKUldUakg0SWZBR1VNSTdCanplL3VFL3pKS3hYakhJNmZrcURiNDVod0RBaTdmc0RPWWlIM1pmTGYK";

/// The largest download taken as an update.
const MOST: usize = 512 * 1024 * 1024;

/// A newer release, and where its download is.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub version: String,
    pub notes: Option<String>,
    pub url: String,
    pub signature: String,
}

/// This computer's platform, as `update.json` names it.
pub fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{}-{}", os, std::env::consts::ARCH)
}

/// Where this copy's updates come from in `update.json`: a Windows copy installed for everyone (by the MSI, in Program
/// Files) updates with the MSI (`windows-x86_64-msi`), as the per-user installer (`windows-x86_64`) would install a
/// second copy beside it, in the user's folder, while the shortcuts went on starting this one (2026-12-20: each start
/// ran the old version, which updated, until the next start).
pub fn platform_for(platform: &str, for_everyone: bool) -> String {
    if for_everyone && platform.starts_with("windows-") { format!("{platform}-msi") } else { platform.to_string() }
}

/// Whether the program at `exe` was installed for everyone: it's in one of the computer's Program Files folders.
pub fn installed_for_everyone(exe: &Path, program_files: &[String]) -> bool {
    let exe = exe.to_string_lossy().replace('/', "\\").to_lowercase();
    program_files.iter().filter(|dir| !dir.trim().is_empty()).any(|dir| {
        let dir = dir.replace('/', "\\").trim_end_matches('\\').to_lowercase();
        exe.starts_with(&format!("{dir}\\"))
    })
}

/// A version's three numbers, or None when it isn't one.
fn numbers(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version
        .trim()
        .trim_start_matches('v')
        .split(['.', '-', '+']);
    Some((
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ))
}

/// Whether `offered` is newer than `current`.
pub fn is_newer(offered: &str, current: &str) -> bool {
    matches!((numbers(offered), numbers(current)), (Some(offered), Some(current)) if offered > current)
}

/// Refuses `offered` in place of a newer installed `had`: an older one is signed too, so offered in its place it would
/// bring back what was fixed since. For plugins, language packs and theme packages.
pub(crate) fn not_older(name: &str, offered: &str, had: &str) -> Result<(), String> {
    if is_newer(had, offered) {
        return Err(format!("{name} {offered} is older than the one installed. Remove it first to go back to an older version."));
    }
    Ok(())
}

/// Notes as written for people: the release upload writes line ends escaped (`\\n`) into `update.json`, so notes with
/// no line end of their own have theirs read back (2026-12-07: a release's showed as one heading, `\\n` and all).
fn unescaped_notes(notes: &str) -> String {
    if notes.contains('\n') || !notes.contains("\\n") {
        return notes.to_string();
    }
    notes.replace("\\r\\n", "\n").replace("\\n", "\n").replace("\\t", "\t")
}

/// The release `update.json` offers for `platform`, when it is newer than `current`.
pub fn read_manifest(body: &[u8], platform: &str, current: &str) -> Result<Option<Offer>, String> {
    let manifest: Value = serde_json::from_slice(body)
        .map_err(|err| format!("The update list could not be read: {err}"))?;
    let version = manifest["version"].as_str().unwrap_or_default();
    if !is_newer(version, current) {
        return Ok(None);
    }
    // (The version names the installer's file in the temp folder: only what a version holds, never a folder)
    if !version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) {
        return Err(format!("The update list's version {version:?} isn't one."));
    }
    let download = &manifest["platforms"][platform];
    let (Some(url), Some(signature)) = (download["url"].as_str(), download["signature"].as_str())
    else {
        return Err(format!(
            "Task Proxy {version} has no download for this computer ({platform}) yet."
        ));
    };
    if !url.starts_with("https://") {
        return Err(String::from(
            "The update's download isn't on https, so it wasn't used.",
        ));
    }
    Ok(Some(Offer {
        version: version.to_string(),
        notes: manifest["notes"]
            .as_str()
            .map(unescaped_notes)
            .map(|notes| notes.trim().to_string())
            .filter(|notes| !notes.is_empty()),
        url: url.to_string(),
        signature: signature.to_string(),
    }))
}

fn decode(text: &str) -> Result<String, String> {
    let bytes = general_purpose::STANDARD
        .decode(text.trim())
        .map_err(|_| String::from("The update's signature is not valid base64."))?;
    String::from_utf8(bytes).map_err(|_| String::from("The update's signature is not text."))
}

/// Checks a download against its signature, both as base64 (minisign's text, as `tools/sign-update` writes it).
pub fn verify(data: &[u8], signature: &str, public_key: &str) -> Result<(), String> {
    let key = PublicKey::decode(&decode(public_key)?)
        .map_err(|err| format!("The signing key could not be read: {err}"))?;
    let signature = Signature::decode(&decode(signature)?)
        .map_err(|err| format!("The update's signature could not be read: {err}"))?;
    key.verify(data, &signature, false)
        .map_err(|_| String::from("The update's signature doesn't match, so it wasn't installed."))
}

/// Whether a signature that checked out is of the release offered: it names its version, which is signed with it, so an
/// old release (or anything else the same key signed) is never installed as a new one.
fn signed_as(signature: &str, version: &str) -> Result<(), String> {
    let signature = Signature::decode(&decode(signature)?).map_err(|err| format!("The update's signature could not be read: {err}"))?;
    match signature.trusted_comment().split('\t').find_map(|part| part.strip_prefix("version:")) {
        Some(signed) if signed == version => Ok(()),
        Some(signed) => Err(format!("The update was signed as {signed}, not {version}, so it wasn't installed.")),
        None => Err(String::from("The update's signature names no version, so it wasn't installed.")),
    }
}

/// How much a manifest of releases may be.
const MANIFEST_MOST: usize = 1024 * 1024;

/// Asks `endpoint` for a release of `platform` newer than `current`, through this computer (`os::process`: in tests
/// and recordings a played one with no network).
pub async fn check(endpoint: &str, platform: &str, current: &str) -> Result<Option<Offer>, String> {
    check_with(crate::os::process().as_ref(), endpoint, platform, current).await
}

/// `check`, through `os`.
pub async fn check_with(
    os: &dyn crate::os::Os,
    endpoint: &str,
    platform: &str,
    current: &str,
) -> Result<Option<Offer>, String> {
    let answer = os
        .http_get(crate::os::HttpGet {
            url: endpoint.to_string(),
            headers: vec![(String::from("Accept"), String::from("application/json"))],
            most: MANIFEST_MOST,
            // (A redirect to plain http is refused too)
            https_only: true,
            timeout: Duration::from_secs(30),
        })
        .await
        .map_err(|err| format!("Updates couldn't be checked: {err}"))?;
    if !answer.is_success() {
        return Err(format!("Updates couldn't be checked: the server answered {}.", answer.status));
    }
    read_manifest(&answer.body, platform, current)
}

/// Downloads the offer, and checks it was signed with `public_key`.
pub async fn download(offer: &Offer, public_key: &str) -> Result<Vec<u8>, String> {
    download_with(crate::os::process().as_ref(), offer, public_key).await
}

/// `download`, through `os`.
pub async fn download_with(
    os: &dyn crate::os::Os,
    offer: &Offer,
    public_key: &str,
) -> Result<Vec<u8>, String> {
    let answer = os
        .http_get(crate::os::HttpGet {
            url: offer.url.clone(),
            headers: Vec::new(),
            most: MOST,
            https_only: true,
            timeout: Duration::from_secs(30 * 60),
        })
        .await
        .map_err(|err| {
            if err.contains("larger than") {
                String::from("The update is larger than an update can be.")
            } else {
                format!("The update couldn't be downloaded: {err}")
            }
        })?;
    if !answer.is_success() {
        return Err(format!("The update couldn't be downloaded: the server answered {}.", answer.status));
    }
    verify(&answer.body, &offer.signature, public_key)?;
    signed_as(&offer.signature, &offer.version)?;
    Ok(answer.body)
}

/// Replaces the AppImage at `path` with `bytes`, keeping it runnable. The new file is written beside it and moved
/// over it, so a failure leaves the old one.
pub fn replace_appimage(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let next = path.with_extension("update");
    // (On the disk before it takes the old one's place: moved over it while still only in memory, a power cut then
    // left an empty file where Task Proxy was)
    fs::File::create(&next)
        .and_then(|mut file| {
            io::Write::write_all(&mut file, bytes)?;
            file.sync_all()
        })
        .map_err(|err| {
            let _ = fs::remove_file(&next);
            format!("The update couldn't be written: {err}")
        })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&next, fs::Permissions::from_mode(0o755))
            .map_err(|err| format!("The update couldn't be made runnable: {err}"))?;
    }
    fs::rename(&next, path).map_err(|err| {
        let _ = fs::remove_file(&next);
        format!("The update couldn't replace Task Proxy: {err}")
    })
}

/// The Windows installer's arguments for an update: passive mode shows progress without asking anything, and `/R`
/// starts the app again once it's installed, as the app says it will.
pub(crate) const WINDOWS_INSTALLER_ARGS: [&str; 2] = ["/P", "/R"];

/// What runs an MSI update (`msi`, the downloaded file) and starts the app again (`exe`) once it's installed: msiexec
/// shows its progress without asking anything but Windows' own permission, as installing for everyone needs.
pub(crate) fn msi_update_command(msi: &Path, exe: &Path) -> Vec<String> {
    let line = format!("start \"\" /wait msiexec /i \"{}\" /passive /norestart & start \"\" \"{}\"", msi.display(), exe.display());
    vec![String::from("/c"), line]
}

/// Installs a verified download for this computer. Returns whether the app should restart into it; on Windows the
/// installer is started instead, and it replaces the app once this copy ends (the MSI's, `for_everyone`, in msiexec).
pub fn install(bytes: &[u8], version: &str, for_everyone: bool) -> Result<bool, String> {
    if cfg!(target_os = "linux") {
        let Some(appimage) = std::env::var_os("APPIMAGE") else {
            return Err(String::from(
                "This copy of Task Proxy was installed by a package manager, so update it there.",
            ));
        };
        replace_appimage(Path::new(&appimage), bytes)?;
        Ok(true)
    } else if cfg!(windows) && for_everyone {
        let msi = std::env::temp_dir().join(format!("Task Proxy {version}.msi"));
        fs::write(&msi, bytes).map_err(|err| format!("The installer couldn't be written: {err}"))?;
        let exe = std::env::current_exe().map_err(|err| err.to_string())?;
        std::process::Command::new("cmd")
            .args(msi_update_command(&msi, &exe))
            .spawn()
            .map_err(|err| format!("The installer couldn't start: {err}"))?;
        Ok(false)
    } else if cfg!(windows) {
        let installer = std::env::temp_dir().join(format!("Task Proxy {version} setup.exe"));
        fs::write(&installer, bytes)
            .map_err(|err| format!("The installer couldn't be written: {err}"))?;
        std::process::Command::new(&installer)
            .args(WINDOWS_INSTALLER_ARGS)
            .spawn()
            .map_err(|err| format!("The installer couldn't start: {err}"))?;
        Ok(false)
    } else {
        // A macOS update is the .app bundle as a .tar.gz, unpacked beside the running one, then put in its place.
        let exe = std::env::current_exe().map_err(|err| err.to_string())?;
        let bundle = exe
            .ancestors()
            .find(|path| path.extension().is_some_and(|ext| ext == "app"))
            .ok_or_else(|| {
                String::from(
                    "Task Proxy isn't running from an app bundle, so it can't update itself.",
                )
            })?
            .to_path_buf();
        let parent = bundle.parent().ok_or("The app bundle has no folder.")?;
        let archive = std::env::temp_dir().join(format!("task-proxy-{version}.app.tar.gz"));
        fs::write(&archive, bytes)
            .map_err(|err| format!("The update couldn't be written: {err}"))?;
        // (Unpacked over the running bundle, an update cut short left it half old and half new, and it didn't open)
        let staging = parent.join(format!(".task-proxy-update-{version}"));
        let _ = fs::remove_dir_all(&staging);
        let unpacked = fs::create_dir_all(&staging)
            .map_err(|err| format!("The update couldn't be unpacked: {err}"))
            .and_then(|_| {
                std::process::Command::new("tar")
                    .arg("-xzf")
                    .arg(&archive)
                    .arg("-C")
                    .arg(&staging)
                    .status()
                    .map_err(|err| format!("The update couldn't be unpacked: {err}"))
            })
            .and_then(|status| {
                if status.success() { unpacked_bundle(&staging) } else { Err(String::from("The update couldn't be unpacked.")) }
            })
            .and_then(|unpacked| swap_bundle(&bundle, &unpacked));
        let _ = fs::remove_file(&archive);
        let _ = fs::remove_dir_all(&staging);
        unpacked.map(|_| true)
    }
}

/// The one app bundle an update unpacked into `folder`.
fn unpacked_bundle(folder: &Path) -> Result<PathBuf, String> {
    let bundles: Vec<PathBuf> = fs::read_dir(folder)
        .map_err(|err| format!("The update couldn't be unpacked: {err}"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && path.extension().is_some_and(|ext| ext == "app"))
        .collect();
    match bundles.as_slice() {
        [bundle] => Ok(bundle.clone()),
        _ => Err(String::from("The update isn't one app bundle, so it wasn't installed.")),
    }
}

/// Puts the bundle `new` in the place of `bundle`, each moved whole: the old one is moved aside first, and put back
/// when the new one can't take its place, so Task Proxy is never left half replaced or missing.
fn swap_bundle(bundle: &Path, new: &Path) -> Result<(), String> {
    let name = bundle.file_name().ok_or("The app bundle has no name.")?.to_string_lossy().to_string();
    let aside = bundle.with_file_name(format!(".{name}.old"));
    let _ = fs::remove_dir_all(&aside);
    fs::rename(bundle, &aside).map_err(|err| format!("The update couldn't replace Task Proxy: {err}"))?;
    if let Err(err) = fs::rename(new, bundle) {
        let _ = fs::rename(&aside, bundle);
        return Err(format!("The update couldn't replace Task Proxy, so it was left as it was: {err}"));
    }
    let _ = fs::remove_dir_all(&aside);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_older_package_never_replaces_a_newer_one() {
        assert!(super::not_older("Rust", "2.9.0", "2.10.0").unwrap_err().contains("older"));
        assert!(super::not_older("Rust", "2.10.0", "2.10.0").is_ok(), "the same again");
        assert!(super::not_older("Rust", "2.11.0", "2.10.0").is_ok());
    }

    /// An update on Windows restarts the app, as "Update installed and app restarting" says: NSIS starts it again
    /// only when asked with `/R`.
    #[test]
    fn a_copy_installed_for_everyone_updates_with_the_msi() {
        let program_files = [String::from("C:\\Program Files"), String::new(), String::from("C:\\Program Files (x86)\\")];
        assert!(super::installed_for_everyone(Path::new("C:\\Program Files\\Task Proxy\\taskproxy-native.exe"), &program_files));
        assert!(super::installed_for_everyone(Path::new("c:/program files (x86)/Task Proxy/Task Proxy.exe"), &program_files));
        assert!(!super::installed_for_everyone(Path::new("C:\\Users\\me\\AppData\\Local\\Task Proxy\\taskproxy-native.exe"), &program_files));
        assert!(!super::installed_for_everyone(Path::new("C:\\Program Files Extra\\Task Proxy\\x.exe"), &program_files), "only inside the folder");
        assert_eq!(super::platform_for("windows-x86_64", true), "windows-x86_64-msi");
        assert_eq!(super::platform_for("windows-x86_64", false), "windows-x86_64");
        assert_eq!(super::platform_for("linux-x86_64", true), "linux-x86_64");
        let command = super::msi_update_command(Path::new("C:\\Temp\\Task Proxy 2.3.4.msi"), Path::new("C:\\Program Files\\Task Proxy\\taskproxy-native.exe"));
        assert_eq!(command[0], "/c");
        assert!(command[1].contains("msiexec /i \"C:\\Temp\\Task Proxy 2.3.4.msi\" /passive"), "{}", command[1]);
        assert!(command[1].ends_with("start \"\" \"C:\\Program Files\\Task Proxy\\taskproxy-native.exe\""), "started again once installed: {}", command[1]);
    }

    #[test]
    fn the_windows_installer_restarts_the_app_without_asking() {
        assert_eq!(super::WINDOWS_INSTALLER_ARGS, ["/P", "/R"]);
    }

    use super::*;

    const KEY: &str = include_str!("../../tests/fixtures/plugins/test-signing.key.pub");
    const SIGNED: &[u8] = include_bytes!("../../tests/fixtures/plugins/test/plugin.wasm");
    const SIGNATURE: &str = include_str!("../../tests/fixtures/plugins/test/plugin.wasm.sig");
    /// A release signed as tools/sign-update signs one, as version 2.4.0, by a key made for this test alone.
    const RELEASE: &[u8] = b"the app";
    const RELEASE_KEY: &str = include_str!("../../tests/fixtures/update/release.key.pub");
    const RELEASE_SIGNATURE: &str = include_str!("../../tests/fixtures/update/app.sig");

    fn manifest(version: &str, url: &str) -> Vec<u8> {
        serde_json::json!({
            "version": version,
            "notes": "  Fixes.  ",
            "platforms": {
                "linux-x86_64": { "url": url, "signature": "c2ln" },
                "darwin-aarch64": { "url": "https://cdn.example/other.app.tar.gz", "signature": "c2ln" }
            }
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn only_a_newer_version_is_offered() {
        assert!(is_newer("2.3.10", "2.3.9"));
        assert!(is_newer("v3.0.0", "2.9.9"));
        assert!(!is_newer("2.3.9", "2.3.9"));
        assert!(!is_newer("2.3.8", "2.3.9"));
        assert!(!is_newer("not a version", "2.3.9"));
    }

    /// The version is part of the installer's file name, so one holding a path (`2.4.0+../../x`) is refused, never
    /// written outside the temp folder.
    #[test]
    fn a_version_holding_more_than_a_version_is_refused() {
        for bad in ["2.4.0+../../evil", "2.4.0-a/b", "2.4.0-a b", "2.4.0+a\\b"] {
            let body = manifest(bad, "https://cdn.example/native.AppImage");
            assert!(read_manifest(&body, "linux-x86_64", "2.3.9").is_err(), "{bad}");
        }
        let body = manifest("2.4.0-beta.1+build.7", "https://cdn.example/native.AppImage");
        assert!(read_manifest(&body, "linux-x86_64", "2.3.9").unwrap().is_some());
    }

    #[test]
    fn the_download_for_this_platform_is_offered_with_its_notes() {
        let body = manifest("2.4.0", "https://cdn.example/native.AppImage");
        let offer = read_manifest(&body, "linux-x86_64", "2.3.9")
            .unwrap()
            .unwrap();
        assert_eq!(
            offer,
            Offer {
                version: "2.4.0".into(),
                notes: Some("Fixes.".into()),
                url: "https://cdn.example/native.AppImage".into(),
                signature: "c2ln".into()
            }
        );
        assert_eq!(
            read_manifest(&body, "linux-x86_64", "2.4.0").unwrap(),
            None
        );
    }

    #[test]
    fn notes_written_with_escaped_line_ends_read_as_lines() {
        assert_eq!(unescaped_notes("# Release Notes\\n\\nRelease 2.4.5."), "# Release Notes\n\nRelease 2.4.5.");
        assert_eq!(unescaped_notes("Line one\nUse `\\n` in strings."), "Line one\nUse `\\n` in strings.", "real line ends: as written");
        let mut body: serde_json::Value = serde_json::from_slice(&manifest("2.4.0", "https://cdn.example/native.AppImage")).unwrap();
        body["notes"] = serde_json::json!("# Release Notes\\n\\nFixes.");
        let offer = read_manifest(body.to_string().as_bytes(), "linux-x86_64", "2.3.9").unwrap().unwrap();
        assert_eq!(offer.notes.as_deref(), Some("# Release Notes\n\nFixes."));
    }

    #[test]
    fn a_release_with_no_download_here_or_one_not_on_https_says_so() {
        let body = manifest("2.4.0", "https://cdn.example/native.AppImage");
        assert!(
            read_manifest(&body, "windows-x86_64", "2.3.9")
                .unwrap_err()
                .contains("no download for this computer")
        );
        let plain = manifest("2.4.0", "http://cdn.example/native.AppImage");
        assert!(
            read_manifest(&plain, "linux-x86_64", "2.3.9")
                .unwrap_err()
                .contains("https")
        );
        assert!(read_manifest(b"not json", "linux-x86_64", "2.3.9").is_err());
    }

    #[test]
    fn a_download_is_used_only_with_its_own_signature() {
        verify(SIGNED, SIGNATURE, KEY).unwrap();
        let mut changed = SIGNED.to_vec();
        changed[0] ^= 1;
        assert!(
            verify(&changed, SIGNATURE, KEY)
                .unwrap_err()
                .contains("doesn't match")
        );
        assert!(verify(SIGNED, "not base64!", KEY).is_err());
    }

    #[tokio::test]
    async fn an_update_is_checked_and_downloaded_through_the_computer_never_reaching_the_cdn_in_a_test() {
        let played = crate::os::Played::new();
        let url = "https://cdn.example/native.AppImage";
        played
            .answer(UPDATE_ENDPOINT, 200, manifest("2.4.0", url))
            .answer(url, 200, RELEASE);
        let offer = check_with(&played, UPDATE_ENDPOINT, "linux-x86_64", "2.3.9")
            .await
            .unwrap()
            .unwrap();
        let offer = Offer { signature: RELEASE_SIGNATURE.into(), ..offer };
        assert_eq!(download_with(&played, &offer, RELEASE_KEY).await.unwrap(), RELEASE);
        // (An old release offered as a newer one, and a signature naming no version, are signed too, and refused)
        let as_newer = Offer { version: "2.5.0".into(), ..offer.clone() };
        assert!(download_with(&played, &as_newer, RELEASE_KEY).await.unwrap_err().contains("signed as 2.4.0, not 2.5.0"));
        let other = "https://cdn.example/plugin.wasm";
        played.answer(other, 200, SIGNED);
        let unnamed = Offer { url: other.into(), signature: SIGNATURE.into(), ..offer.clone() };
        assert!(download_with(&played, &unnamed, KEY).await.unwrap_err().contains("names no version"));
        assert_eq!(played.asked()[0].headers, [("Accept".into(), "application/json".into())]);
        assert!(played.asked().iter().all(|asked| asked.https_only), "the manifest and the download are asked over https only");
        // A test's own computer has no network, so the CDN is never asked
        assert!(check(UPDATE_ENDPOINT, "linux-x86_64", "2.3.9").await.unwrap_err().contains("no network"));
        let gone = crate::os::Played::new();
        gone.answer(url, 404, "");
        assert!(download_with(&gone, &offer, KEY).await.unwrap_err().contains("404"));
    }

    #[test]
    fn this_platform_is_named_as_update_json_names_it() {
        let name = platform();
        assert!(
            ["linux-", "windows-", "darwin-"]
                .iter()
                .any(|os| name.starts_with(os)),
            "{name}"
        );
        assert!(!name.contains("macos"));
    }

    /// A macOS update takes the bundle's place whole, the one bundle it unpacked; one that can't take its place leaves
    /// the bundle as it was, never missing.
    #[test]
    fn an_app_bundle_is_replaced_whole_or_left_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("Task Proxy.app");
        fs::create_dir_all(bundle.join("Contents")).unwrap();
        fs::write(bundle.join("Contents/version"), "old").unwrap();
        let staging = dir.path().join(".task-proxy-update-2.4.0");
        assert!(unpacked_bundle(&staging).is_err(), "nothing unpacked");
        fs::create_dir_all(staging.join("Task Proxy.app/Contents")).unwrap();
        fs::write(staging.join("Task Proxy.app/Contents/version"), "new").unwrap();
        let unpacked = unpacked_bundle(&staging).unwrap();
        // One that can't take its place (gone, as an unpacking cut short leaves it): the old one stays
        assert!(swap_bundle(&bundle, &staging.join("Missing.app")).is_err());
        assert_eq!(fs::read_to_string(bundle.join("Contents/version")).unwrap(), "old");
        swap_bundle(&bundle, &unpacked).unwrap();
        assert_eq!(fs::read_to_string(bundle.join("Contents/version")).unwrap(), "new");
        let left: Vec<String> = fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        assert!(!left.iter().any(|name| name.ends_with(".old")), "{left:?}");
        fs::create_dir_all(staging.join("Other.app")).unwrap();
        fs::create_dir_all(staging.join("Task Proxy.app")).unwrap();
        assert!(unpacked_bundle(&staging).unwrap_err().contains("one app bundle"));
    }

    #[cfg(unix)]
    #[test]
    fn an_appimage_is_replaced_whole_and_stays_runnable() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Task Proxy.AppImage");
        fs::write(&path, b"old").unwrap();
        replace_appimage(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o755
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
