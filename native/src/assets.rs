//! What's built into the binary (build.rs): the app's own pages and help (`d/`).

include!(concat!(env!("OUT_DIR"), "/assets.rs"));

/// One of the app's own pages or help files, by its path (`d/about.md`).
pub fn page(path: &str) -> Option<&'static [u8]> {
    PAGES.iter().find(|(name, _)| *name == path).map(|(_, bytes)| *bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_are_found_by_their_path() {
        assert!(page("d/about.md").is_some_and(|b| String::from_utf8_lossy(b).contains("About")));
        assert!(page("d/help/files.md").is_some());
        assert_eq!(page("index.html"), None);
    }
}
