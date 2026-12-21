use super::SortOrder;
use crate::model::{Album, Artist, Continuation, Page, Track};
use crate::{Result, YtMusic};

impl YtMusic {
  /// The songs that the account holder uploaded.
  pub async fn uploaded_songs(&self, order: SortOrder) -> Result<Page<Track>> {
    let _ = order;
    todo!()
  }

  pub async fn uploaded_songs_next(&self, next: &Continuation) -> Result<Page<Track>> {
    let _ = next;
    todo!()
  }

  pub async fn uploaded_albums(&self, order: SortOrder) -> Result<Page<Album>> {
    let _ = order;
    todo!()
  }

  pub async fn uploaded_artists(&self, order: SortOrder) -> Result<Page<Artist>> {
    let _ = order;
    todo!()
  }

  /// Deletes an uploaded song with its `upload_id`. This cannot be undone.
  pub async fn delete_upload(&self, upload_id: &str) -> Result<()> {
    let _ = upload_id;
    todo!()
  }
}
