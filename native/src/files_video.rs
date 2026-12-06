//! Files' video preview: a WebM, Matroska, MP4, MOV or IVF file whose video Fabric Media decodes (VP8, VP9, AV1)
//! played here, its picture drawn frame by frame and its sound (Opus, Vorbis, FLAC or MP3 beside it) played in step
//! by Fabric Media's player, whose position is the clock; with no sound, the clock is the computer's. Play and Pause,
//! Stop, and a slider for where it is (dragged to seek, from the nearest key frame). A video it can't decode (H.264
//! for now), or whose sound it can't (AAC), plays in the isolated web view as before, so a video never plays without
//! its sound. One plays at a time; it stops when another file shows, its tab closes or the project changes.

use super::{Files, Incoming};
use fabric_media::fabric_audio::{Format, Player, State};
use fabric_media::video::{Playback, Video};
use fabric_ui::{TextureId, Ui, vec2};
use std::sync::Arc;
use std::time::Instant;

/// The largest video file read to play here.
pub const MOST_VIDEO_BYTES: u64 = 1024 * 1024 * 1024;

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
    /// Played in the isolated web view (this can't decode it).
    Web,
}

pub struct Ready {
    playback: Playback,
    sound: Option<(Format, Arc<Vec<f32>>)>,
    /// The picture drawn, and which frame it is.
    texture: Option<(TextureId, usize)>,
    /// Without sound: where it was when last paused or sought, and since when it has played on from there.
    at: f64,
    since: Option<Instant>,
}

impl Ready {
    fn new(clip: Clip) -> Ready {
        let sound = clip.audio.map(|a| (Format { sample_rate: a.sample_rate, channels: a.channels }, Arc::new(a.samples)));
        Ready { playback: Playback::new(clip.video), sound, texture: None, at: 0.0, since: None }
    }
}

/// Where a video without sound is: `at`, plus the time since it started again when it's playing, no further than its
/// end.
pub fn clock_position(at: f64, playing_for: Option<f64>, duration: f64) -> f64 {
    (at + playing_for.unwrap_or(0.0)).min(duration.max(0.0))
}

impl Files {
    fn read_video(&self, path: &str) {
        let (app, inbox, wake, path) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), path.to_string());
        taskproxy::app::spawn_blocking(move || {
            let result = taskproxy::shell_view::project_file_bytes(&app, &path, MOST_VIDEO_BYTES).and_then(|bytes| {
                let video = fabric_media::video::read_video(&bytes)?;
                // (Sound it can't decode plays in the web view with the picture, rather than not at all)
                let audio = match fabric_media::decode_audio(&bytes) {
                    Ok(audio) => Some(audio),
                    Err(err) if err == fabric_media::NO_SOUND => None,
                    Err(err) => return Err(err),
                };
                Ok(Clip { video: Arc::new(video), audio })
            });
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Video { path, result });
            }
            wake();
        });
    }

    /// A video file read: played here, or in the web view when it can't be.
    pub(super) fn video_read(&mut self, path: String, result: Result<Clip, String>) {
        if self.video.as_ref().is_some_and(|(shown, _)| *shown == path) {
            let watch = match result {
                Ok(clip) => Watch::Ready(Box::new(Ready::new(clip))),
                Err(_) => Watch::Web,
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
            Watch::Web => return false,
            Watch::Ready(ready) => ready,
        };
        let duration = ready.playback.video().duration;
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
        // The picture for this moment, drawn once it changes
        let (width, height) = (ready.playback.video().width.max(1) as f32, ready.playback.video().height.max(1) as f32);
        if let Some(shown) = ready.playback.frame_at(position) {
            let (index, w, h, rgba) = (shown.index, shown.width, shown.height, shown.rgba.clone());
            if let Some(texture) = ui.ctx().load_image(w, h, rgba)
                && let Some((old, _)) = ready.texture.replace((texture, index))
            {
                ui.ctx().free_image(old);
            }
        }
        let name = path.rsplit('/').next().unwrap_or(path);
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
                            self.player = match Player::open_default(*format) {
                                Ok(player) => Some(player),
                                Err(err) => {
                                    self.note = Some(err.to_string());
                                    None
                                }
                            };
                        }
                        if let Some(player) = &self.player {
                            player.play(samples.clone());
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
        if ui.slider(&mut at, 0.0..=duration.max(0.001) as f32, "Position").changed() {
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
        // While it plays, drawn again for its next frame
        if state == State::Playing {
            let wake = self.wake.clone();
            taskproxy::app::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(15)).await;
                wake();
            });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_tries_webm_matroska_and_ivf_itself_and_a_silent_clock_stops_at_the_end() {
        assert!(may_play_natively("clip.WEBM") && may_play_natively("a/b.mkv") && may_play_natively("test.ivf"));
        assert!(may_play_natively("clip.MP4") && may_play_natively("take.mov") && !may_play_natively("song.mp3"));
        assert_eq!(clock_position(1.0, Some(0.5), 10.0), 1.5);
        assert_eq!(clock_position(9.0, Some(5.0), 10.0), 10.0);
        assert_eq!(clock_position(2.0, None, 10.0), 2.0);
    }
}
