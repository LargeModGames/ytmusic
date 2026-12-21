use std::time::Duration;

use crate::ids::{AlbumId, PlaylistId};
use crate::model::{Album, Track};
use crate::{Result, YtMusic};

#[derive(Clone, Debug, PartialEq)]
pub struct AlbumPage {
  /// The header. Its `playlist_id` saves the album with [`YtMusic::save_playlist`].
  pub album: Album,
  pub description: Option<String>,
  /// The album versions of the songs, also when the page shows the music videos.
  pub tracks: Vec<Track>,
  /// The sum of the track times that are known.
  pub duration: Duration,
  /// True when the account saved this album. `None` without a session.
  pub saved: Option<bool>,
  pub other_versions: Vec<Album>,
  pub related: Vec<Album>,
}

impl YtMusic {
  pub async fn album(&self, id: &AlbumId) -> Result<AlbumPage> {
    let _ = id;
    todo!()
  }

  /// Finds the album page of an `OLAK5uy_…` playlist.
  pub async fn album_of_playlist(&self, id: &PlaylistId) -> Result<AlbumId> {
    let _ = id;
    todo!()
  }
}
