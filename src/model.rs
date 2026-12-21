//! What the client returns. The types hold no JSON and no renderer names.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ids::{AlbumId, ChannelId, PlaylistId, SetVideoId, VideoId};

/// The position after a page. Give it back to the method that returned it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Continuation(pub(crate) String);

impl Continuation {
  /// Restores a continuation that was stored with [`Continuation::as_str`].
  pub fn from_token(token: impl Into<String>) -> Self {
    Self(token.into())
  }

  pub fn as_str(&self) -> &str {
    &self.0
  }
}

/// One page of a list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
  pub items: Vec<T>,
  pub next: Option<Continuation>,
}

impl<T> Default for Page<T> {
  fn default() -> Self {
    Self {
      items: Vec::new(),
      next: None,
    }
  }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnail {
  pub url: String,
  pub width: u32,
  pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRef {
  pub name: String,
  pub id: Option<ChannelId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumRef {
  pub title: String,
  pub id: Option<AlbumId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrackKind {
  /// The album version of a song.
  Song,
  /// A music video or a video of a user.
  Video,
  /// A file that the account holder uploaded.
  Upload,
  /// A podcast episode.
  Episode,
  #[default]
  Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LikeStatus {
  Liked,
  Disliked,
  Indifferent,
}

/// The library state of a song, with the tokens that change it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryState {
  pub in_library: bool,
  pub add_token: Option<String>,
  pub remove_token: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Track {
  /// `None` for a deleted or private entry of a playlist.
  pub video_id: Option<VideoId>,
  pub title: String,
  pub artists: Vec<ArtistRef>,
  pub album: Option<AlbumRef>,
  pub duration: Option<Duration>,
  pub thumbnails: Vec<Thumbnail>,
  pub kind: TrackKind,
  pub explicit: bool,
  /// False for an entry that the server shows but does not play.
  pub available: bool,
  /// The number on an album page.
  pub track_number: Option<u32>,
  /// The identity of this row in a playlist. Playlist edits use it.
  pub set_video_id: Option<SetVideoId>,
  /// `None` without a session.
  pub like: Option<LikeStatus>,
  pub library: Option<LibraryState>,
  /// The play or view count as the server writes it.
  pub plays: Option<String>,
  /// The token that removes this row from the listening history.
  pub history_token: Option<String>,
  /// The id that deletes an uploaded track.
  pub upload_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AlbumKind {
  #[default]
  Album,
  Single,
  Ep,
  Audiobook,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Album {
  pub id: AlbumId,
  pub title: String,
  pub artists: Vec<ArtistRef>,
  pub kind: AlbumKind,
  pub year: Option<String>,
  pub thumbnails: Vec<Thumbnail>,
  pub explicit: bool,
  /// The playlist with the audio of this album. Playback and "save" use it.
  pub playlist_id: Option<PlaylistId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Artist {
  pub id: ChannelId,
  pub name: String,
  pub thumbnails: Vec<Thumbnail>,
  /// The audience or subscriber count as the server writes it.
  pub audience: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Playlist {
  pub id: PlaylistId,
  pub title: String,
  pub author: Option<ArtistRef>,
  /// The text under the title, for example "Eagles, Fleetwood Mac".
  pub description: Option<String>,
  pub track_count: Option<u32>,
  pub thumbnails: Vec<Thumbnail>,
  /// True when the signed-in account can edit it. `None` when the list does not tell.
  pub owned: Option<bool>,
}

/// A podcast show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Podcast {
  pub id: PlaylistId,
  pub title: String,
  pub author: Option<ArtistRef>,
  pub thumbnails: Vec<Thumbnail>,
}

/// One card or row of a mixed list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Item {
  Track(Track),
  Album(Album),
  Artist(Artist),
  Playlist(Playlist),
  Podcast(Podcast),
}

/// A page behind a "more" button or a mood.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BrowseTarget {
  pub browse_id: String,
  pub params: Option<String>,
}

/// A titled row of cards.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
  pub title: String,
  /// The small text above the title.
  pub strapline: Option<String>,
  pub items: Vec<Item>,
  pub more: Option<BrowseTarget>,
}

/// A filter chip or a mood.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Category {
  pub title: String,
  pub target: BrowseTarget,
  /// The accent color as `0xAARRGGBB`.
  pub color: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Privacy {
  Public,
  Unlisted,
  Private,
}

/// Returns the thumbnail that is at least `size` pixels wide, or the largest one.
pub fn thumbnail_at_least(thumbnails: &[Thumbnail], size: u32) -> Option<&Thumbnail> {
  thumbnails
    .iter()
    .filter(|t| t.width >= size)
    .min_by_key(|t| t.width)
    .or_else(|| thumbnails.iter().max_by_key(|t| t.width))
}

impl Thumbnail {
  /// The address of this picture at another size, for hosts that scale on demand.
  pub fn at_size(&self, size: u32) -> String {
    let scalable = ["googleusercontent.com/", "ggpht.com/"]
      .iter()
      .any(|host| self.url.contains(host));
    match self.url.rfind('=') {
      Some(at) if scalable => format!("{}=w{size}-h{size}-l90-rj", &self.url[..at]),
      _ => self.url.clone(),
    }
  }
}
