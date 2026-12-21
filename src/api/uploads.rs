use serde_json::json;

use super::library::{albums, artists, songs};
use super::SortOrder;
use crate::model::{Album, Artist, Continuation, Page, Track};
use crate::{Result, YtMusic};

const SONGS: &str = "FEmusic_library_privately_owned_tracks";
const ALBUMS: &str = "FEmusic_library_privately_owned_releases";
const ARTISTS: &str = "FEmusic_library_privately_owned_artists";

impl YtMusic {
  /// The songs that the account holder uploaded.
  pub async fn uploaded_songs(&self, order: SortOrder) -> Result<Page<Track>> {
    self.library_page(SONGS, Some(order), songs).await
  }

  pub async fn uploaded_songs_next(&self, next: &Continuation) -> Result<Page<Track>> {
    self.library_next(next, songs).await
  }

  pub async fn uploaded_albums(&self, order: SortOrder) -> Result<Page<Album>> {
    self.library_page(ALBUMS, Some(order), albums).await
  }

  pub async fn uploaded_albums_next(&self, next: &Continuation) -> Result<Page<Album>> {
    self.library_next(next, albums).await
  }

  pub async fn uploaded_artists(&self, order: SortOrder) -> Result<Page<Artist>> {
    self.library_page(ARTISTS, Some(order), artists).await
  }

  pub async fn uploaded_artists_next(&self, next: &Continuation) -> Result<Page<Artist>> {
    self.library_next(next, artists).await
  }

  /// Deletes an uploaded song with its `upload_id`. This cannot be undone.
  pub async fn delete_upload(&self, upload_id: &str) -> Result<()> {
    let body = json!({ "entityId": upload_id });
    let endpoint = "music/delete_privately_owned_entity";
    self.change(endpoint, body).await.map(drop)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::json::Nav;
  use crate::model::TrackKind;
  use crate::testing::{fixture, Mock, Reply};
  use crate::Error;

  #[tokio::test]
  async fn uploaded_songs_have_a_delete_id_and_a_next_page() {
    let page = fixture("doc_uploaded_songs");
    let shelf = &page["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][1]["tabRenderer"]
      ["content"]["sectionListRenderer"]["contents"][0]["musicShelfRenderer"];
    let next = json!({ "continuationContents": { "musicShelfContinuation": shelf } });
    let mock = Mock::start([Reply::json(&page), Reply::json(&next)]).await;
    let client = mock.signed_in();
    let first = client.uploaded_songs(SortOrder::Recent).await.unwrap();
    assert_eq!(first.items.len(), 2);
    let song = &first.items[0];
    assert_eq!(song.kind, TrackKind::Upload);
    assert_eq!(song.upload_id.as_deref(), Some("t_po_1"));
    assert_eq!(song.artists[0].name, "Ann Band");
    let album = song.album.as_ref().unwrap().id.as_ref().unwrap();
    assert_eq!(
      album.as_str(),
      "FEmusic_library_privately_owned_release_detailb_po_1"
    );
    assert_eq!(first.items[1].album, None);

    let second = client.uploaded_songs_next(&first.next.unwrap()).await;
    assert_eq!(second.unwrap().items.len(), 2);
    let requests = mock.requests();
    assert_eq!(
      requests[0].json().str_at("browseId"),
      Some("FEmusic_library_privately_owned_tracks")
    );
    assert_eq!(requests[1].json().str_at("continuation"), Some("uploads-2"));
  }

  #[tokio::test]
  async fn an_upload_is_deleted_with_its_entity_id() {
    let mock = Mock::start([Reply::json(&json!({ "actions": [] }))]).await;
    mock.signed_in().delete_upload("t_po_1").await.unwrap();
    let request = &mock.requests()[0];
    assert_eq!(
      request.path,
      "/youtubei/v1/music/delete_privately_owned_entity?prettyPrint=false"
    );
    assert_eq!(request.json().str_at("entityId"), Some("t_po_1"));
    let result = mock.guest().delete_upload("t_po_1").await;
    assert!(matches!(result, Err(Error::SignInRequired)));
  }
}
