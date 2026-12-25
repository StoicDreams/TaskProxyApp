//! The sound player (`media::Media`, in Files and the Git Controller): a WAV, FLAC, MP3 (or MP2), Ogg (Vorbis, Opus,
//! or FLAC in Ogg), Matroska audio (FLAC, Vorbis, Opus, MP3 or AAC), M4A or AAC file decoded off the window's thread by
//! Fabric Media (AAC by the computer's own decoder) and played by its player, with Play and Pause, Stop, a slider for
//! where it is (dragged to seek) and one for its volume. One sound plays at a time; it stops when another file shows,
//! the tab closes or the project changes. A sound it can't decode (AAC on Linux without FFmpeg's libavcodec) says why,
//! and plays in the isolated web view below, as other sound formats do.

use super::media::{Media, Read};
use fabric_media::fabric_audio::{Format, State};
use fabric_ui::{Response, Ui};
use std::sync::Arc;

/// The largest sound file read to play.
pub const MOST_SOUND_BYTES: u64 = 500 * 1024 * 1024;

/// Whether Files plays a file itself, by its name.
pub fn plays_natively(path: &str) -> bool {
    let lower = path.to_lowercase();
    [".wav", ".flac", ".mp3", ".mp2", ".ogg", ".oga", ".opus", ".mka", ".m4a", ".aac"].iter().any(|ext| lower.ends_with(ext))
}

/// A sound file, from being read to being played.
pub enum Sound {
    Reading,
    Ready { format: Format, samples: Arc<Vec<f32>> },
    Failed(String),
}

/// Plays `samples` on `player` from where its slider was moved to while it was stopped or had ended (a player's
/// position moves when sought then, and `play` starts from the start: 2026-12-10, Play went back to the start), else
/// from their start.
pub fn play_from_position(player: &fabric_media::fabric_audio::Player, samples: Arc<Vec<f32>>, channels: u16) {
    let frames = (samples.len() / usize::from(channels.max(1))) as u64;
    let from = match player.state() {
        State::Stopped | State::Ended => player.position(),
        _ => 0,
    };
    player.play(samples);
    if from > 0 && from < frames {
        player.seek(from);
    }
}

/// Where a sound or video is, to drag along. It shows no number: the time beside it says where that is.
pub fn position_bar(ui: &mut Ui, at: &mut f32, length: f64) -> Response {
    let width = ui.available_width().min(420.0);
    ui.range_slider(at, 0.0..=length.max(0.001) as f32, 0.1, width, "Position")
}

/// `seconds` as minutes and seconds, as a player shows them.
pub fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

impl Media {
    /// Reads and decodes a sound file for playing.
    fn read_sound(&self, path: &str) {
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), path.to_string());
        taskproxy::app::spawn_blocking(move || {
            let result = taskproxy::shell_view::project_file_bytes(&app, &path, MOST_SOUND_BYTES).and_then(|bytes| super::preview::unpanicked(|| crate::media_codecs::decode_audio(&bytes)));
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Read::Sound { path, result });
            }
            wake();
        });
    }

    /// A sound file read: ready to play, or why it can't be.
    pub(super) fn sound_read(&mut self, path: String, result: Result<fabric_media::Audio, String>) {
        if self.sound.as_ref().is_some_and(|(shown, _)| *shown == path) {
            let sound = match result {
                Ok(audio) => Sound::Ready { format: Format { sample_rate: audio.sample_rate, channels: audio.channels }, samples: Arc::new(audio.samples) },
                Err(err) => Sound::Failed(err),
            };
            self.sound = Some((path, sound));
        }
    }

    /// Stops what's playing, and forgets the sound read (another file shows, or the project changed).
    pub(super) fn stop_sound(&mut self) {
        self.player = None;
        self.sound = None;
    }

    /// The sound file at `path`: read once, then its player. False when it can't be decoded and the web view may play
    /// it instead (below what's said of why).
    pub(super) fn sound_ui(&mut self, ui: &mut Ui, path: &str) -> bool {
        if self.sound.as_ref().is_none_or(|(shown, _)| shown != path) {
            self.stop_sound();
            self.sound = Some((path.to_string(), Sound::Reading));
            self.read_sound(path);
        }
        let (format, samples) = match self.sound.as_ref().map(|(_, s)| s) {
            Some(Sound::Ready { format, samples }) => (*format, samples.clone()),
            Some(Sound::Failed(err)) => {
                ui.wrapped_label(&format!("This sound can't be played: {err}"));
                return super::preview::media_kind(path).is_none();
            }
            _ => {
                ui.weak("Reading…");
                return true;
            }
        };
        let frames = samples.len() / usize::from(format.channels.max(1));
        let length = frames as f64 / f64::from(format.sample_rate.max(1));
        ui.weak(&format!("{} Hz, {} channel{}, {}", format.sample_rate, format.channels, if format.channels == 1 { "" } else { "s" }, clock(length)));
        // The player opens on the first Play, at the sound's own format
        let state = self.player.as_ref().map_or(State::Stopped, |p| p.state());
        ui.horizontal_wrapped(|ui| {
            let (label, theme) = if state == State::Playing { ("Pause", "warning") } else { ("Play", "success") };
            if crate::widgets::button(ui, label, theme).clicked() && !crate::remote_screens::sound_refused(&mut self.note) {
                match state {
                    State::Playing => self.player.as_ref().map_or((), |p| p.pause()),
                    State::Paused => self.player.as_ref().map_or((), |p| p.resume()),
                    State::Stopped | State::Ended => {
                        if self.player.as_ref().is_none_or(|p| p.format() != format) {
                            self.player = match crate::media_codecs::open_player(format) {
                                Ok(player) => Some(player),
                                Err(err) => {
                                    self.note = Some(err.to_string());
                                    None
                                }
                            };
                        }
                        if let Some(player) = &self.player {
                            play_from_position(player, samples.clone(), format.channels);
                        }
                    }
                }
            }
            if ui.add_enabled(matches!(state, State::Playing | State::Paused), |ui| crate::widgets::button(ui, "Stop", "secondary")).clicked()
                && let Some(player) = &self.player
            {
                player.stop();
            }
        });
        let played = self.player.as_ref().map_or(0.0, |p| p.seconds());
        let mut at = played as f32;
        let r = position_bar(ui, &mut at, length);
        if r.changed()
            && let Some(player) = &self.player
        {
            player.seek((f64::from(at) * f64::from(format.sample_rate)) as u64);
        }
        ui.label(&format!("{} / {}", clock(played), clock(length)));
        if let Some(player) = &self.player {
            let mut volume = player.volume() * 100.0;
            if ui.slider(&mut volume, 0.0..=100.0, "Volume").changed() {
                player.set_volume(volume / 100.0);
            }
            if let Some(err) = player.take_error() {
                self.note = Some(err.to_string());
            }
        }
        // While it plays, the position moves on: drawn again a few times a second (a frame asked for, never a task
        // per frame, which piled up a waking task for every frame drawn meanwhile)
        if state == State::Playing {
            ui.ctx().request_repaint_after(0.2);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// While a sound plays, each frame asks the window for the next one a moment later (a task a frame waking the
    /// window piled up: every frame drawn meanwhile added another).
    #[test]
    fn a_playing_sound_asks_for_its_next_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let media = std::rc::Rc::new(std::cell::RefCell::new(Media::new(app, Arc::new(|| {}))));
        let samples: Vec<f32> = (0..80_000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        media.borrow_mut().sound = Some((String::from("tone.wav"), Sound::Ready { format: Format { sample_rate: 8000, channels: 1 }, samples: Arc::new(samples) }));
        // (An output that takes the sound only once let go, so it plays until the test has looked: the stand-in
        // takes it all at once, and the sound could end before a frame saw it playing)
        struct Held(Format, std::sync::mpsc::Receiver<()>);
        impl fabric_media::fabric_audio::Sink for Held {
            fn format(&self) -> Format {
                self.0
            }
            fn write(&mut self, _samples: &[f32]) -> Result<(), fabric_media::fabric_audio::AudioError> {
                let _ = self.1.recv();
                Ok(())
            }
        }
        let (let_go, held) = std::sync::mpsc::channel();
        media.borrow_mut().player = Some(fabric_media::fabric_audio::Player::new(Held(Format { sample_rate: 8000, channels: 1 }, held)));
        let drawn = media.clone();
        let mut h = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, "tone.wav");
        });
        h.set_size(fabric_ui::vec2(800.0, 600.0)).step();
        h.click(fabric_ui::Role::Button, "Play").step();
        // (The player starts on a thread of its own: playing shows once it has)
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.query(fabric_ui::Role::Button, "Pause").is_none() {
            assert!(std::time::Instant::now() < deadline, "{}", h.tree().dump());
            std::thread::yield_now();
            h.step();
        }
        for _ in 0..3 {
            assert!(h.step().repaint_after.is_some_and(|s| s <= 0.25), "the next frame asked for");
        }
        drop(let_go);
    }

    /// Play after the slider was moved on a stopped player plays from there, not from the start (2026-12-10: a stopped
    /// player's position moved with the slider, then Play went back to the start).
    #[test]
    fn play_after_moving_a_stopped_players_slider_plays_from_there() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let media = std::rc::Rc::new(std::cell::RefCell::new(Media::new(app, Arc::new(|| {}))));
        let format = Format { sample_rate: 8000, channels: 1 };
        media.borrow_mut().sound = Some((String::from("tone.wav"), Sound::Ready { format, samples: Arc::new(vec![0.1; 16_000]) }));
        // (An output that holds what it's given, so the player plays on until the test has looked)
        struct Held(Format, std::sync::mpsc::Receiver<()>);
        impl fabric_media::fabric_audio::Sink for Held {
            fn format(&self) -> Format {
                self.0
            }
            fn write(&mut self, _samples: &[f32]) -> Result<(), fabric_media::fabric_audio::AudioError> {
                let _ = self.1.recv();
                Ok(())
            }
        }
        let (let_go, held) = std::sync::mpsc::channel();
        let player = fabric_media::fabric_audio::Player::new(Held(format, held));
        // The slider moved while stopped
        player.seek(12_000);
        media.borrow_mut().player = Some(player);
        let drawn = media.clone();
        let mut h = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, "tone.wav");
        });
        h.set_size(fabric_ui::vec2(800.0, 600.0)).step();
        h.click(fabric_ui::Role::Button, "Play").step();
        let at = media.borrow().player.as_ref().unwrap().position();
        assert!(at >= 12_000, "played from {at}");
        drop(let_go);
    }

    /// Reads on their way when the player stops (another project opened, its tab closed) never land: a file shown
    /// next of the same path is read again (2026-12-10: another project's read of the same path could land).
    #[test]
    fn a_read_on_its_way_when_stopped_never_lands() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut media = Media::new(app, Arc::new(|| {}));
        let before = media.inbox.clone();
        media.stop();
        before.lock().unwrap().push(Read::Sound { path: String::from("a.wav"), result: Err(String::from("another project's")) });
        media.sound = Some((String::from("a.wav"), Sound::Reading));
        media.take_reads();
        assert!(matches!(media.sound, Some((_, Sound::Reading))));
    }

    #[test]
    fn files_plays_wav_flac_mp3_and_ogg_itself_and_shows_minutes_and_seconds() {
        assert!(plays_natively("song.FLAC") && plays_natively("a/b.wav") && plays_natively("theme.ogg") && plays_natively("live.mka"));
        assert!(plays_natively("song.mp3") && plays_natively("old.MP2"));
        assert!(plays_natively("voice.opus") && !plays_natively("clip.mp4"));
        assert!(plays_natively("song.M4A") && plays_natively("radio.aac"));
        assert_eq!((clock(0.0), clock(61.9), clock(3600.0)), ("0:00".into(), "1:01".into(), "60:00".into()));
    }
}
