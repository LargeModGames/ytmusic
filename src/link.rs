//! Links that people share.

use crate::ids::{AlbumId, ChannelId, PlaylistId, VideoId};

/// The target of a YouTube Music or YouTube address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Link {
  Track {
    video: VideoId,
    playlist: Option<PlaylistId>,
  },
  Playlist(PlaylistId),
  Album(AlbumId),
  Artist(ChannelId),
  Podcast(PlaylistId),
}

impl Link {
  /// Reads a music.youtube.com, youtube.com or youtu.be address. It sends no request.
  pub fn parse(text: &str) -> Option<Self> {
    let _ = text;
    todo!()
  }

  /// The music.youtube.com address to share.
  pub fn url(&self) -> String {
    todo!()
  }
}
