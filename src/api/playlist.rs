use serde::{Deserialize, Serialize};

use crate::ids::{PlaylistId, SetVideoId, VideoId};
use crate::model::{Continuation, Page, Playlist, Privacy, Track};
use crate::{Result, YtMusic};

#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistPage {
  pub playlist: Playlist,
  /// True when the signed-in account can edit the playlist.
  pub owned: bool,
  pub collaborative: bool,
  /// `None` for a playlist of another account.
  pub privacy: Option<Privacy>,
  /// True when the account saved a playlist of another account. `None` without a session.
  pub saved: Option<bool>,
  /// Entries without a video stay in the list, so each row keeps its position.
  pub tracks: Page<Track>,
}

/// What an add does with a song that is already in the playlist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Duplicates {
  /// The server refuses the whole edit.
  #[default]
  Refuse,
  Allow,
}

/// One change of a playlist. A call applies its edits in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaylistEdit {
  Add {
    video: VideoId,
    duplicates: Duplicates,
  },
  /// Removes one entry. Other entries of the same video stay.
  Remove {
    entry: SetVideoId,
    video: VideoId,
  },
  /// Moves an entry before another one, or to the end.
  Move {
    entry: SetVideoId,
    before: Option<SetVideoId>,
  },
  Rename(String),
  Describe(String),
  SetPrivacy(Privacy),
}

/// The identity that the server gave to an added entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedEntry {
  pub video: VideoId,
  pub entry: SetVideoId,
}

impl YtMusic {
  /// The header and the first page of tracks. `PlaylistId::liked_songs()` works too.
  pub async fn playlist(&self, id: &PlaylistId) -> Result<PlaylistPage> {
    let _ = id;
    todo!()
  }

  pub async fn playlist_next(&self, next: &Continuation) -> Result<Page<Track>> {
    let _ = next;
    todo!()
  }

  /// Creates a playlist. After a timeout, read the library before a second try.
  pub async fn create_playlist(
    &self,
    title: &str,
    description: &str,
    privacy: Privacy,
    videos: &[VideoId],
  ) -> Result<PlaylistId> {
    let _ = (title, description, privacy, videos);
    todo!()
  }

  pub async fn delete_playlist(&self, id: &PlaylistId) -> Result<()> {
    let _ = id;
    todo!()
  }

  /// Applies the edits in one call. The server applies all of them or none.
  pub async fn edit_playlist(
    &self,
    id: &PlaylistId,
    edits: &[PlaylistEdit],
  ) -> Result<Vec<AddedEntry>> {
    let _ = (id, edits);
    todo!()
  }
}
