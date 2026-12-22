use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::WatchTarget;
use crate::clients::ANDROID_MUSIC;
use crate::ids::VideoId;
use crate::json::Nav;
use crate::transport::Call;
use crate::{Error, Result, YtMusic};

/// One line of the lyrics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct LyricLine {
  /// `None` in lyrics without times.
  pub start: Option<Duration>,
  /// The end of the line. It can be `None` also when `start` is known.
  pub end: Option<Duration>,
  /// The words. An empty line is a break between two verses.
  pub text: String,
}

/// The lyrics of a song.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Lyrics {
  /// The lines in the order of the song.
  pub lines: Vec<LyricLine>,
  /// The provider, for example "Source: LyricFind".
  pub source: Option<String>,
}

impl Lyrics {
  /// True when each line has a start time.
  pub fn is_synced(&self) -> bool {
    !self.lines.is_empty() && self.lines.iter().all(|line| line.start.is_some())
  }

  /// The index of the line at a playback position. `None` before the first line
  /// and for lyrics without times.
  pub fn line_at(&self, position: Duration) -> Option<usize> {
    self
      .lines
      .partition_point(|line| line.start.is_some_and(|start| start <= position))
      .checked_sub(1)
  }
}

fn timed_line(row: &Value) -> Option<LyricLine> {
  let time = |name: &str| {
    let millis = row.at("cueRange")?.str_at(name)?.parse().ok()?;
    Some(Duration::from_millis(millis))
  };
  Some(LyricLine {
    start: Some(time("startTimeMilliseconds")?),
    end: time("endTimeMilliseconds"),
    text: row.str_at("lyricLine")?.to_owned(),
  })
}

/// Reads the answer of the Android app. It is `None` without a line that has a time.
fn timed_lyrics(answer: &Value) -> Option<Lyrics> {
  let data = answer.at(
    "contents.elementRenderer.newElement.type.componentType.model.timedLyricsModel.lyricsData",
  )?;
  let lines: Vec<LyricLine> = data
    .list_at("timedLyricsData")
    .iter()
    .filter_map(timed_line)
    .collect();
  (!lines.is_empty()).then(|| Lyrics {
    lines,
    source: data.str_at("sourceMessage").map(str::to_owned),
  })
}

/// Reads the answer of the web client.
fn plain_lyrics(answer: &Value) -> Result<Option<Lyrics>> {
  if answer.at("contents.messageRenderer").is_some() {
    return Ok(None);
  }
  let shelf = answer
    .list_at("contents.sectionListRenderer.contents")
    .iter()
    .find_map(|section| section.at("musicDescriptionShelfRenderer"))
    .ok_or(Error::Shape("a lyrics page without a text"))?;
  let text = shelf.text_at("description").unwrap_or_default();
  let lines: Vec<LyricLine> = text
    .trim()
    .lines()
    .map(|line| LyricLine {
      start: None,
      end: None,
      text: line.to_owned(),
    })
    .collect();
  Ok((!lines.is_empty()).then(|| Lyrics {
    lines,
    source: shelf.text_at("footer"),
  }))
}

impl YtMusic {
  /// The lyrics of a song, with times when the service has them.
  pub async fn lyrics(&self, id: &VideoId) -> Result<Option<Lyrics>> {
    let target = WatchTarget {
      video_id: Some(id.clone()),
      ..WatchTarget::default()
    };
    match self.watch(&target).await?.lyrics_id {
      Some(lyrics_id) => self.lyrics_page(&lyrics_id).await,
      None => Ok(None),
    }
  }

  /// The lyrics behind [`crate::WatchQueue::lyrics_id`].
  pub async fn lyrics_page(&self, lyrics_id: &str) -> Result<Option<Lyrics>> {
    let read = || Call::read("browse", json!({ "browseId": lyrics_id }));
    match self.send(read().by_client(&ANDROID_MUSIC)).await {
      Ok(answer) => {
        if let Some(lyrics) = timed_lyrics(&answer) {
          return Ok(Some(lyrics));
        }
      }
      Err(error @ Error::RateLimited { .. }) if !self.is_signed_in() => return Err(error),
      Err(error) => log::debug!("no lyrics with times ({error})"),
    }
    plain_lyrics(&self.send(read()).await?)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::{Mock, Reply, fixture};

  const TIMED_ROWS: &str = "/contents/elementRenderer/newElement/type/componentType/model/timedLyricsModel/lyricsData/timedLyricsData";

  /// The answer of the app with each row changed.
  fn timed(change: impl Fn(usize, &mut Value)) -> Value {
    let mut answer = fixture("lyrics_timed");
    let rows = answer
      .pointer_mut(TIMED_ROWS)
      .and_then(Value::as_array_mut)
      .unwrap();
    for (index, row) in rows.iter_mut().enumerate() {
      change(index, row);
    }
    answer
  }

  fn texts(lyrics: &Lyrics) -> Vec<&str> {
    lyrics.lines.iter().map(|line| line.text.as_str()).collect()
  }

  #[tokio::test]
  async fn lines_with_times_come_from_the_app_and_without_the_session() {
    let mock = Mock::start([Reply::json(&timed(|index, row| {
      if index == 0 {
        row["lyricLine"] = json!("♪");
      }
    }))])
    .await;
    let lyrics = mock.signed_in().lyrics_page("MPLYt_a").await.unwrap();
    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].path.starts_with("/youtubei/v1/browse?"));
    assert_eq!(requests[0].header("authorization"), None);
    assert_eq!(requests[0].header("cookie"), Some("SOCS=CAI"));
    let body = requests[0].json();
    assert_eq!(body.str_at("browseId"), Some("MPLYt_a"));
    assert_eq!(
      body.str_at("context.client.clientName"),
      Some("ANDROID_MUSIC")
    );

    let lyrics = lyrics.unwrap();
    assert!(lyrics.is_synced());
    assert_eq!(texts(&lyrics), ["♪", "Text 2", "Text 3", "Text 4"]);
    assert_eq!(lyrics.lines[1].start, Some(Duration::from_secs(22)));
    assert_eq!(lyrics.lines[1].end, Some(Duration::from_millis(28750)));
    assert_eq!(lyrics.source.as_deref(), Some("Text 5"));
  }

  #[tokio::test]
  async fn a_line_without_a_text_or_a_time_between_good_lines_is_skipped() {
    let answer = timed(|index, row| match index {
      1 => *row = json!({ "lyricLine": "no time" }),
      2 => row["lyricLine"] = json!(null),
      _ => {}
    });
    let mock = Mock::start([Reply::json(&answer)]).await;
    let lyrics = mock.guest().lyrics_page("MPLYt_a").await.unwrap().unwrap();
    assert_eq!(texts(&lyrics), ["Text 1", "Text 4"]);
    assert!(lyrics.is_synced());
  }

  #[tokio::test]
  async fn the_web_page_gives_the_text_when_the_app_has_no_times_or_fails() {
    let no_times = timed(|_, row| {
      row.as_object_mut().unwrap().remove("cueRange");
    });
    let failures = [Reply::new(400, "{}"), Reply::new(403, "{}")];
    for first in [Reply::json(&no_times)].into_iter().chain(failures) {
      let mock = Mock::start([first, Reply::json(&fixture("lyrics_plain"))]).await;
      let lyrics = mock.guest().lyrics_page("MPLYt_a").await.unwrap().unwrap();
      let requests = mock.requests();
      assert_eq!(requests.len(), 2);
      let body = requests[1].json();
      assert_eq!(body.str_at("browseId"), Some("MPLYt_a"));
      assert_eq!(body.str_at("context.client.clientName"), Some("WEB_REMIX"));
      assert_eq!(texts(&lyrics), ["Text 1", "Text 2", "", "Text 3"]);
      assert_eq!(lyrics.source.as_deref(), Some("Source: Text 4"));
      assert!(!lyrics.is_synced());
      assert_eq!(lyrics.line_at(Duration::from_secs(60)), None);
    }
  }

  #[tokio::test]
  async fn a_rate_limit_of_the_app_request_ends_the_call() {
    let mock = Mock::start([Reply::new(429, "")]).await;
    let result = mock.guest().lyrics_page("MPLYt_a").await;
    assert!(matches!(result, Err(Error::RateLimited { .. })));
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn a_blocked_guest_leaves_the_account_the_lyrics_without_times() {
    let mock = Mock::start([
      Reply::new(429, ""),
      Reply::json(&fixture("lyrics_plain")),
      Reply::json(&fixture("lyrics_plain")),
    ])
    .await;
    let client = mock.signed_in();
    for _ in 0..2 {
      let lyrics = client.lyrics_page("MPLYt_a").await.unwrap().unwrap();
      assert!(!lyrics.is_synced());
    }
    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].header("authorization"), None);
    assert!(requests[1].header("authorization").is_some());
  }

  #[tokio::test]
  async fn a_message_page_means_no_lyrics_and_an_unknown_page_is_an_error() {
    let none = fixture("lyrics_none");
    let answers = [&none, &none, &json!({}), &json!({})].map(Reply::json);
    let mock = Mock::start(answers).await;
    let client = mock.guest();
    assert_eq!(client.lyrics_page("MPLYt_a").await.unwrap(), None);
    let result = client.lyrics_page("MPLYt_a").await;
    assert!(matches!(result, Err(Error::Shape(_))));
  }

  #[tokio::test]
  async fn the_lyrics_of_a_song_are_found_through_its_watch_page() {
    let answers = [fixture("next_radio"), fixture("lyrics_timed")];
    let mock = Mock::start(answers.iter().map(Reply::json)).await;
    let id = VideoId::new("video-00001").unwrap();
    let lyrics = mock.guest().lyrics(&id).await.unwrap().unwrap();
    assert_eq!(lyrics.lines.len(), 4);
    let requests = mock.requests();
    assert!(requests[0].path.starts_with("/youtubei/v1/next?"));
    let body = requests[0].json();
    assert_eq!(body.str_at("videoId"), Some("video-00001"));
    assert_eq!(body.at("playlistId"), None);
    let body = requests[1].json();
    assert_eq!(body.str_at("browseId"), Some("MPLYt_item-000001"));
  }

  #[tokio::test]
  async fn a_song_without_a_lyrics_page_needs_no_second_call() {
    let mut answer = fixture("next_radio");
    let tabs = answer
      .pointer_mut("/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs")
      .unwrap();
    tabs[1] = json!({ "tabRenderer": { "title": "Lyrics", "unselectable": true } });
    let mock = Mock::start([Reply::json(&answer)]).await;
    let id = VideoId::new("video-00001").unwrap();
    assert_eq!(mock.guest().lyrics(&id).await.unwrap(), None);
    assert_eq!(mock.requests().len(), 1);
  }

  #[test]
  fn a_position_belongs_to_the_last_line_that_started() {
    let line = |millis| LyricLine {
      start: Some(Duration::from_millis(millis)),
      end: Some(Duration::from_millis(millis + 500)),
      text: String::new(),
    };
    let lyrics = Lyrics {
      lines: [1000, 2000, 4000].map(line).to_vec(),
      source: None,
    };
    let at = |millis| lyrics.line_at(Duration::from_millis(millis));
    assert_eq!(at(999), None);
    assert_eq!(at(1000), Some(0));
    assert_eq!(at(1999), Some(0));
    assert_eq!(at(3999), Some(1));
    assert_eq!(at(60_000), Some(2));
    assert_eq!(Lyrics::default().line_at(Duration::ZERO), None);
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_lyrics_of_a_song_have_lines_and_a_source() {
    let id = VideoId::new("dQw4w9WgXcQ").unwrap();
    let lyrics = YtMusic::new().unwrap().lyrics(&id).await.unwrap().unwrap();
    assert!(lyrics.lines.len() > 10 && lyrics.source.is_some());
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_lyrics_page_has_times() {
    let client = YtMusic::new().unwrap();
    let target = WatchTarget {
      video_id: Some(VideoId::new("ZVgHPSyEIqk").unwrap()),
      ..WatchTarget::default()
    };
    let page = client.watch(&target).await.unwrap().lyrics_id.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let lyrics = client.lyrics_page(&page).await.unwrap().unwrap();
    assert!(lyrics.is_synced() && lyrics.lines.len() > 10);
    assert!(lyrics.lines.is_sorted_by_key(|line| line.start));
  }
}
