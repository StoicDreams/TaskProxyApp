//! Builds into the binary the app's own pages and help (`d/`), which it draws natively.

use std::fs;
use std::path::{Path, PathBuf};

#[allow(dead_code)]
#[path = "src/win_resources.rs"]
mod win_resources;

#[allow(dead_code)]
#[path = "src/mac_runtime.rs"]
mod mac_runtime;

fn files(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            files(&path, root, out);
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((name, path));
        }
    }
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let mut code = String::new();
    // The app's own pages and help, drawn natively
    let pages = manifest.join("d");
    println!("cargo:rerun-if-changed={}", pages.display());
    let mut found = Vec::new();
    files(&pages, &manifest, &mut found);
    write_files(&mut code, "PAGES", "The app's own pages and help (d/), by their path from the app's folder.", &found);
    fs::write(
        PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("assets.rs"),
        code,
    )
    .unwrap();
    windows_resources(&manifest);
    mac_runtime_library();
}

/// Links clang's runtime library on macOS (`mac_runtime`).
fn mac_runtime_library() {
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default() != "macos" {
        return;
    }
    let answers: Vec<String> = mac_runtime::QUESTIONS
        .iter()
        .filter_map(|question| std::process::Command::new("clang").arg(question).output().ok())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .collect();
    match mac_runtime::library(&answers, Path::exists) {
        Some(library) => println!("cargo:rustc-link-arg-bins={}", library.display()),
        None => println!("cargo:warning=clang's runtime library wasn't found, so a release build may not link: clang answered {answers:?}"),
    }
}

/// The exe's icon and version information on Windows (`win_resources`), as a `.res` file the MSVC linker takes.
fn windows_resources(manifest: &Path) {
    let target = |name: &str| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    if target("CARGO_CFG_TARGET_ENV") != "msvc" {
        println!("cargo:warning=The exe's icon and version information are only built in with the MSVC toolchain.");
        return;
    }
    let ico = manifest.join("icons/icon.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let version = target("CARGO_PKG_VERSION");
    let res = win_resources::res_file(
        &fs::read(&ico).unwrap(),
        &win_resources::VersionInfo {
            version: &version,
            product: "Task Proxy",
            company: "Stoic Dreams",
            copyright: "2026 Stoic Dreams",
            description: "Task Proxy",
            file_name: "Task Proxy.exe",
        },
    )
    .unwrap();
    let out = PathBuf::from(target("OUT_DIR")).join("taskproxy.res");
    fs::write(&out, res).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}

fn write_files(code: &mut String, name: &str, doc: &str, found: &[(String, PathBuf)]) {
    code.push_str(&format!("/// {doc}\npub static {name}: &[(&str, &[u8])] = &[\n"));
    for (name, path) in found {
        println!("cargo:rerun-if-changed={}", path.display());
        code.push_str(&format!(
            "    ({:?}, include_bytes!({:?})),\n",
            name,
            path.canonicalize().unwrap()
        ));
    }
    code.push_str("];\n");
}
