use serde::{Deserialize, Serialize};

use crate::ids::{PlaylistId, VideoId};
use crate::model::{Continuation, Page, Shelf, Track};
use crate::{Result, YtMusic};

/// What a play or radio button starts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchTarget {
  pub video_id: Option<VideoId>,
  pub playlist_id: Option<PlaylistId>,
  pub params: Option<String>,
}

/// A variant of a radio, for example "Deep cuts".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RadioChip {
  pub title: String,
  pub target: WatchTarget,
  pub selected: bool,
}

/// The "up next" list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WatchQueue {
  /// The first track is the seed when the target names a video.
  pub tracks: Page<Track>,
  pub playlist_id: Option<PlaylistId>,
  /// True for a radio that has no end.
  pub infinite: bool,
  pub chips: Vec<RadioChip>,
  /// The page id for [`YtMusic::lyrics_page`]. `None` when the song has no lyrics.
  pub lyrics_id: Option<String>,
  /// The page id for [`YtMusic::related_page`].
  pub related_id: Option<String>,
}

impl WatchTarget {
  /// An endless radio from one song.
  pub fn song_radio(video: &VideoId) -> Self {
    let _ = video;
    todo!()
  }

  /// An endless radio from a playlist or from the audio playlist of an album.
  pub fn playlist_radio(playlist: &PlaylistId) -> Self {
    let _ = playlist;
    todo!()
  }
}

impl YtMusic {
  /// Loads the queue behind a play or radio button.
  pub async fn watch(&self, target: &WatchTarget) -> Result<WatchQueue> {
    let _ = target;
    todo!()
  }

  pub async fn watch_next(&self, next: &Continuation) -> Result<Page<Track>> {
    let _ = next;
    todo!()
  }

  /// Full rows for a list of ids, in the same order. Unknown ids are left out.
  pub async fn tracks(&self, ids: &[VideoId]) -> Result<Vec<Track>> {
    let _ = ids;
    todo!()
  }

  /// Similar songs, playlists and artists for a song.
  pub async fn related_page(&self, related_id: &str) -> Result<Vec<Shelf>> {
    let _ = related_id;
    todo!()
  }
}
