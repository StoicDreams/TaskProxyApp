//! What the native app (native/, `taskproxy-native`) asks of the real computer, which its own tests only play: its
//! data folder from this computer's environment, WebKit's helper programs where the web views need them, and H.264,
//! HEVC and AAC decoded by this computer's own decoders (FFmpeg's libavcodec on Linux). The native app is a program,
//! not a library, so its files that need only the standard library are built in here as they are there.

#[path = "../../native/src/data_folder.rs"]
mod data_folder;
// (Its check of the WebKit loaded in the app's own process isn't used here: this process loads none)
#[allow(dead_code)]
#[path = "../../native/src/webkit_check.rs"]
mod webkit_check;

/// The app keeps its data in this computer's app-local data folder, as the Tauri app did.
#[test]
fn the_data_folder_is_this_computers_app_local_data_folder() {
    let dir = data_folder::data_dir().expect("this computer's environment names a data folder");
    assert!(dir.ends_with(data_folder::IDENTIFIER), "{}", dir.display());
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(std::path::PathBuf::from).expect("a home folder");
    assert!(dir.starts_with(&home) || std::env::var_os("XDG_DATA_HOME").is_some_and(|d| dir.starts_with(d)), "{} is in {}", dir.display(), home.display());
}

/// This computer's own WebKit (the isolated web views' on Linux) has its helper programs where it starts them from,
/// so a web view can be made, and the check that says so reads it.
#[cfg(target_os = "linux")]
#[test]
fn this_computers_webkit_can_make_web_views() {
    let candidates = ["/usr/lib/libwebkit2gtk-4.1.so.0", "/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.1.so.0", "/usr/lib/aarch64-linux-gnu/libwebkit2gtk-4.1.so.0", "/usr/lib64/libwebkit2gtk-4.1.so.0"];
    let library = candidates.iter().map(std::path::Path::new).find(|p| p.exists()).unwrap_or_else(|| panic!("WebKitGTK 4.1 isn't installed (looked for {candidates:?})"));
    let bytes = std::fs::read(library).unwrap();
    assert!(webkit_check::helpers_folder(&bytes).is_some(), "{}", library.display());
    let elsewhere = tempfile::tempdir().unwrap();
    assert_eq!(webkit_check::problem_with(library, elsewhere.path()), None);
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../native/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// H.264 with AAC in MP4 (the native app's test clip) decodes with this computer's own decoders: its frames, stored
/// out of the order they're shown, and its sound.
#[test]
fn h264_and_aac_decode_with_this_computers_own_decoders() {
    let bytes = fixture("clip-h264.mp4");
    let video = fabric_media::video::read_video(&bytes).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!((video.codec, video.width, video.height), (fabric_media::video::Codec::H264, 96, 72));
    assert!(!video.order.is_empty(), "B-frames: stored out of the order shown");
    let audio = fabric_media::decode_audio(&bytes).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!((audio.sample_rate, audio.channels, audio.samples.len()), (44_100, 2, 88_200 * 2));
    let mut playback = fabric_media::video::Playback::new(std::sync::Arc::new(video));
    let shown = playback.frame_at(0.0).cloned().expect("its first frame");
    assert_eq!((shown.index, shown.width, shown.height, shown.rgba.len()), (0, 96, 72, 96 * 72 * 4));
    let tone = fabric_media::decode_audio(&fixture("tone-aac.m4a")).unwrap_or_else(|why| panic!("{why}"));
    assert_eq!((tone.sample_rate, tone.channels), (44_100, 2));
    assert_eq!(tone.samples.len() / 2 / 44_100, 2, "two seconds of it");
}
