//! A sound or video file's player, for each screen that previews one (Files, the Git Controller): sound and video
//! Fabric Media decodes are read off the window's thread and played here (`sound`, `video`); what it can't is left
//! for the screen to play in the isolated web view. One plays at a time per screen, and it stops when another file
//! shows (`ui` with another path, or `stop`).

use super::{sound, video};
use fabric_ui::{TextureId, Ui};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;

/// A file read, for the player.
pub enum Read {
    /// A sound file, decoded to play, or why it couldn't be.
    Sound { path: String, result: Result<fabric_media::Audio, String> },
    /// A video file, read to play, or why it can't be played here.
    Video { path: String, result: Result<video::Clip, String> },
}

/// A screen's sound and video player.
pub struct Media {
    pub(super) app: AppCtx,
    pub(super) wake: Arc<dyn Fn() + Send + Sync>,
    pub(super) inbox: Arc<Mutex<Vec<Read>>>,
    /// The sound file read to play (its path), as it is.
    pub(super) sound: Option<(String, sound::Sound)>,
    /// The video file read to play (its path), as it is.
    pub(super) video: Option<(String, video::Watch)>,
    pub(super) player: Option<fabric_media::fabric_audio::Player>,
    /// What went wrong playing, for the screen to say.
    pub note: Option<String>,
    /// Pictures no longer shown, freed on the next frame.
    pub(super) unused_textures: Vec<TextureId>,
    /// Files read to play, for tests to count.
    #[cfg(test)]
    pub(super) reads: std::sync::atomic::AtomicUsize,
}

impl Media {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Media {
        Media {
            app,
            wake,
            inbox: Arc::default(),
            sound: None,
            video: None,
            player: None,
            note: None,
            unused_textures: Vec::new(),
            #[cfg(test)]
            reads: Default::default(),
        }
    }

    /// Whether `path` is sound or video this may play itself, by its name (whether it can is known once it's read).
    pub fn may_play(path: &str) -> bool {
        sound::plays_natively(path) || video::may_play_natively(path)
    }

    /// Whether no file is read or playing.
    pub fn idle(&self) -> bool {
        self.sound.is_none() && self.video.is_none()
    }

    /// Whether the file at `path` is the one read or playing.
    pub fn shows(&self, path: &str) -> bool {
        self.sound.as_ref().is_some_and(|(p, _)| p == path) || self.video.as_ref().is_some_and(|(p, _)| p == path)
    }

    /// The player for the file at `path`, read the first time it's asked for, anything else stopping. False when it
    /// isn't sound or video this plays (or the computer has no decoder for it), so the screen plays it in the web
    /// view, below what this said of why.
    pub fn ui(&mut self, ui: &mut Ui, path: &str) -> bool {
        self.free_unused(ui);
        self.take_reads();
        if self.sound.as_ref().is_some_and(|(shown, _)| shown != path) {
            self.stop_sound();
        }
        if self.video.as_ref().is_some_and(|(shown, _)| shown != path) {
            self.stop_video();
        }
        if sound::plays_natively(path) {
            return self.sound_ui(ui, path);
        }
        video::may_play_natively(path) && self.video_ui(ui, path)
    }

    /// Stops what plays, and forgets what was read (another file shows, its tab closed, or the project changed).
    pub fn stop(&mut self) {
        self.stop_sound();
        self.stop_video();
        // (Reads still on their way are of files no longer shown, perhaps another project's of the same path: a file
        // shown next is read again, into an inbox of its own)
        self.inbox = Arc::default();
    }

    /// Stops what plays, and gives the pictures to free (the screen starting again).
    pub fn release(&mut self) -> Vec<TextureId> {
        self.stop();
        std::mem::take(&mut self.unused_textures)
    }

    /// Takes pictures to free on the next frame, as from a player this one replaced.
    pub fn adopt(&mut self, textures: Vec<TextureId>) {
        self.unused_textures.extend(textures);
    }

    /// Frees the pictures no longer shown.
    pub fn free_unused(&mut self, ui: &mut Ui) {
        for texture in std::mem::take(&mut self.unused_textures) {
            ui.ctx().free_image(texture);
        }
    }

    /// Whether the video at `path` is drawn here, and whether it went to the web view (None while it's read).
    #[cfg(test)]
    pub fn video_state(&self, path: &str) -> Option<(bool, bool)> {
        match &self.video {
            Some((shown, video::Watch::Ready(ready))) if shown == path => Some((ready.drawn(), false)),
            Some((shown, video::Watch::Web(_))) if shown == path => Some((false, true)),
            _ => None,
        }
    }

    /// The files read since the last frame.
    pub(super) fn take_reads(&mut self) {
        let reads = self.inbox.lock().map(|mut inbox| std::mem::take(&mut *inbox)).unwrap_or_default();
        for read in reads {
            match read {
                Read::Sound { path, result } => self.sound_read(path, result),
                Read::Video { path, result } => self.video_read(path, result),
            }
        }
    }
}
