//! The video player (`media::Media`, in Files and the Git Controller): a WebM, Matroska, MP4, MOV or IVF file whose
//! video Fabric Media decodes (VP8, VP9 and AV1 its own; H.264 and HEVC by the computer's decoders, with
//! `system-codecs`) played here, its picture drawn frame by frame and its sound (Opus, Vorbis, FLAC, MP3 or AAC beside
//! it) played in step by Fabric Media's player, whose position is the clock; with no sound, the clock is the
//! computer's. Play and Pause, Stop, and a slider for where it is (dragged to seek, from the nearest key frame). A
//! video it can't decode (Linux without FFmpeg's libavcodec, for H.264), or whose sound it can't, plays in the isolated
//! web view as before, with why above it, so a video never plays without its sound. One plays at a time; it stops when
//! another file shows, its tab closes or the project changes.

use super::media::{Media, Read};
use fabric_media::fabric_audio::{Format, State};
use fabric_media::video::{Playback, Shown, Video};
use fabric_ui::{TextureId, Ui, vec2};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Whether Files tries to play a video itself, by its name (whether it can is known once it's read).
pub fn may_play_natively(path: &str) -> bool {
    let lower = path.to_lowercase();
    [".webm", ".mkv", ".ivf", ".mp4", ".m4v", ".mov"].iter().any(|ext| lower.ends_with(ext))
}

/// A video read to play: its frames, and its sound when it has sound Fabric Media decodes.
#[derive(Debug)]
pub struct Clip {
    pub video: Arc<Video>,
    pub audio: Option<fabric_media::Audio>,
}

/// A video file, from being read to being played.
pub enum Watch {
    Reading,
    /// Played here.
    Ready(Box<Ready>),
    /// Played in the isolated web view (this can't decode it: why).
    Web(String),
}

pub struct Ready {
    video: Arc<Video>,
    /// Its frames, decoded on a thread of its own.
    frames: Frames,
    sound: Option<(Format, Arc<Vec<f32>>)>,
    /// The picture drawn, and which frame it is.
    texture: Option<(TextureId, usize)>,
    /// Without sound: where it was when last paused or sought, and since when it has played on from there.
    at: f64,
    since: Option<Instant>,
}

impl Ready {
    /// Whether a picture of it is drawn.
    #[cfg(test)]
    pub fn drawn(&self) -> bool {
        self.texture.is_some()
    }

    fn new(clip: Clip, wake: Arc<dyn Fn() + Send + Sync>) -> Ready {
        let sound = clip.audio.map(|a| (Format { sample_rate: a.sample_rate, channels: a.channels }, Arc::new(a.samples)));
        Ready { frames: Frames::start(clip.video.clone(), wake), video: clip.video, sound, texture: None, at: 0.0, since: None }
    }
}

/// What the decoding thread gives the window: the newest picture not yet drawn, or why it stopped.
#[derive(Default)]
struct Decoded {
    shown: Option<Shown>,
    failed: Option<String>,
}

/// A video's frames, decoded on a thread of its own (never the window's: a frame of a large video takes a while, and
/// a decoder that fails must never take the app with it). The window asks for the frame of a moment, and draws the
/// newest picture the thread has made; the thread ends when this is dropped.
pub(crate) struct Frames {
    ask: Sender<usize>,
    /// The frame last asked for.
    asked: Option<usize>,
    decoded: Arc<Mutex<Decoded>>,
}

impl Frames {
    pub(crate) fn start(video: Arc<Video>, wake: Arc<dyn Fn() + Send + Sync>) -> Frames {
        let (ask, asks) = channel::<usize>();
        let decoded = Arc::new(Mutex::new(Decoded::default()));
        let given = decoded.clone();
        let started = std::thread::Builder::new().name(String::from("video frames")).spawn(move || {
            let mut playback = crate::media_codecs::playback(video);
            while let Ok(mut index) = asks.recv() {
                // (Only the newest moment asked for: the window may ask faster than frames decode)
                while let Ok(newer) = asks.try_recv() {
                    index = newer;
                }
                let Some(time) = playback.video().frames.get(index).map(|f| f.time) else { continue };
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decode_frame(&mut playback, index, time)));
                let Ok(mut out) = given.lock() else { return };
                match result {
                    Ok(Some(shown)) => out.shown = Some(shown),
                    Ok(None) => continue,
                    Err(panic) => {
                        out.failed = Some(format!("This video's frames couldn't be decoded{}.", super::preview::panic_reason(&*panic)));
                        drop(out);
                        wake();
                        return;
                    }
                }
                drop(out);
                wake();
            }
        });
        if started.is_err() {
            decoded.lock().map(|mut d| d.failed = Some(String::from("A thread to decode this video couldn't be started."))).ok();
        }
        Frames { ask, asked: None, decoded }
    }

    /// Asks for the frame shown at `seconds` of `video`, when it isn't the one asked for last.
    pub(crate) fn ask_at(&mut self, video: &Video, seconds: f64) {
        let Some(index) = frame_index(video, seconds) else { return };
        if self.asked != Some(index) {
            self.asked = Some(index);
            let _ = self.ask.send(index);
        }
    }

    /// The newest picture decoded since last taken, and why decoding stopped, when it has.
    pub(crate) fn take(&self) -> (Option<Shown>, Option<String>) {
        self.decoded.lock().map(|mut d| (d.shown.take(), d.failed.clone())).unwrap_or((None, Some(String::from("This video's frames couldn't be decoded."))))
    }
}

#[cfg(test)]
thread_local! {
    /// Frames decoded on this thread (a test's window thread decodes none).
    pub static FRAMES_DECODED_HERE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A frame's data that makes a test's decoder fail as a decoder with a bug would: by panicking.
#[cfg(test)]
pub const PANICS_IN_A_TEST: &[u8] = b"a frame a test's decoder panics on";

/// The picture for the moment of frame `index` (at `time`), when there's a new one.
fn decode_frame(playback: &mut Playback, index: usize, time: f64) -> Option<Shown> {
    #[cfg(test)]
    {
        FRAMES_DECODED_HERE.with(|n| n.set(n.get() + 1));
        assert!(playback.video().frames.get(index).is_none_or(|f| f.data != PANICS_IN_A_TEST), "a decoder bug");
    }
    let _ = index;
    playback.frame_at(time).cloned()
}

/// The frame of `video` shown at `seconds`: the last whose time has come (the first, before it), in the order frames
/// are shown (which B-frames store them out of).
pub fn frame_index(video: &Video, seconds: f64) -> Option<usize> {
    video.index_at(seconds)
}

/// Where a video without sound is: `at`, plus the time since it started again when it's playing, no further than its
/// end.
pub fn clock_position(at: f64, playing_for: Option<f64>, duration: f64) -> f64 {
    (at + playing_for.unwrap_or(0.0)).min(duration.max(0.0))
}

/// A video's frames and sound, from the bytes of one from the web, read off the window's thread. A file Fabric Media can't read (a codec it doesn't
/// decode, one the computer has no decoder for, a damaged file, or one it fails on) says why, and plays in the web
/// view instead.
pub fn read_clip(bytes: &[u8]) -> Result<Clip, String> {
    super::preview::unpanicked(|| clip(crate::media_codecs::read_video(bytes)?, crate::media_codecs::decode_audio(bytes)))
}

/// `read_clip`, from the project's video file at `path`, of any size: its sound is read, and its frames as it plays (a
/// 4 GB recording was refused as too large, 2026-12-25).
pub fn read_clip_file(app: &taskproxy::app::AppCtx, path: &str) -> Result<Clip, String> {
    let file = taskproxy::shell_view::project_file_open(app, path)?;
    let sound = file.try_clone().map_err(|err| err.to_string())?;
    super::preview::unpanicked(|| {
        // (One after the other: a file and its clone share where they read)
        let audio = crate::media_codecs::decode_audio_file(sound);
        clip(crate::media_codecs::read_video_file(file)?, audio)
    })
}

fn clip(video: Video, audio: Result<fabric_media::Audio, String>) -> Result<Clip, String> {
    // (Sound it can't decode plays in the web view with the picture, rather than not at all)
    let audio = match audio {
        Ok(audio) => Some(audio),
        Err(err) if err == fabric_media::NO_SOUND => None,
        Err(err) => return Err(err),
    };
    Ok(Clip { video: Arc::new(video), audio })
}

impl Media {
    fn read_video(&self, path: &str) {
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), path.to_string());
        taskproxy::app::spawn_blocking(move || {
            let result = read_clip_file(&app, &path);
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Read::Video { path, result });
            }
            wake();
        });
    }

    /// A video file read: played here, or in the web view when it can't be.
    pub(super) fn video_read(&mut self, path: String, result: Result<Clip, String>) {
        if self.video.as_ref().is_some_and(|(shown, _)| *shown == path) {
            let watch = match result {
                Ok(clip) => Watch::Ready(Box::new(Ready::new(clip, self.wake.clone()))),
                Err(why) => Watch::Web(why),
            };
            self.video = Some((path, watch));
        }
    }

    /// Stops the video playing, and forgets it (another file shows, its tab closed, or the project changed).
    pub(super) fn stop_video(&mut self) {
        if let Some((_, Watch::Ready(ready))) = self.video.take() {
            if let Some((texture, _)) = ready.texture {
                self.unused_textures.push(texture);
            }
            self.player = None;
        }
    }

    /// The video file at `path`: read once, then its player. False when it plays in the web view instead.
    pub(super) fn video_ui(&mut self, ui: &mut Ui, path: &str) -> bool {
        if self.video.as_ref().is_none_or(|(shown, _)| shown != path) {
            self.stop_video();
            self.video = Some((path.to_string(), Watch::Reading));
            self.read_video(path);
        }
        let Some((_, watch)) = self.video.as_mut() else { return true };
        let ready = match watch {
            Watch::Reading => {
                ui.weak("Reading…");
                return true;
            }
            Watch::Web(why) => {
                // (Why it isn't played here, above the web view's player: H.264 on Linux needs FFmpeg's libavcodec)
                ui.weak(&format!("Played by the web view: {why}"));
                return false;
            }
            Watch::Ready(ready) => ready,
        };
        let duration = ready.video.duration;
        let state = match (&ready.sound, &self.player) {
            (Some(_), Some(player)) => player.state(),
            (Some(_), None) => State::Stopped,
            (None, _) if ready.since.is_some() => {
                if clock_position(ready.at, ready.since.map(|s| s.elapsed().as_secs_f64()), duration) >= duration {
                    ready.at = duration;
                    ready.since = None;
                    State::Ended
                } else {
                    State::Playing
                }
            }
            (None, _) if ready.at > 0.0 => State::Paused,
            (None, _) => State::Stopped,
        };
        let position = match &ready.sound {
            Some(_) => self.player.as_ref().map_or(0.0, |p| p.seconds()),
            None => clock_position(ready.at, ready.since.map(|s| s.elapsed().as_secs_f64()), duration),
        };
        // The picture for this moment, decoded off the window's thread and drawn once it comes
        let (width, height) = (ready.video.width.max(1) as f32, ready.video.height.max(1) as f32);
        ready.frames.ask_at(&ready.video, position);
        let (shown, failed) = ready.frames.take();
        if let Some(shown) = shown
            && let Some(texture) = ui.ctx().load_image(shown.width, shown.height, shown.rgba)
            && let Some((old, _)) = ready.texture.replace((texture, shown.index))
        {
            ui.ctx().free_image(old);
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        if let Some(failed) = failed {
            ui.wrapped_label(&failed);
        }
        ui.weak(&format!("{} × {} pixels, {}{}", width as u32, height as u32, super::sound::clock(duration), if ready.sound.is_some() { ", with sound" } else { "" }));
        let room = vec2(ui.available_width(), (ui.available_height() - 110.0).max(60.0));
        let scale = (room.x / width).min(room.y / height).min(1.0);
        match ready.texture {
            Some((texture, _)) => {
                ui.image_labeled(texture, vec2(width * scale, height * scale), name);
            }
            None => {
                ui.allocate(vec2(width * scale, height * scale));
            }
        }
        // Play and Pause, Stop
        let mut seek_to = None;
        ui.horizontal_wrapped(|ui| {
            let (label, theme) = if state == State::Playing { ("Pause", "warning") } else { ("Play", "success") };
            if crate::widgets::button(ui, label, theme).clicked() && !crate::remote_screens::sound_refused(&mut self.note) {
                match (&ready.sound, state) {
                    (Some(_), State::Playing) => self.player.as_ref().map_or((), |p| p.pause()),
                    (Some(_), State::Paused) => self.player.as_ref().map_or((), |p| p.resume()),
                    (Some((format, samples)), _) => {
                        if self.player.as_ref().is_none_or(|p| p.format() != *format) {
                            self.player = match crate::media_codecs::open_player(*format) {
                                Ok(player) => Some(player),
                                Err(err) => {
                                    self.note = Some(err.to_string());
                                    None
                                }
                            };
                        }
                        if let Some(player) = &self.player {
                            super::sound::play_from_position(player, samples.clone(), format.channels);
                        }
                    }
                    (None, State::Playing) => {
                        ready.at = position;
                        ready.since = None;
                    }
                    (None, State::Ended) | (None, State::Stopped) => {
                        ready.at = 0.0;
                        ready.since = Some(Instant::now());
                    }
                    (None, State::Paused) => ready.since = Some(Instant::now()),
                }
            }
            if ui.add_enabled(matches!(state, State::Playing | State::Paused), |ui| crate::widgets::button(ui, "Stop", "secondary")).clicked() {
                match &ready.sound {
                    Some(_) => self.player.as_ref().map_or((), |p| p.stop()),
                    None => (ready.at, ready.since) = (0.0, None),
                }
                seek_to = Some(0.0);
            }
        });
        let mut at = position as f32;
        if super::sound::position_bar(ui, &mut at, duration).changed() {
            seek_to = Some(f64::from(at));
        }
        if let Some(to) = seek_to {
            match (&ready.sound, &self.player) {
                (Some((format, _)), Some(player)) => player.seek((to * f64::from(format.sample_rate)) as u64),
                (None, _) => {
                    ready.at = to;
                    if ready.since.is_some() {
                        ready.since = Some(Instant::now());
                    }
                }
                _ => {}
            }
        }
        ui.label(&format!("{} / {}", super::sound::clock(position), super::sound::clock(duration)));
        if let Some(player) = &self.player
            && let Some(err) = player.take_error()
        {
            self.note = Some(err.to_string());
        }
        // While it plays, drawn again for its next frame (a frame asked for, never a task per frame, which piled up
        // a waking task for every frame drawn meanwhile)
        if state == State::Playing {
            ui.ctx().request_repaint_after(0.015);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waits_for(frames: &Frames, done: impl Fn(&(Option<Shown>, Option<String>)) -> bool) -> (Option<Shown>, Option<String>) {
        let started = Instant::now();
        loop {
            let got = frames.take();
            if done(&got) {
                return got;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "the decoding thread never answered");
            std::thread::yield_now();
        }
    }

    /// A decoder that panics on a frame stops that video's pictures with a reason, and nothing else: the thread it ran
    /// on is its own, never the window's, so the app goes on.
    #[test]
    fn a_decoder_that_panics_stops_only_its_video_and_says_why() {
        let frame = |time: f64, data: &[u8]| fabric_media::video::VideoFrame { time, key: true, data: data.to_vec() };
        let video = Arc::new(Video { codec: fabric_media::video::Codec::Vp8, config: Vec::new(), width: 16, height: 16, frames: vec![frame(0.0, b"not vp8"), frame(0.5, PANICS_IN_A_TEST)], order: Vec::new(), duration: 1.0, stored: None });
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let w = woken.clone();
        let mut frames = Frames::start(video.clone(), Arc::new(move || {
            w.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        frames.ask_at(&video, 0.7);
        let (_, failed) = waits_for(&frames, |(_, failed)| failed.is_some());
        assert_eq!(failed.as_deref(), Some("This video's frames couldn't be decoded (a decoder bug)."));
        // (Woken just after the reason is there to take)
        let started = Instant::now();
        while woken.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "the window was never woken to say so");
            std::thread::yield_now();
        }
        // Asking again is harmless (the thread has ended)
        frames.ask_at(&video, 0.0);
        assert!(frames.take().1.is_some());
        assert_eq!(FRAMES_DECODED_HERE.with(|n| n.get()), 0, "nothing decoded on the asking thread");
    }

    #[test]
    fn the_frame_for_a_moment_is_the_last_whose_time_has_come() {
        let frame = |time: f64| fabric_media::video::VideoFrame { time, key: true, data: Vec::new() };
        let video = Video { codec: fabric_media::video::Codec::Vp8, config: Vec::new(), width: 1, height: 1, frames: vec![frame(0.0), frame(0.5), frame(1.0)], order: Vec::new(), duration: 1.5, stored: None };
        assert_eq!([-1.0, 0.0, 0.49, 0.5, 9.0, f64::NAN].map(|t| frame_index(&video, t)), [Some(0), Some(0), Some(0), Some(1), Some(2), Some(0)]);
        // Frames stored out of the order they're shown (B-frames): the one shown, by its time
        let stored = Video { frames: vec![frame(0.0), frame(1.0), frame(0.5)], order: vec![0, 2, 1], ..video.clone() };
        assert_eq!([-1.0, 0.0, 0.49, 0.5, 0.99, 9.0].map(|t| frame_index(&stored, t)), [Some(0), Some(0), Some(0), Some(2), Some(2), Some(1)]);
        assert_eq!(frame_index(&Video { frames: Vec::new(), ..video }, 1.0), None);
    }

    /// H.264 with AAC in MP4 plays here, by this computer's decoder (the stand-ins in a test: media_codecs.rs): its
    /// frames, stored out of the order they're shown, and its sound.
    #[test]
    fn an_h264_video_with_aac_sound_is_read_to_play_here() {
        let clip = read_clip(include_bytes!("../tests/fixtures/clip-h264.mp4")).unwrap_or_else(|why| panic!("{why}"));
        assert_eq!((clip.video.codec, clip.video.width, clip.video.height), (fabric_media::video::Codec::H264, 96, 72));
        assert!(!clip.video.order.is_empty(), "B-frames: stored out of the order shown");
        let audio = clip.audio.expect("its AAC sound");
        assert_eq!((audio.sample_rate, audio.channels, audio.samples.len()), (44_100, 2, 88_200 * 2));
        // Its first frame, decoded off the asking thread
        let mut frames = Frames::start(clip.video.clone(), Arc::new(|| {}));
        frames.ask_at(&clip.video, 0.0);
        let (shown, failed) = waits_for(&frames, |(shown, failed)| shown.is_some() || failed.is_some());
        assert_eq!(failed, None);
        let shown = shown.unwrap();
        let (width, height) = crate::media_codecs::stand_in::PICTURE;
        assert_eq!((shown.index, shown.width, shown.height, shown.rgba.len()), (0, width, height, (width * height * 4) as usize));
        assert_eq!(FRAMES_DECODED_HERE.with(|n| n.get()), 0, "nothing decoded on the asking thread");
    }

    /// A project's video past 1 GB (what was read into memory at most, so a 4 GB recording was refused as too large) is
    /// opened to play, with its sound, none of its frames held.
    #[tokio::test]
    async fn a_video_of_any_size_plays_from_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        // (An empty box to the file's end makes it as large as wanted, without writing it)
        let file = root.join("long.mp4");
        std::fs::write(&file, [include_bytes!("../tests/fixtures/clip-h264.mp4").as_slice(), &[0, 0, 0, 0], b"free"].concat()).unwrap();
        std::fs::File::options().write(true).open(&file).unwrap().set_len((1 << 30) + 4096).unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let clip = read_clip_file(&app, "long.mp4").unwrap_or_else(|why| panic!("{why}"));
        let whole = read_clip(include_bytes!("../tests/fixtures/clip-h264.mp4")).unwrap();
        assert!(clip.video.frames.iter().all(|f| f.data.is_empty()), "frames held in memory");
        assert_eq!((clip.video.duration, clip.audio), (whole.video.duration, whole.audio));
        assert!((0..whole.video.frames.len()).all(|i| clip.video.frame_data(i) == whole.video.frame_data(i)));
        let mut frames = Frames::start(clip.video.clone(), Arc::new(|| {}));
        frames.ask_at(&clip.video, 0.0);
        let (shown, failed) = waits_for(&frames, |(shown, failed)| shown.is_some() || failed.is_some());
        assert_eq!((shown.map(|s| s.index), failed), (Some(0), None));
        assert!(read_clip_file(&app, "../outside.mp4").is_err());
    }

    /// While a video plays, each frame asks the window for the next one (a task a frame waking the window piled up:
    /// every frame drawn meanwhile added another).
    #[test]
    fn a_playing_video_asks_for_its_next_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let media = std::rc::Rc::new(std::cell::RefCell::new(Media::new(app, Arc::new(|| {}))));
        // (Silent, so the computer's clock plays it)
        let clip = read_clip(include_bytes!("../tests/fixtures/clip-av1.mp4")).unwrap_or_else(|why| panic!("{why}"));
        assert!(clip.audio.is_none());
        let wake = media.borrow().wake.clone();
        media.borrow_mut().video = Some((String::from("clip-av1.mp4"), Watch::Ready(Box::new(Ready::new(clip, wake)))));
        // (Its clock is held at the start before each frame drawn, the click's own included: the computer's clock
        // would end the short clip on a machine busy enough to take that long between frames)
        let hold = |media: &std::cell::RefCell<Media>| {
            if let Some((_, Watch::Ready(ready))) = &mut media.borrow_mut().video
                && ready.since.is_some()
            {
                ready.since = Some(std::time::Instant::now());
            }
        };
        let drawn = media.clone();
        let mut h = fabric_ui::Harness::new(move |ui| {
            hold(&drawn);
            drawn.borrow_mut().ui(ui, "clip-av1.mp4");
        });
        h.set_size(vec2(800.0, 600.0)).step();
        h.click(fabric_ui::Role::Button, "Play");
        h.step();
        assert!(h.query(fabric_ui::Role::Button, "Pause").is_some(), "{}", h.tree().dump());
        for _ in 0..5 {
            assert!(h.step().repaint_after.is_some_and(|s| s <= 0.05), "the next frame asked for");
        }
    }

    #[test]
    fn files_tries_webm_matroska_and_ivf_itself_and_a_silent_clock_stops_at_the_end() {
        assert!(may_play_natively("clip.WEBM") && may_play_natively("a/b.mkv") && may_play_natively("test.ivf"));
        assert!(may_play_natively("clip.MP4") && may_play_natively("take.mov") && !may_play_natively("song.mp3"));
        assert_eq!(clock_position(1.0, Some(0.5), 10.0), 1.5);
        assert_eq!(clock_position(9.0, Some(5.0), 10.0), 10.0);
        assert_eq!(clock_position(2.0, None, 10.0), 2.0);
    }
}
