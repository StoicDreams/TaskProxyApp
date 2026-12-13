//! Pictures, videos and other files put into a project's pages (pasted from the clipboard, or dragged in from a file
//! manager): each is kept in the project's `.taskproxy/media/` folder, so it's committed with the page, under a name
//! made safe and free (`free_name`), never replacing a file. The page gets a markdown reference to it
//! (`markdown_for`): an image's or video's `![name](../media/file)`, which the native page draws or plays, or a link
//! for any other file. Its address is from the page's own file in `.taskproxy/pages`, as the web app read a page's
//! images and as the page's markdown file shows in a repository. Every path is checked as Files checks it: inside the project once links are followed, never in `.git`.

use crate::prelude::*;

/// Where a project's page media is kept, from its root.
pub const MEDIA_DIR: &str = ".taskproxy/media";
/// Where files dropped into the project's other markdown fields (a task's, a part's, a runbook's notes) are kept, from
/// its root, each field's in a folder of its own (`context_dir`).
pub const FILES_DIR: &str = ".taskproxy/files";
/// The largest file put into a page.
pub const MOST_MEDIA_BYTES: u64 = 1024 * 1024 * 1024;
/// The longest name kept, in characters, before its extension.
const MOST_NAME: usize = 60;

/// What a file put into a page is, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Other,
}

/// `path`'s kind, by its extension.
pub fn kind_of(path: &str) -> MediaKind {
    let ext = path.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" => MediaKind::Image,
        "webm" | "mkv" | "ivf" | "mp4" | "m4v" | "mov" | "ogv" | "avi" => MediaKind::Video,
        _ => MediaKind::Other,
    }
}

/// `name` made safe to keep as a file: letters, digits, `-`, `_` and one `.` before a lowercased extension, with
/// anything else a `-`, no leading dots, at most `MOST_NAME` characters before the extension; "file" when nothing is
/// left.
pub fn safe_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim();
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.trim_matches('.').is_empty() && !ext.is_empty() => (stem, ext),
        _ => (name, ""),
    };
    let clean = |s: &str| -> String {
        let mapped: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
        let mut out = String::new();
        for part in mapped.split('-').filter(|p| !p.is_empty()) {
            if !out.is_empty() {
                out.push('-');
            }
            out.push_str(part);
        }
        out
    };
    let mut stem: String = clean(stem).chars().take(MOST_NAME).collect();
    if stem.is_empty() {
        stem = String::from("file");
    }
    let ext: String = clean(ext).to_lowercase().chars().take(10).collect();
    if ext.is_empty() { stem } else { format!("{stem}.{ext}") }
}

/// A name for `name` (already safe) that `taken` says is free: itself, or with `-2`, `-3`, ... before its extension.
pub fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem, format!(".{ext}")),
        None => (name, String::new()),
    };
    (2..)
        .map(|n| format!("{stem}-{n}{ext}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| name.to_string())
}

/// The markdown a page gets for the file at `path` (from the project's root, in `.taskproxy`'s `MEDIA_DIR` or
/// `FILES_DIR`): an image or video as `![name](../media/file)`, anything else as a link, each from a file in a folder
/// of `.taskproxy` (the page's own in `.taskproxy/pages`, a task's in `.taskproxy/data`), as Pages reads them.
pub fn markdown_for(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    let name = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let in_taskproxy = path.strip_prefix(".taskproxy/").unwrap_or(path);
    let from_page = format!("../{in_taskproxy}");
    match kind_of(path) {
        MediaKind::Image | MediaKind::Video => format!("![{name}]({from_page})"),
        MediaKind::Other => format!("[{file}]({from_page})"),
    }
}

/// The folder in `FILES_DIR` for the files dropped into one markdown field, `context` (a task's id, say) made a safe
/// name: one folder deep, never `..` or a path of its own.
pub fn context_dir(context: &str) -> String {
    format!("{FILES_DIR}/{}", safe_name(&context.replace('.', "-")))
}

/// Writes `bytes` into the project at `root` as a free name made from `name`, in `MEDIA_DIR`; the path written, from
/// the root. Never replaces a file: one made there meanwhile gets the next free name.
pub(crate) fn save_media(root: &Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    save_in(root, MEDIA_DIR, name, bytes)
}

/// `save_media` into `into`, a folder of the project (from its root, made when it isn't there): never outside it
/// once links are followed, nor in `.git`.
pub(crate) fn save_in(root: &Path, into: &str, name: &str, bytes: &[u8]) -> Result<String, String> {
    if bytes.len() as u64 > MOST_MEDIA_BYTES {
        return Err(format!("{name} is too large to put into a page."));
    }
    save_reading(root, into, name, &mut &bytes[..])
}

/// `save_in` from `source`, read as it's written, never more than `MOST_MEDIA_BYTES`. The bytes go to a name of their
/// own beside the file and take its name only once whole: a write that failed partway left half a file under it,
/// which a page could show and a commit take. Until then its name is held by an empty file, so no other save takes it.
fn save_reading(root: &Path, into: &str, name: &str, source: &mut dyn io::Read) -> Result<String, String> {
    let dir = root.join(into);
    ensure_inside_root(root, &dir)?;
    crate::services::explorer::not_in_git(root, &dir)?;
    fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    // (Checked again once the folder is there: a link could lead out of the project)
    ensure_inside_root(root, &dir)?;
    let safe = safe_name(name);
    for _ in 0..32 {
        let free = free_name(&safe, |n| fs::symlink_metadata(dir.join(n)).is_ok());
        match fs::OpenOptions::new().write(true).create_new(true).open(dir.join(&free)) {
            Ok(_held) => {
                let target = dir.join(&free);
                let part = dir.join(format!(".{free}.{}.part", Uuid::now_v7().simple()));
                let written = (|| -> io::Result<()> {
                    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&part)?;
                    let copied = io::copy(&mut io::Read::take(&mut *source, MOST_MEDIA_BYTES + 1), &mut file)?;
                    if copied > MOST_MEDIA_BYTES {
                        return Err(io::Error::other("too large to put into a page"));
                    }
                    file.sync_all()?;
                    drop(file);
                    fs::rename(&part, &target)
                })();
                if let Err(err) = written {
                    let _ = fs::remove_file(&part);
                    let _ = fs::remove_file(&target);
                    return Err(format!("{name}: {err}"));
                }
                return Ok(format!("{into}/{free}"));
            }
            // (Made there since it was found free: the next)
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
    Err(String::from("No free name was found for the file."))
}

/// Copies the file at `source` (anywhere on this computer: dragged in from a file manager) into the project's media;
/// the path written. Folders and files too large are refused.
pub(crate) fn copy_media(root: &Path, source: &Path) -> Result<String, String> {
    copy_into(root, MEDIA_DIR, source)
}

/// `copy_media` into `into`, a folder of the project (`save_in`).
pub(crate) fn copy_into(root: &Path, into: &str, source: &Path) -> Result<String, String> {
    let name = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let meta = fs::metadata(source).map_err(|err| format!("{name}: {err}"))?;
    if !meta.is_file() {
        return Err(format!("{name} is a folder: only files can be put into a page."));
    }
    if meta.len() > MOST_MEDIA_BYTES {
        return Err(format!("{name} is too large to put into a page."));
    }
    // (Copied as it's read, never held whole: a file can be up to `MOST_MEDIA_BYTES`)
    let mut file = fs::File::open(source).map_err(|err| format!("{name}: {err}"))?;
    save_reading(root, into, &name, &mut file)
}

/// A file put into a page: where it is now, and the markdown for it.
fn placed(path: String) -> Value {
    serde_json::json!({ "markdown": markdown_for(&path), "path": path })
}

/// Copies files dragged in (absolute paths on this computer) into the open project's media, for the page they were
/// dropped on, or with `context` (a markdown field's: a task's id) into that field's folder of `FILES_DIR`: each
/// one's path and markdown, in order.
pub(crate) async fn page_media_import(state: &CurrentProject, files: Vec<String>, context: Option<String>) -> Result<Vec<Value>, String> {
    let root = current_project_path(&state, "Page media")?;
    let into = context.as_deref().map_or_else(|| MEDIA_DIR.to_string(), context_dir);
    task::spawn_blocking(move || files.iter().map(|file| copy_into(&root, &into, Path::new(file)).map(placed)).collect())
        .await
        .map_err(|err| err.to_string())?
}

/// What the clipboard holds for a page (`Os::clipboard_media`).
pub(crate) use crate::os::Pasted;

/// Puts what the clipboard holds into the open project's media, when it holds a picture or files and no text (text
/// the text field pastes itself): each one's path and markdown; none for text or nothing.
pub(crate) async fn page_media_paste(app: &AppCtx) -> Result<Vec<Value>, String> {
    let state = app.state::<CurrentProject>();
    let root = current_project_path(&state, "Page media")?;
    let pasted = crate::services::clipboard::read_media(crate::os::of(app)).await?;
    let stamp = crate::clock::now().format("%Y%m%d-%H%M%S").to_string();
    task::spawn_blocking(move || paste_into(&root, pasted, &stamp)).await.map_err(|err| err.to_string())?
}

/// `pasted` put into the project's media, a picture named for when it was pasted (`stamp`).
fn paste_into(root: &Path, pasted: Pasted, stamp: &str) -> Result<Vec<Value>, String> {
    match pasted {
        Pasted::Nothing => Ok(Vec::new()),
        Pasted::Image(png) => Ok(vec![placed(save_media(root, &format!("pasted-{stamp}.png"), &png)?)]),
        Pasted::Files(files) => files.iter().map(|file| copy_media(root, file).map(placed)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_safe_and_free_and_kinds_go_by_extension() {
        assert_eq!(safe_name("My Screen Shot (2).PNG"), "My-Screen-Shot-2.png");
        assert_eq!(safe_name("../../etc/passwd"), "passwd");
        assert_eq!(safe_name("C:\\Users\\a\\clip.webm"), "clip.webm");
        assert_eq!(safe_name(".hidden"), "hidden");
        assert_eq!(safe_name("???.gif"), "file.gif");
        assert_eq!(safe_name(""), "file");
        assert_eq!(safe_name(&format!("{}.png", "a".repeat(200))).len(), MOST_NAME + 4);
        let taken = ["a.png", "a-2.png"];
        assert_eq!(free_name("a.png", |n| taken.contains(&n)), "a-3.png");
        assert_eq!(free_name("b.png", |n| taken.contains(&n)), "b.png");
        assert_eq!(kind_of("x/clip.WEBM"), MediaKind::Video);
        assert_eq!(kind_of("shot.jpeg"), MediaKind::Image);
        assert_eq!(kind_of("notes.pdf"), MediaKind::Other);
        assert_eq!(markdown_for(".taskproxy/media/shot-2.png"), "![shot-2](../media/shot-2.png)");
        assert_eq!(markdown_for(".taskproxy/media/notes.pdf"), "[notes.pdf](../media/notes.pdf)");
    }

    #[test]
    fn media_is_kept_in_the_projects_media_folder_never_replacing_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let first = save_media(&root, "Shot 1.png", b"one").unwrap();
        let second = save_media(&root, "Shot 1.png", b"two").unwrap();
        assert_eq!((first.as_str(), second.as_str()), (".taskproxy/media/Shot-1.png", ".taskproxy/media/Shot-1-2.png"));
        assert_eq!(fs::read(root.join(&first)).unwrap(), b"one");
        assert_eq!(fs::read(root.join(&second)).unwrap(), b"two");
        // A file dragged in from elsewhere is copied; a folder isn't
        let outside = dir.path().join("clip.webm");
        fs::write(&outside, b"video").unwrap();
        assert_eq!(copy_media(&root, &outside).unwrap(), ".taskproxy/media/clip.webm");
        assert!(outside.exists(), "copied, not moved");
        assert!(copy_media(&root, dir.path()).is_err());
        // Pasted: a picture named for when, files copied, text left to the field
        let png = paste_into(&root, Pasted::Image(b"png".to_vec()), "20261206-101500").unwrap();
        assert_eq!(png[0]["path"], ".taskproxy/media/pasted-20261206-101500.png");
        assert_eq!(png[0]["markdown"], "![pasted-20261206-101500](../media/pasted-20261206-101500.png)");
        assert_eq!(paste_into(&root, Pasted::Files(vec![outside]), "x").unwrap()[0]["path"], ".taskproxy/media/clip-2.webm");
        assert!(paste_into(&root, Pasted::Nothing, "x").unwrap().is_empty());
    }

    /// The media folder is never reached through a link that leads out of the project.
    #[cfg(unix)]
    #[test]
    fn media_never_goes_out_of_the_project_through_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir_all(root.join(".taskproxy")).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join(MEDIA_DIR)).unwrap();
        assert!(save_media(&root, "a.png", b"x").is_err());
        assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    /// A file whose copy fails partway leaves nothing behind, under its name or any other (half a file was left under
    /// its name, for a page to show and a commit to take); the next save takes that name, whole.
    #[test]
    fn a_copy_that_fails_partway_leaves_no_file() {
        struct Breaks(usize);
        impl io::Read for Breaks {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0 == 0 {
                    return Err(io::Error::other("the source went away"));
                }
                let n = buf.len().min(self.0).min(4);
                buf[..n].fill(b'x');
                self.0 -= n;
                Ok(n)
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let err = save_reading(dir.path(), MEDIA_DIR, "clip.webm", &mut Breaks(10)).unwrap_err();
        assert!(err.contains("went away"), "{err}");
        assert_eq!(fs::read_dir(dir.path().join(MEDIA_DIR)).unwrap().count(), 0, "nothing left in the media folder");
        assert_eq!(save_in(dir.path(), MEDIA_DIR, "clip.webm", b"whole").unwrap(), ".taskproxy/media/clip.webm");
        assert_eq!(fs::read(dir.path().join(".taskproxy/media/clip.webm")).unwrap(), b"whole");
        assert_eq!(fs::read_dir(dir.path().join(MEDIA_DIR)).unwrap().count(), 1);
    }

    /// Files dropped into another markdown field go into its own folder of `.taskproxy/files`, named by its context
    /// made safe (one folder deep, never `..`), with markdown from a file in a folder of `.taskproxy`; never out of
    /// the project through a link.
    #[test]
    fn a_fields_files_go_into_its_own_folder_of_the_projects_files() {
        assert_eq!(context_dir("gvga68p7nq"), ".taskproxy/files/gvga68p7nq");
        assert_eq!(context_dir("../../etc"), ".taskproxy/files/etc");
        assert_eq!(context_dir("part.notes"), ".taskproxy/files/part-notes");
        assert_eq!(context_dir(""), ".taskproxy/files/file");
        assert_eq!(markdown_for(".taskproxy/files/task-1/shot.png"), "![shot](../files/task-1/shot.png)");
        assert_eq!(markdown_for(".taskproxy/files/task-1/notes.pdf"), "[notes.pdf](../files/task-1/notes.pdf)");
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        let outside = dir.path().join("clip.webm");
        fs::write(&outside, b"video").unwrap();
        let into = context_dir("task-1");
        assert_eq!(copy_into(&root, &into, &outside).unwrap(), ".taskproxy/files/task-1/clip.webm");
        assert_eq!(copy_into(&root, &into, &outside).unwrap(), ".taskproxy/files/task-1/clip-2.webm", "never replacing one");
        assert_eq!(fs::read(root.join(".taskproxy/files/task-1/clip.webm")).unwrap(), b"video");
        #[cfg(unix)]
        {
            let elsewhere = dir.path().join("elsewhere");
            fs::create_dir_all(&elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, root.join(".taskproxy/files/linked")).unwrap();
            assert!(copy_into(&root, &context_dir("linked"), &outside).is_err());
            // (The whole files folder a link out: no field's folder is made there)
            let other = dir.path().join("other");
            fs::create_dir_all(other.join(".taskproxy")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, other.join(FILES_DIR)).unwrap();
            assert!(copy_into(&other, &context_dir("new"), &outside).is_err());
            assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing written out of the project");
        }
    }

    #[tokio::test]
    async fn a_picture_on_the_clipboard_is_pasted_into_the_pages_media() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(root.join(".taskproxy")).unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        let played = crate::os::play(&app);
        assert!(page_media_paste(&app).await.unwrap().is_empty(), "nothing on the clipboard");
        played.copy(crate::os::Clip::Text(String::from("words")));
        assert!(page_media_paste(&app).await.unwrap().is_empty(), "text the field pastes itself");
        played.copy(crate::os::Clip::Image { width: 1, height: 1, rgba: vec![1, 2, 3, 255] });
        let placed = page_media_paste(&app).await.unwrap();
        assert_eq!(placed.len(), 1);
        let markdown = placed[0]["markdown"].as_str().unwrap_or_default().to_string();
        assert!(markdown.starts_with("![pasted-") && markdown.ends_with(".png)"), "{placed:?}");
        assert_eq!(fs::read_dir(root.join(MEDIA_DIR)).unwrap().count(), 1);
    }
}
