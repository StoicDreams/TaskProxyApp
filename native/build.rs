//! Builds into the binary the app's own pages and help (`d/`), which it draws natively.

use std::fs;
use std::path::{Path, PathBuf};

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
