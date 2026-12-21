use crate::ids::{PlaylistId, VideoId};
use crate::model::LikeStatus;
use crate::{Result, YtMusic};

impl YtMusic {
  /// Likes or dislikes a song, or removes the rating.
  pub async fn rate_song(&self, id: &VideoId, status: LikeStatus) -> Result<()> {
    let _ = (id, status);
    todo!()
  }

  /// Saves a playlist, an album or a podcast to the library, or removes it.
  /// For an album, use the `playlist_id` of the album.
  pub async fn save_playlist(&self, id: &PlaylistId, saved: bool) -> Result<()> {
    let _ = (id, saved);
    todo!()
  }

  /// Uses the tokens of a [`crate::model::LibraryState`] or of a history row.
  pub async fn send_feedback(&self, tokens: &[&str]) -> Result<()> {
    let _ = tokens;
    todo!()
  }
}
