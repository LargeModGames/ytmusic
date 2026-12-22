use serde_json::json;

use super::library::{is_empty_notice, sections, selected_tab};
use crate::json::Nav;
use crate::model::Track;
use crate::parse::{episode, responsive_track};
use crate::transport::Call;
use crate::{Error, Result, YtMusic};

/// The plays of one period, for example "Today".
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct HistoryGroup {
  /// The name of the period.
  pub title: String,
  /// The songs, videos and podcast episodes, newest first.
  pub tracks: Vec<Track>,
}

impl YtMusic {
  /// The listening history, newest first. Remove a row with its `history_token`
  /// and [`YtMusic::send_feedback`].
  pub async fn history(&self) -> Result<Vec<HistoryGroup>> {
    let body = json!({ "browseId": "FEmusic_history" });
    let answer = self.send(Call::account("browse", body)).await?;
    let list = selected_tab(&answer)?;
    let groups: Vec<HistoryGroup> = sections(list)
      .filter_map(|section| section.at("musicShelfRenderer"))
      .map(|shelf| HistoryGroup {
        title: shelf.text_at("title").unwrap_or_default(),
        tracks: shelf
          .list_at("contents")
          .iter()
          .filter_map(|row| match row.at("musicMultiRowListItemRenderer") {
            Some(row) => episode(row),
            None => responsive_track(row.at("musicResponsiveListItemRenderer")?),
          })
          .collect(),
      })
      .filter(|group| !group.tracks.is_empty())
      .collect();
    if groups.is_empty() && !sections(list).any(is_empty_notice) {
      return Err(Error::Shape("history"));
    }
    Ok(groups)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::{Mock, Reply, fixture};

  #[tokio::test]
  async fn the_history_has_titled_groups_and_a_token_for_each_play() {
    let mock = Mock::start([Reply::json(&fixture("doc_history"))]).await;
    let groups = mock.signed_in().history().await.unwrap();
    let titles: Vec<_> = groups.iter().map(|g| g.title.as_str()).collect();
    assert_eq!(titles, ["Today", "Yesterday"]);
    let tokens: Vec<_> = groups
      .iter()
      .flat_map(|g| &g.tracks)
      .map(|t| t.history_token.as_deref().unwrap())
      .collect();
    assert_eq!(tokens, ["history-1", "history-2", "history-3"]);
    let body = mock.requests()[0].json();
    assert_eq!(body.str_at("browseId"), Some("FEmusic_history"));
  }

  #[tokio::test]
  async fn history_keeps_podcast_episodes_and_their_removal_tokens() {
    let mut answer = fixture("doc_history");
    let row = &mut answer["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]
      ["content"]["sectionListRenderer"]["contents"][0]["musicShelfRenderer"]["contents"][0];
    let menu = row["musicResponsiveListItemRenderer"]["menu"].take();
    *row = json!({ "musicMultiRowListItemRenderer": {
      "title": { "runs": [{ "text": "Episode one" }] },
      "onTap": { "watchEndpoint": { "videoId": "video-00001" } },
      "menu": menu,
    }});
    let mock = Mock::start([Reply::json(&answer)]).await;
    let groups = mock.signed_in().history().await.unwrap();
    let first = &groups[0].tracks[0];
    assert_eq!(first.title, "Episode one");
    assert_eq!(first.kind, crate::model::TrackKind::Episode);
    assert_eq!(first.history_token.as_deref(), Some("history-1"));
  }

  #[tokio::test]
  async fn an_unknown_history_page_is_an_error_and_an_empty_one_is_not() {
    let page = |section| {
      let list = json!({ "sectionListRenderer": { "contents": [section] } });
      let tab = json!({ "tabRenderer": { "content": list } });
      Reply::json(
        &json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [tab] } } }),
      )
    };
    let text = json!({ "runs": [{ "text": "Nothing played yet" }] });
    let mock = Mock::start([
      page(json!({ "messageRenderer": { "text": text } })),
      page(json!({ "newShelfRenderer": {} })),
      Reply::json(&json!({})),
    ])
    .await;
    let client = mock.signed_in();
    assert!(client.history().await.unwrap().is_empty());
    assert!(matches!(client.history().await, Err(Error::Shape(_))));
    assert!(matches!(client.history().await, Err(Error::Shape(_))));
    let guest = mock.guest().history().await;
    assert!(matches!(guest, Err(Error::SignInRequired)));
  }
}
