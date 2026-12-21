use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ids::VideoId;
use crate::{Result, YtMusic};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
  /// `None` in lyrics without times.
  pub start: Option<Duration>,
  pub end: Option<Duration>,
  pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lyrics {
  pub lines: Vec<LyricLine>,
  /// The provider, for example "Source: LyricFind".
  pub source: Option<String>,
}

impl Lyrics {
  pub fn is_synced(&self) -> bool {
    !self.lines.is_empty() && self.lines.iter().all(|line| line.start.is_some())
  }
}

impl YtMusic {
  /// The lyrics of a song, with times when the service has them.
  pub async fn lyrics(&self, id: &VideoId) -> Result<Option<Lyrics>> {
    let _ = id;
    todo!()
  }

  /// The lyrics behind [`crate::WatchQueue::lyrics_id`].
  pub async fn lyrics_page(&self, lyrics_id: &str) -> Result<Option<Lyrics>> {
    let _ = lyrics_id;
    todo!()
  }
}
