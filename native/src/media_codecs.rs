//! What sound and video are decoded and played with: Fabric Media's own decoders, the computer's own for H.264, HEVC
//! and AAC (FFmpeg's libavcodec on Linux, Media Foundation, VideoToolbox and AudioToolbox), and the computer's sound
//! output. A test's are stand-ins written here, so the tests need no decoder or sound device on the computer.

use fabric_media::Codecs;
use fabric_media::fabric_audio::{AudioError, Format, Player};
use fabric_media::video::{Playback, Video};
use std::sync::Arc;

/// Where H.264, HEVC and AAC are decoded: by the computer, or in a test by `stand_in`'s.
pub fn codecs() -> Codecs {
    #[cfg(test)]
    return Codecs::stand_in(Arc::new(stand_in::Decoders));
    #[cfg(not(test))]
    Codecs::computer()
}

/// A sound file decoded (`fabric_media::decode_audio`, AAC by `codecs`).
pub fn decode_audio(bytes: &[u8]) -> Result<fabric_media::Audio, String> {
    fabric_media::decode_audio_in(bytes, &codecs())
}

/// A video file's first video track read (`fabric_media::video::read_video`, H.264 and HEVC by `codecs`).
pub fn read_video(bytes: &[u8]) -> Result<Video, String> {
    fabric_media::video::read_video_in(bytes, &codecs())
}

/// `decode_audio`, from a file on disk: only a video's sound is read.
pub fn decode_audio_file(file: std::fs::File) -> Result<fabric_media::Audio, String> {
    fabric_media::decode_audio_file_in(file, &codecs())
}

/// `read_video`, from a file on disk of any size: its frames are read as it plays.
pub fn read_video_file(file: std::fs::File) -> Result<Video, String> {
    fabric_media::video::read_video_file_in(file, &codecs())
}

/// A video's frames decoded as it plays.
pub fn playback(video: Arc<Video>) -> Playback {
    Playback::new_in(video, codecs())
}

/// A player on the computer's sound output, at `format`: in a test, on a stand-in that takes the sound at once.
pub fn open_player(format: Format) -> Result<Player, AudioError> {
    #[cfg(test)]
    return Ok(Player::new(stand_in::Output(format)));
    #[cfg(not(test))]
    Player::open_default(format)
}

/// The computer's decoders and sound output, as a test has them.
#[cfg(test)]
pub mod stand_in {
    use fabric_media::fabric_audio::{AudioError, Format, Sink};
    use fabric_media::fabric_system_codecs::{self as system, CodecError, Picture, Sound, VideoBackend, VideoCodec, VideoDecoder};

    /// How wide and high each picture of a stand-in video decoder is.
    pub const PICTURE: (u32, u32) = (4, 2);

    /// Stand-ins for the computer's H.264, HEVC and AAC decoders. A video frame gives a grey picture `PICTURE` big at
    /// once (as VideoToolbox gives them, in the order decoded); a frame with no data gives none. AAC gives a frame's
    /// silence a packet, at the rate and with the channels its setup says, as the computer's decoders do.
    pub struct Decoders;

    struct Video;

    impl VideoBackend for Video {
        fn decode(&mut self, frame: &[u8], tag: i64) -> Result<Vec<Picture>, CodecError> {
            if frame.is_empty() {
                return Ok(Vec::new());
            }
            let (width, height) = PICTURE;
            Ok(vec![Picture { tag, width, height, rgba: [128, 128, 128, 255].repeat((width * height) as usize) }])
        }

        fn finish(&mut self) -> Result<Vec<Picture>, CodecError> {
            Ok(Vec::new())
        }

        fn reset(&mut self) {}
    }

    impl system::Decoders for Decoders {
        fn video(&self, _codec: VideoCodec, _config: &[u8]) -> Result<VideoDecoder, CodecError> {
            Ok(VideoDecoder::from_backend(Box::new(Video)))
        }

        fn aac(&self, config: &[u8], channels: u16, packets: &[&[u8]]) -> Result<Sound, CodecError> {
            let setup = system::aac::config(config).ok_or_else(|| CodecError::Setup(String::from("The AAC setup is damaged.")))?;
            let channels = if channels == 0 { setup.channels } else { channels };
            let rate = setup.sbr_rate.unwrap_or(setup.sample_rate);
            let frame = setup.frame_length as usize * if setup.sbr_rate.is_some() { 2 } else { 1 };
            Ok(Sound { sample_rate: rate, channels, samples: vec![0.0; packets.len() * frame * usize::from(channels)] })
        }
    }

    /// A sound output that takes what it's given at once.
    pub struct Output(pub Format);

    impl Sink for Output {
        fn format(&self) -> Format {
            self.0
        }

        fn write(&mut self, _samples: &[f32]) -> Result<(), AudioError> {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// H.264 with AAC in MP4 is read and its sound decoded by the stand-ins: its frames as stored, in the order
    /// they're shown, and its sound's rate, channels and length as the file says.
    #[test]
    fn h264_and_aac_are_read_with_the_stand_ins() {
        let bytes = include_bytes!("../tests/fixtures/clip-h264.mp4");
        let video = read_video(bytes).unwrap();
        assert_eq!((video.codec, video.width, video.height), (fabric_media::video::Codec::H264, 96, 72));
        let audio = decode_audio(bytes).unwrap();
        assert_eq!((audio.sample_rate, audio.channels), (44_100, 2));
        let mut playback = playback(Arc::new(video));
        let shown = playback.frame_at(0.0).cloned().expect("a picture");
        assert_eq!((shown.index, shown.width, shown.height), (0, stand_in::PICTURE.0, stand_in::PICTURE.1));
        // Played on the stand-in output, which takes it at once
        let player = open_player(Format { sample_rate: 44_100, channels: 2 }).unwrap();
        assert_eq!(player.format().sample_rate, 44_100);
    }
}
