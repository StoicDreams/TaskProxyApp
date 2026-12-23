//! `sign-update --version <version> <file>...`: writes `<file>.sig` beside each file, its minisign signature for the app's updater
//! (`services/src/services/self_update.rs`, which checks it with the app's update key before installing).
//!
//! The key is `UPDATE_SIGNING_KEY`: a minisign secret key file's text, as base64 (as Tauri's signer kept it, so the
//! Tauri app's last update can install the native app). Its password is `UPDATE_SIGNING_KEY_PASSWORD`. A `.sig` file
//! holds the minisign signature's text as base64, with the file's name, when it was signed and the release's version as its
//! trusted comment, which is signed too: the app installs only what was signed as the version it's offered as.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::path::Path;

/// `data`'s signature for the updater, by the secret key `key` (base64 of its file's text) and `password`; `name` and
/// `when` (seconds since 1970) and the release's `version` go in its trusted comment.
pub fn signature(key: &str, password: &str, data: &[u8], name: &str, when: u64, version: &str) -> Result<String, String> {
    let text = STANDARD
        .decode(key.trim())
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .ok_or("The signing key isn't base64 text.")?;
    let secret = minisign::SecretKeyBox::from_string(&text)
        .and_then(|b| b.into_secret_key(Some(password.to_string())))
        .map_err(|err| format!("The signing key couldn't be read: {err}"))?;
    let trusted = format!("timestamp:{when}\tfile:{name}\tversion:{version}");
    let signed = minisign::sign(None, &secret, data, Some(&trusted), Some("signature from Task Proxy's release"))
        .map_err(|err| format!("Signing failed: {err}"))?;
    Ok(STANDARD.encode(signed.to_string()))
}

fn sign_file(key: &str, password: &str, path: &Path, when: u64, version: &str) -> Result<(), String> {
    let data = std::fs::read(path).map_err(|err| format!("{} couldn't be read: {err}", path.display()))?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let sig = signature(key, password, &data, &name, when, version)?;
    let out = path.with_file_name(format!("{name}.sig"));
    std::fs::write(&out, sig).map_err(|err| format!("{} couldn't be written: {err}", out.display()))
}

fn main() {
    let mut files: Vec<String> = std::env::args().skip(1).collect();
    let version = if files.len() > 2 && files[0] == "--version" { files.drain(..2).nth(1).unwrap_or_default() } else { String::new() };
    let key = std::env::var("UPDATE_SIGNING_KEY").unwrap_or_default();
    let password = std::env::var("UPDATE_SIGNING_KEY_PASSWORD").unwrap_or_default();
    if version.is_empty() || files.is_empty() || key.trim().is_empty() {
        eprintln!("Usage: UPDATE_SIGNING_KEY=... UPDATE_SIGNING_KEY_PASSWORD=... sign-update --version <version> <file>...");
        std::process::exit(2);
    }
    let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    for file in files {
        match sign_file(&key, &password, Path::new(&file), when, &version) {
            Ok(()) => println!("Signed {file}"),
            Err(err) => {
                eprintln!("{err}");
                std::process::exit(1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A key pair as base64 of each key file's text (the public one as the app holds its update key): Ed25519, as the
    /// release's key is (minisign's new default, SLH-DSA, is one the app's updater doesn't read).
    fn keys(password: &str) -> (String, String) {
        let pair = minisign::KeyPair::generate_encrypted_keypair(minisign::KeyAlgorithm::Ed25519, Some(password.to_string())).unwrap();
        let secret = STANDARD.encode(pair.sk.to_box(None).unwrap().to_string());
        let public = STANDARD.encode(pair.pk.to_box().unwrap().to_string());
        (secret, public)
    }

    /// The check the app makes (self_update::verify).
    fn verifies(public: &str, data: &[u8], sig: &str) -> bool {
        let text = |b64: &str| String::from_utf8(STANDARD.decode(b64).unwrap()).unwrap();
        let key = minisign_verify::PublicKey::decode(&text(public)).unwrap();
        let sig = minisign_verify::Signature::decode(&text(sig)).unwrap();
        key.verify(data, &sig, false).is_ok()
    }

    #[test]
    fn a_file_signed_verifies_as_the_app_checks_updates_and_a_changed_one_doesnt() {
        let (secret, public) = keys("pw");
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("Task Proxy_2.3.4_amd64.AppImage");
        std::fs::write(&file, b"the app").unwrap();
        sign_file(&secret, "pw", &file, 1_700_000_000, "2.3.4").unwrap();
        let sig = std::fs::read_to_string(dir.path().join("Task Proxy_2.3.4_amd64.AppImage.sig")).unwrap();
        assert!(verifies(&public, b"the app", &sig));
        assert!(!verifies(&public, b"the app, changed", &sig));
        let text = String::from_utf8(STANDARD.decode(&sig).unwrap()).unwrap();
        assert!(text.contains("timestamp:1700000000\tfile:Task Proxy_2.3.4_amd64.AppImage\tversion:2.3.4"), "{text}");
    }

    #[test]
    fn a_wrong_password_or_a_key_that_isnt_one_is_an_error() {
        let (secret, _) = keys("pw");
        assert!(signature(&secret, "wrong", b"x", "f", 0, "1.0.0").is_err());
        assert!(signature("not base64!", "pw", b"x", "f", 0, "1.0.0").unwrap_err().contains("base64"));
    }
}
