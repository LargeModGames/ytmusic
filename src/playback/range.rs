use std::ops::Range;
use std::pin::Pin;

use bytes::Bytes;
use futures_core::Stream;

use super::AudioFormat;
use crate::{Result, YtMusic};

/// The bytes of one read, in order.
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>;

/// Reads one audio file by byte ranges. It asks for a new address when the old one stops.
#[derive(Clone)]
pub struct StreamReader {
  _private: (),
}

impl StreamReader {
  /// The size of the file.
  pub fn len(&self) -> u64 {
    todo!()
  }

  pub fn is_empty(&self) -> bool {
    self.len() == 0
  }

  /// Streams a range. The end is exclusive.
  pub fn read(&self, range: Range<u64>) -> ByteStream {
    let _ = range;
    todo!()
  }

  /// Reads a small range into memory.
  pub async fn read_all(&self, range: Range<u64>) -> Result<Bytes> {
    let _ = range;
    todo!()
  }
}

impl YtMusic {
  /// A reader for one format of [`YtMusic::playback`].
  pub fn stream(&self, video: &crate::VideoId, format: &AudioFormat) -> StreamReader {
    let _ = (video, format);
    todo!()
  }
}
