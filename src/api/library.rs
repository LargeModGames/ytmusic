use serde::{Deserialize, Serialize};

use crate::model::{Album, Artist, Continuation, Page, Playlist, Podcast, Track};
use crate::{Result, YtMusic};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SortOrder {
  /// The newest first.
  #[default]
  Recent,
  TitleAscending,
  TitleDescending,
}

impl YtMusic {
  /// Own and saved playlists. Own ones have `owned: Some(true)`.
  pub async fn library_playlists(&self) -> Result<Page<Playlist>> {
    todo!()
  }

  pub async fn library_playlists_next(&self, next: &Continuation) -> Result<Page<Playlist>> {
    let _ = next;
    todo!()
  }

  /// The songs that were saved to the library. Liked songs are a playlist of their own.
  pub async fn library_songs(&self, order: SortOrder) -> Result<Page<Track>> {
    let _ = order;
    todo!()
  }

  pub async fn library_songs_next(&self, next: &Continuation) -> Result<Page<Track>> {
    let _ = next;
    todo!()
  }

  pub async fn library_albums(&self, order: SortOrder) -> Result<Page<Album>> {
    let _ = order;
    todo!()
  }

  pub async fn library_albums_next(&self, next: &Continuation) -> Result<Page<Album>> {
    let _ = next;
    todo!()
  }

  /// The artists that the account subscribes to.
  pub async fn library_artists(&self, order: SortOrder) -> Result<Page<Artist>> {
    let _ = order;
    todo!()
  }

  pub async fn library_artists_next(&self, next: &Continuation) -> Result<Page<Artist>> {
    let _ = next;
    todo!()
  }

  pub async fn library_podcasts(&self) -> Result<Page<Podcast>> {
    todo!()
  }
}
