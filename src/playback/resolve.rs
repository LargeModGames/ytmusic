use std::fmt;
use std::ops::Range;
use std::time::Duration;

use tokio::time::Instant;

use crate::ids::VideoId;
use crate::{Result, YtMusic};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AudioCodec {
  /// AAC-LC in fragmented MP4.
  Aac,
  /// HE-AAC in fragmented MP4.
  HeAac,
  /// Opus in WebM.
  Opus,
}

/// One audio file of a track. `Debug` does not show the address.
#[derive(Clone)]
pub struct AudioFormat {
  pub itag: u32,
  pub mime_type: String,
  pub codec: AudioCodec,
  /// Bits per second.
  pub bitrate: u32,
  pub sample_rate: u32,
  pub channels: u32,
  /// The size of the file in bytes.
  pub content_length: u64,
  pub duration: Duration,
  /// How much louder the track is than the target level, in decibels.
  pub loudness_db: Option<f32>,
  /// The bytes with the decoder setup.
  pub init_range: Option<Range<u64>>,
  /// The bytes with the seek table.
  pub index_range: Option<Range<u64>>,
  pub(crate) url: String,
}

/// One video-only file of a track. `Debug` does not show the address.
#[derive(Clone)]
pub struct VideoFormat {
  pub itag: u32,
  pub mime_type: String,
  pub width: u32,
  pub height: u32,
  pub fps: u32,
  pub bitrate: u32,
  pub content_length: Option<u64>,
  pub(crate) url: String,
}

/// The streams of one track. The addresses work only for this IP address and until `expires_at`.
#[derive(Clone, Debug)]
pub struct Playback {
  pub video_id: VideoId,
  /// Best quality first.
  pub audio: Vec<AudioFormat>,
  /// Largest picture first.
  pub video: Vec<VideoFormat>,
  pub duration: Duration,
  pub expires_at: Instant,
}

impl Playback {
  /// The AAC file with the highest bit rate that is not above `max_bitrate`, or the lowest one.
  pub fn best_aac(&self, max_bitrate: Option<u32>) -> Option<&AudioFormat> {
    let _ = max_bitrate;
    todo!()
  }
}

impl YtMusic {
  /// Asks for the streams of a track. The call never sends the session.
  pub async fn playback(&self, id: &VideoId) -> Result<Playback> {
    let _ = id;
    todo!()
  }
}

impl fmt::Debug for AudioFormat {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("AudioFormat")
      .field("itag", &self.itag)
      .field("codec", &self.codec)
      .field("bitrate", &self.bitrate)
      .field("content_length", &self.content_length)
      .finish_non_exhaustive()
  }
}

impl fmt::Debug for VideoFormat {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("VideoFormat")
      .field("itag", &self.itag)
      .field("width", &self.width)
      .field("height", &self.height)
      .finish_non_exhaustive()
  }
}
