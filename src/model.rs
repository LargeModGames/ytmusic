//! What the client returns. The types hold no JSON and no renderer names.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::ids::{AlbumId, ChannelId, PlaylistId, SetVideoId, VideoId};

/// The position after a page. Give it to the `_next` method that belongs to the first page.
///
/// It belongs to the visitor id of the answer that issued it. To use a stored one in a later
/// run, also restore the visitor id, see [`Builder::visitor_id`](crate::Builder::visitor_id).
/// With another visitor id, a radio for example starts again.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Continuation(pub(crate) String);

impl Continuation {
  /// Restores a continuation that was stored with [`Continuation::as_str`].
  pub fn from_token(token: impl Into<String>) -> Self {
    Self(token.into())
  }

  /// The token, to store it.
  pub fn as_str(&self) -> &str {
    &self.0
  }
}

/// One page of a list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page<T> {
  /// The entries of this page.
  pub items: Vec<T>,
  /// The next page. `None` after the last one.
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

/// One size of a picture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thumbnail {
  /// The address of the picture.
  pub url: String,
  /// The width in pixels, or 0 when the server does not name it.
  pub width: u32,
  /// The height in pixels, or 0 when the server does not name it.
  pub height: u32,
}

/// An artist that a row names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRef {
  /// The name as the row writes it.
  pub name: String,
  /// The page of the artist. `None` for a name without a link.
  pub id: Option<ChannelId>,
}

/// An album that a row names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumRef {
  /// The title as the row writes it.
  pub title: String,
  /// The page of the album. `None` for a title without a link.
  pub id: Option<AlbumId>,
}

/// What a track is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum TrackKind {
  /// The album version of a song.
  Song,
  /// A music video or a video of a user.
  Video,
  /// A file that the account holder uploaded.
  Upload,
  /// A podcast episode.
  Episode,
  /// The row does not tell the kind.
  #[default]
  Unknown,
}

/// The rating of a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LikeStatus {
  /// The account likes the song.
  Liked,
  /// The account disliked the song.
  Disliked,
  /// There is no rating.
  Indifferent,
}

/// The library state of a song, with the tokens that change it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LibraryState {
  /// True when the song is in the library.
  pub in_library: bool,
  /// Give it to [`YtMusic::send_feedback`](crate::YtMusic::send_feedback) to save the song.
  pub add_token: Option<String>,
  /// Give it to [`YtMusic::send_feedback`](crate::YtMusic::send_feedback) to remove the song.
  pub remove_token: Option<String>,
}

/// A song, a video, an upload or a podcast episode.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Track {
  /// `None` for a deleted or private entry of a playlist.
  pub video_id: Option<VideoId>,
  /// The title. It is empty for an entry that cannot be read.
  pub title: String,
  /// The artists in the order of the row. An episode names its show here.
  pub artists: Vec<ArtistRef>,
  /// The album. Videos and episodes have none.
  pub album: Option<AlbumRef>,
  /// The length. `None` when the row does not show it.
  pub duration: Option<Duration>,
  /// The cover in different sizes.
  pub thumbnails: Vec<Thumbnail>,
  /// What the track is.
  pub kind: TrackKind,
  /// True for explicit words.
  pub explicit: bool,
  /// False for an entry that the server shows but does not play.
  pub available: bool,
  /// The number on an album page.
  pub track_number: Option<u32>,
  /// The identity of this row in a playlist. Playlist edits use it.
  pub set_video_id: Option<SetVideoId>,
  /// `None` for a guest, or when the row does not tell it. The rating can belong to another
  /// version of the song, for example its music video, and that version has another id.
  pub like: Option<LikeStatus>,
  /// The library state. `None` without a session, or when the row does not tell it.
  pub library: Option<LibraryState>,
  /// The play or view count as the server writes it.
  pub plays: Option<String>,
  /// The token that removes this row from the listening history.
  pub history_token: Option<String>,
  /// The id that deletes an uploaded track.
  pub upload_id: Option<String>,
}

/// The kind of a release.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum AlbumKind {
  /// An album, or a release of an unknown kind.
  #[default]
  Album,
  /// A single.
  Single,
  /// An EP.
  Ep,
  /// An audiobook.
  Audiobook,
}

/// A release as a card or a header shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Album {
  /// The page of the release.
  pub id: AlbumId,
  /// The title.
  pub title: String,
  /// The artists of the release.
  pub artists: Vec<ArtistRef>,
  /// The kind of the release.
  pub kind: AlbumKind,
  /// The release year as the server writes it.
  pub year: Option<String>,
  /// The cover in different sizes.
  pub thumbnails: Vec<Thumbnail>,
  /// True for explicit words.
  pub explicit: bool,
  /// The playlist with the audio of this album. Playback and "save" use it.
  pub playlist_id: Option<PlaylistId>,
}

/// An artist or a user channel as a card or a header shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Artist {
  /// The page of the artist.
  pub id: ChannelId,
  /// The name.
  pub name: String,
  /// The picture in different sizes.
  pub thumbnails: Vec<Thumbnail>,
  /// The audience or subscriber count as the server writes it.
  pub audience: Option<String>,
}

/// A playlist as a card or a header shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Playlist {
  /// The page of the playlist.
  pub id: PlaylistId,
  /// The title.
  pub title: String,
  /// The account that made it. `None` when the card does not name one.
  pub author: Option<ArtistRef>,
  /// The text under the title, for example "Eagles, Fleetwood Mac".
  pub description: Option<String>,
  /// The number of entries. `None` when the card does not show it.
  pub track_count: Option<u32>,
  /// The cover in different sizes.
  pub thumbnails: Vec<Thumbnail>,
  /// True when the signed-in account can edit it. `None` when the list does not tell.
  pub owned: Option<bool>,
}

impl Playlist {
  /// A playlist with an id and a title only, for a host that knows no more.
  pub fn new(id: PlaylistId, title: impl Into<String>) -> Self {
    Self {
      id,
      title: title.into(),
      author: None,
      description: None,
      track_count: None,
      thumbnails: Vec::new(),
      owned: None,
    }
  }
}

/// A podcast show.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Podcast {
  /// The list with the episodes.
  pub id: PlaylistId,
  /// The title.
  pub title: String,
  /// The channel of the show.
  pub author: Option<ArtistRef>,
  /// The cover in different sizes.
  pub thumbnails: Vec<Thumbnail>,
}

/// One card or row of a mixed list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub enum Item {
  /// A song, a video or an episode.
  Track(Track),
  /// A release.
  Album(Album),
  /// An artist or a user channel.
  Artist(Artist),
  /// A playlist or a mix.
  Playlist(Playlist),
  /// A podcast show.
  Podcast(Podcast),
}

/// A page behind a "more" button or a mood.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BrowseTarget {
  /// The page id.
  pub browse_id: String,
  /// A code of the server for the variant of the page. Keep it unchanged.
  pub params: Option<String>,
}

/// A titled row of cards.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Shelf {
  /// The title. It is empty for the rest of a long list.
  pub title: String,
  /// The small text above the title.
  pub strapline: Option<String>,
  /// The cards or rows.
  pub items: Vec<Item>,
  /// The page with the full list. Open it with [`YtMusic::browse`](crate::YtMusic::browse).
  pub more: Option<BrowseTarget>,
}

/// A filter chip or a mood.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Category {
  /// The name to show.
  pub title: String,
  /// Open it with [`YtMusic::browse`](crate::YtMusic::browse).
  pub target: BrowseTarget,
  /// The accent color as `0xAARRGGBB`.
  pub color: Option<u32>,
}

/// Who can open a playlist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Privacy {
  /// All users, also through the search.
  Public,
  /// All users with the link.
  Unlisted,
  /// Only the account that owns it.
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
