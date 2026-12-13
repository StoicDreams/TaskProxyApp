//! Finds clang's runtime library for macOS (`build.rs`), which the app's macOS build links. ONNX Runtime's CoreML code
//! asks which macOS it runs on through `__isPlatformVersionAtLeast`, which that library has. Rust's standard library has
//! one too, but the release build's LTO drops it, as no Rust code calls it, and the link failed. Shared with `build.rs`
//! (`#[path]`), and tested here.

use std::path::{Path, PathBuf};

/// What `clang` is asked, whose answers name the library or its folder (which of them do depends on its version).
pub const QUESTIONS: [&str; 3] = ["-print-libgcc-file-name", "-print-runtime-dir", "-print-resource-dir"];

/// The runtime library for macOS, from `clang`'s answers to `QUESTIONS`: the first place one of them leads to where
/// `exists` finds it.
pub fn library(answers: &[String], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    const NAME: &str = "libclang_rt.osx.a";
    answers
        .iter()
        .map(|answer| Path::new(answer.trim()))
        .filter(|path| path.is_absolute())
        .flat_map(|path| [path.to_path_buf(), path.with_file_name(NAME), path.join(NAME), path.join("lib/darwin").join(NAME)])
        .find(|path| path.file_name().is_some_and(|name| name == NAME) && exists(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every answer clang may give leads to the library, and one leading nowhere is passed over.
    #[test]
    #[cfg(unix)]
    fn clangs_runtime_library_is_found_from_any_of_its_answers() {
        let found = "/x/clang/17/lib/darwin/libclang_rt.osx.a";
        let find = |answers: &[&str]| {
            let answers: Vec<String> = answers.iter().map(|a| a.to_string()).collect();
            library(&answers, |path| path == Path::new(found))
        };
        for answer in [found, "/x/clang/17/lib/darwin/libclang_rt.a", "/x/clang/17/lib/darwin\n", "/x/clang/17"] {
            assert_eq!(find(&["", "/nowhere", answer]), Some(PathBuf::from(found)), "{answer}");
        }
        assert_eq!(find(&["libgcc.a", "", "/nowhere"]), None);
    }
}
