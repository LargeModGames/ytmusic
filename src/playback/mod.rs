//! Audio streams: which formats a track has, and how to read their bytes.

mod range;
mod report;
mod resolve;

pub use range::{ByteStream, StreamReader};
pub(crate) use resolve::Avoided;
pub use resolve::{AudioCodec, AudioFormat, Playback, VideoFormat};
