use serde_json::{Value, json};

use crate::ids::{PlaylistId, VideoId};
use crate::json::Nav;
use crate::model::LikeStatus;
use crate::{Error, Result, YtMusic};

impl YtMusic {
  /// Likes or dislikes a song, or removes the rating.
  ///
  /// The service can keep the rating with another version of the song, for example its music
  /// video. The liked songs then show another `video_id` than the rated one.
  pub async fn rate_song(&self, id: &VideoId, status: LikeStatus) -> Result<()> {
    let endpoint = match status {
      LikeStatus::Liked => "like/like",
      LikeStatus::Disliked => "like/dislike",
      LikeStatus::Indifferent => "like/removelike",
    };
    let body = json!({ "target": { "videoId": id } });
    self.change(endpoint, body).await.map(drop)
  }

  /// Saves a playlist, an album or a podcast to the library, or removes it.
  /// For an album, use the `playlist_id` of the album.
  pub async fn save_playlist(&self, id: &PlaylistId, saved: bool) -> Result<()> {
    let endpoint = if saved {
      "like/like"
    } else {
      "like/removelike"
    };
    let body = json!({ "target": { "playlistId": id } });
    self.change(endpoint, body).await.map(drop)
  }

  /// Uses the tokens of a [`crate::model::LibraryState`] or of a history row.
  pub async fn send_feedback(&self, tokens: &[&str]) -> Result<()> {
    if tokens.is_empty() {
      return Ok(());
    }
    let body = json!({ "feedbackTokens": tokens });
    let answer = self.change("feedback", body).await?;
    let responses = answer
      .at("feedbackResponses")
      .and_then(Value::as_array)
      .ok_or(Error::Shape("feedback responses"))?;
    let processed = responses
      .iter()
      .filter(|response| response.at("isProcessed") == Some(&Value::Bool(true)))
      .count();
    if processed < tokens.len() {
      // The server gives the same answer to a guest.
      return Err(self.or_signed_out(Error::Rejected).await);
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::{Mock, Reply, fixture};

  #[tokio::test]
  async fn each_rating_has_its_endpoint_and_the_video_as_target() {
    let mock = Mock::with(|_| Reply::json(&json!({}))).await;
    let client = mock.signed_in();
    let id = VideoId::new("vidA").unwrap();
    for status in [
      LikeStatus::Liked,
      LikeStatus::Disliked,
      LikeStatus::Indifferent,
    ] {
      client.rate_song(&id, status).await.unwrap();
    }
    let requests = mock.requests();
    let paths: Vec<_> = requests.iter().map(|r| r.path.as_str()).collect();
    assert_eq!(
      paths,
      [
        "/youtubei/v1/like/like?prettyPrint=false",
        "/youtubei/v1/like/dislike?prettyPrint=false",
        "/youtubei/v1/like/removelike?prettyPrint=false"
      ]
    );
    for request in &requests {
      assert_eq!(request.json()["target"], json!({ "videoId": "vidA" }));
      assert!(request.header("authorization").is_some());
    }
  }

  #[tokio::test]
  async fn saving_a_playlist_likes_the_playlist() {
    let mock = Mock::with(|_| Reply::json(&json!({}))).await;
    let client = mock.signed_in();
    let id = PlaylistId::new("OLAK5uy_abc").unwrap();
    client.save_playlist(&id, true).await.unwrap();
    client.save_playlist(&id, false).await.unwrap();
    let requests = mock.requests();
    assert!(requests[0].path.contains("/like/like?"));
    assert!(requests[1].path.contains("/like/removelike?"));
    assert_eq!(
      requests[1].json()["target"],
      json!({ "playlistId": "OLAK5uy_abc" })
    );
  }

  #[tokio::test]
  async fn feedback_succeeds_only_when_each_token_was_processed() {
    let answer = |states: &[bool]| {
      let responses: Vec<_> = states.iter().map(|s| json!({ "isProcessed": s })).collect();
      Reply::json(&json!({ "feedbackResponses": responses }))
    };
    let menu = Reply::json(&fixture("doc_account_menu"));
    let mock = Mock::start([
      answer(&[true, true]),
      answer(&[true, false]),
      menu.clone(),
      answer(&[true]),
      menu,
      Reply::json(&json!({})),
    ])
    .await;
    let client = mock.signed_in();
    client.send_feedback(&["a", "b"]).await.unwrap();
    assert_eq!(
      mock.requests()[0].json()["feedbackTokens"],
      json!(["a", "b"])
    );
    for _ in 0..2 {
      let result = client.send_feedback(&["a", "b"]).await;
      assert!(matches!(result, Err(Error::Rejected)));
    }
    let result = client.send_feedback(&["a"]).await;
    assert!(matches!(result, Err(Error::Shape(_))));
  }

  #[tokio::test]
  async fn no_token_and_no_session_send_nothing() {
    let mock = Mock::start([]).await;
    mock.signed_in().send_feedback(&[]).await.unwrap();
    let guest = mock.guest();
    let id = VideoId::new("vidA").unwrap();
    for result in [
      guest.send_feedback(&["a"]).await,
      guest.rate_song(&id, LikeStatus::Liked).await,
    ] {
      assert!(matches!(result, Err(Error::SignInRequired)));
    }
    assert!(mock.requests().is_empty());
  }
}
