use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ids::{PlaylistId, VideoId};
use crate::json::Nav;
use crate::model::{Continuation, Page, Shelf, Track};
use crate::parse::{continuation, page_type, panel_track, section_list, shelf};
use crate::transport::{Access, Call};
use crate::{Error, Result, YtMusic};

const RADIO_PARAMS: &str = "wAEB";
const IDS_PER_CALL: usize = 50;

/// What a play or radio button starts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchTarget {
  /// The song to start with.
  pub video_id: Option<VideoId>,
  /// The playlist, album or radio to play.
  pub playlist_id: Option<PlaylistId>,
  /// A code of the server for the kind of the queue. Keep it unchanged.
  pub params: Option<String>,
}

/// A variant of a radio, for example "Deep cuts".
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RadioChip {
  /// The name to show.
  pub title: String,
  /// Load this variant with [`YtMusic::watch`].
  pub target: WatchTarget,
  /// True for the variant of the current queue.
  pub selected: bool,
}

/// The "up next" list.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct WatchQueue {
  /// The first track is the seed when the target names a video.
  pub tracks: Page<Track>,
  /// The list that fills the queue.
  pub playlist_id: Option<PlaylistId>,
  /// True for a radio that has no end.
  pub infinite: bool,
  /// The variants of a radio. Empty for other queues.
  pub chips: Vec<RadioChip>,
  /// The page id for [`YtMusic::lyrics_page`]. `None` when the song has no lyrics.
  pub lyrics_id: Option<String>,
  /// The page id for [`YtMusic::related_page`].
  pub related_id: Option<String>,
}

impl WatchTarget {
  /// An endless radio from one song.
  pub fn song_radio(video: &VideoId) -> Self {
    Self {
      video_id: Some(video.clone()),
      ..Self::radio("RDAMVM", video.as_str())
    }
  }

  /// An endless radio from a playlist or from the audio playlist of an album.
  pub fn playlist_radio(playlist: &PlaylistId) -> Self {
    Self::radio("RDAMPL", playlist.as_str())
  }

  fn radio(prefix: &str, seed: &str) -> Self {
    Self {
      video_id: None,
      playlist_id: PlaylistId::new(format!("{prefix}{seed}")).ok(),
      params: Some(RADIO_PARAMS.to_owned()),
    }
  }

  fn body(&self) -> Value {
    let mut body = json!({
      "isAudioOnly": true,
      "enablePersistentPlaylistPanel": true,
      "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
    });
    if let Some(video) = &self.video_id {
      body["videoId"] = json!(video);
    }
    if let Some(playlist) = &self.playlist_id {
      body["playlistId"] = json!(playlist);
    }
    if let Some(params) = &self.params {
      body["params"] = json!(params);
    }
    body
  }

  /// True for a mix that the server makes from the listening of one account.
  fn is_personal(&self) -> bool {
    self.playlist_id.as_ref().is_some_and(|id| {
      ["RDTMAK5uy_", "RDMM"]
        .iter()
        .any(|prefix| id.as_str().starts_with(prefix))
    })
  }
}

fn track_page(panel: &Value) -> Page<Track> {
  let rows = panel.list_at("contents");
  Page {
    items: rows.iter().filter_map(panel_track).collect(),
    next: continuation(panel, rows),
  }
}

fn radio_chip(chip: &Value) -> Option<RadioChip> {
  let chip = chip.at("chipCloudChipRenderer")?;
  let watch =
    chip.at("navigationEndpoint.queueUpdateCommand.fetchContentsCommand.watchEndpoint")?;
  Some(RadioChip {
    title: chip.text_at("text")?,
    target: WatchTarget {
      video_id: watch.str_at("videoId").and_then(|id| VideoId::new(id).ok()),
      playlist_id: Some(PlaylistId::new(watch.str_at("playlistId")?).ok()?),
      params: watch.str_at("params").map(str::to_owned),
    },
    selected: chip.at("isSelected").and_then(Value::as_bool) == Some(true),
  })
}

/// The page id behind the tab of a page type. A tab without a page cannot be selected.
fn tab_page(tabs: &[Value], kind: &str) -> Option<String> {
  tabs
    .iter()
    .filter_map(|tab| tab.at("tabRenderer"))
    .filter(|tab| tab.at("unselectable").and_then(Value::as_bool) != Some(true))
    .filter_map(|tab| tab.at("endpoint"))
    .find(|endpoint| page_type(endpoint) == Some(kind))?
    .str_at("browseEndpoint.browseId")
    .map(str::to_owned)
}

impl YtMusic {
  /// Loads the queue behind a play or radio button.
  pub async fn watch(&self, target: &WatchTarget) -> Result<WatchQueue> {
    let answer = self.send(Call::read("next", target.body())).await?;
    let tabs = answer.list_at(
      "contents.singleColumnMusicWatchNextResultsRenderer.tabbedRenderer.watchNextTabbedResultsRenderer.tabs",
    );
    let queue = tabs
      .iter()
      .find_map(|tab| tab.at("tabRenderer.content.musicQueueRenderer"))
      .ok_or(Error::Shape("a watch page without a queue"))?;
    let Some(content) = queue.at("content") else {
      return Err(if target.is_personal() && !self.is_signed_in() {
        Error::SignInRequired
      } else {
        Error::NotFound
      });
    };
    let panel = content
      .at("playlistPanelRenderer")
      .ok_or(Error::Shape("a queue without a list"))?;
    Ok(WatchQueue {
      tracks: track_page(panel),
      playlist_id: panel
        .str_at("playlistId")
        .and_then(|id| PlaylistId::new(id).ok()),
      infinite: panel.at("isInfinite").and_then(Value::as_bool) == Some(true),
      chips: queue
        .list_at("subHeaderChipCloud.chipCloudRenderer.chips")
        .iter()
        .filter_map(radio_chip)
        .collect(),
      lyrics_id: tab_page(tabs, "TRACK_LYRICS"),
      related_id: tab_page(tabs, "TRACK_RELATED"),
    })
  }

  /// The next page of a queue. The server ties it to [`YtMusic::visitor_id`]: a client
  /// with another visitor gets the first tracks again.
  pub async fn watch_next(&self, next: &Continuation) -> Result<Page<Track>> {
    let answer = self
      .send_continuation("next", next.as_str(), Access::Optional)
      .await?;
    answer
      .at("continuationContents.playlistPanelContinuation")
      .map(track_page)
      .ok_or(Error::Shape("a next queue page without a list"))
  }

  /// Full rows for a list of ids, in the same order. Unknown ids are left out,
  /// and each one costs a few more calls.
  pub async fn tracks(&self, ids: &[VideoId]) -> Result<Vec<Track>> {
    let mut tracks = Vec::with_capacity(ids.len());
    let mut waiting: Vec<&[VideoId]> = ids.chunks(IDS_PER_CALL).rev().collect();
    while let Some(ids) = waiting.pop() {
      let call = Call::read("music/get_queue", json!({ "videoIds": ids }));
      match self.send(call).await {
        Ok(answer) => {
          let rows = answer
            .at("queueDatas")
            .and_then(Value::as_array)
            .ok_or(Error::Shape("a track list without rows"))?;
          let found: Vec<_> = rows
            .iter()
            .filter_map(|row| panel_track(row.at("content")?))
            .collect();
          if found
            .iter()
            .filter_map(|track| track.video_id.as_ref())
            .eq(ids)
          {
            tracks.extend(found);
          } else {
            // A missing, repeated or reordered row must not shift the rest of the queue.
            let by_id: std::collections::HashMap<_, _> = found
              .iter()
              .filter_map(|track| Some((track.video_id.as_ref()?, track)))
              .collect();
            tracks.extend(ids.iter().filter_map(|id| by_id.get(id).copied()).cloned());
          }
        }
        // One unknown id fails the whole call, so the halves are asked again.
        Err(Error::NotFound) if ids.len() > 1 => {
          let (first, second) = ids.split_at(ids.len() / 2);
          waiting.extend([second, first]);
        }
        Err(Error::NotFound) => {}
        Err(error) => return Err(error),
      }
    }
    Ok(tracks)
  }

  /// Similar songs, playlists and artists for a song.
  pub async fn related_page(&self, related_id: &str) -> Result<Vec<Shelf>> {
    let call = Call::read("browse", json!({ "browseId": related_id }));
    let answer = self.send(call).await?;
    if answer.at("contents.messageRenderer").is_some() {
      return Err(Error::NotFound);
    }
    let sections = section_list(&answer).ok_or(Error::Shape("a related page without sections"))?;
    Ok(
      sections
        .list_at("contents")
        .iter()
        .filter_map(shelf)
        .collect(),
    )
  }
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;
  use crate::model::{Item, TrackKind};
  use crate::testing::{Mock, Reply, Request, fixture};

  const TABS: &str = "/contents/singleColumnMusicWatchNextResultsRenderer/tabbedRenderer/watchNextTabbedResultsRenderer/tabs";
  const ROWS: &str =
    "/0/tabRenderer/content/musicQueueRenderer/content/playlistPanelRenderer/contents";

  fn video(id: &str) -> VideoId {
    VideoId::new(id).unwrap()
  }

  fn playlist(id: &str) -> WatchTarget {
    WatchTarget {
      playlist_id: Some(PlaylistId::new(id).unwrap()),
      ..WatchTarget::default()
    }
  }

  fn assert_anonymous(request: &Request, endpoint: &str) {
    let path = format!("/youtubei/v1/{endpoint}?");
    assert!(request.path.starts_with(&path), "{}", request.path);
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("cookie"), Some("SOCS=CAI"));
  }

  fn titles(tracks: &[Track]) -> Vec<&str> {
    tracks.iter().map(|track| track.title.as_str()).collect()
  }

  #[tokio::test]
  async fn a_song_radio_starts_with_the_seed_and_has_chips_and_pages() {
    let mock = Mock::start([Reply::json(&fixture("next_radio"))]).await;
    let target = WatchTarget::song_radio(&video("video-00001"));
    let queue = mock.guest().watch(&target).await.unwrap();

    let request = &mock.requests()[0];
    assert_anonymous(request, "next");
    let mut body = request.json();
    body.as_object_mut().unwrap().remove("context");
    assert_eq!(
      body,
      json!({
        "videoId": "video-00001",
        "playlistId": "RDAMVMvideo-00001",
        "params": "wAEB",
        "isAudioOnly": true,
        "enablePersistentPlaylistPanel": true,
        "tunerSettingValue": "AUTOMIX_SETTING_NORMAL",
      })
    );

    assert_eq!(queue.tracks.items.len(), 2);
    let seed = &queue.tracks.items[0];
    assert_eq!(seed.video_id, Some(video("video-00001")));
    assert_eq!(seed.title, "Text 1");
    assert_eq!(seed.artists[0].name, "Text 2");
    assert_eq!(seed.album.as_ref().unwrap().title, "Text 3");
    assert_eq!(seed.duration, Some(Duration::from_secs(300)));
    assert_eq!(seed.kind, TrackKind::Song);
    assert!(seed.available);
    assert_eq!(
      queue.tracks.next.as_ref().unwrap().as_str(),
      "continuation-5"
    );
    assert_eq!(queue.playlist_id.unwrap().as_str(), "RDAMVMvideo-00001");
    assert!(queue.infinite);
    let [all, popular] = &queue.chips[..] else {
      panic!("{:?}", queue.chips)
    };
    assert_eq!((all.title.as_str(), all.selected), ("All", true));
    assert_eq!(
      (popular.title.as_str(), popular.selected),
      ("Popular", false)
    );
    assert_eq!(
      popular.target,
      WatchTarget {
        params: Some("params-8".to_owned()),
        ..playlist("RDATlist-00000001")
      }
    );
    assert_eq!(queue.lyrics_id.as_deref(), Some("MPLYt_item-000001"));
    assert_eq!(queue.related_id.as_deref(), Some("MPTRt_item-000001"));
  }

  #[tokio::test]
  async fn a_playlist_radio_sends_no_video() {
    let mock = Mock::start([Reply::json(&fixture("next_radio"))]).await;
    let target = WatchTarget::playlist_radio(&PlaylistId::new("OLAK5uy_a").unwrap());
    mock.guest().watch(&target).await.unwrap();
    let body = mock.requests()[0].json();
    assert_eq!(body.str_at("playlistId"), Some("RDAMPLOLAK5uy_a"));
    assert_eq!(body.str_at("params"), Some("wAEB"));
    assert_eq!(body.at("videoId"), None);
  }

  #[tokio::test]
  async fn a_bad_or_unknown_row_is_skipped_and_a_wrapper_gives_its_main_version() {
    let mut answer = fixture("next_radio");
    let rows = answer
      .pointer_mut(&format!("{TABS}{ROWS}"))
      .and_then(Value::as_array_mut)
      .unwrap();
    let last = rows.pop().unwrap();
    rows.push(json!({ "playlistPanelVideoRenderer": { "title": {} } }));
    rows.push(json!({ "automixPreviewVideoRenderer": { "content": {} } }));
    rows.push(json!({ "playlistPanelVideoWrapperRenderer": {
      "primaryRenderer": last,
      "counterpart": [{ "counterpartRenderer": rows[0] }],
    } }));
    let mock = Mock::start([Reply::json(&answer)]).await;
    let queue = mock.guest().watch(&playlist("PLa")).await.unwrap();
    assert_eq!(titles(&queue.tracks.items), ["Text 1", "Text 8"]);
  }

  #[tokio::test]
  async fn the_tabs_are_found_in_any_order_and_a_locked_one_has_no_page() {
    let mut answer = fixture("next_radio");
    let tabs = answer
      .pointer_mut(TABS)
      .and_then(Value::as_array_mut)
      .unwrap();
    tabs[1]["tabRenderer"]["unselectable"] = json!(true);
    tabs.reverse();
    let mock = Mock::start([Reply::json(&answer)]).await;
    let queue = mock.guest().watch(&playlist("PLa")).await.unwrap();
    assert_eq!(queue.tracks.items.len(), 2);
    assert_eq!(queue.lyrics_id, None);
    assert_eq!(queue.related_id.as_deref(), Some("MPTRt_item-000001"));
  }

  #[tokio::test]
  async fn an_empty_queue_asks_for_a_sign_in_only_for_a_personal_mix() {
    let mock = Mock::with(|_| Reply::json(&fixture("next_none"))).await;
    let guest = mock.guest();
    for mix in ["RDTMAK5uy_a", "RDMM"] {
      let result = guest.watch(&playlist(mix)).await;
      assert!(matches!(result, Err(Error::SignInRequired)), "{mix}");
    }
    let result = guest.watch(&playlist("PLa")).await;
    assert!(matches!(result, Err(Error::NotFound)));
    let result = mock.signed_in().watch(&playlist("RDMM")).await;
    assert!(matches!(result, Err(Error::NotFound)));
  }

  #[tokio::test]
  async fn a_page_without_a_queue_or_a_list_is_an_unknown_answer() {
    let mut no_list = fixture("next_none");
    no_list.pointer_mut(TABS).unwrap()[0]["tabRenderer"]["content"]["musicQueueRenderer"]["content"] =
      json!({ "newRenderer": {} });
    let mock = Mock::start([Reply::json(&json!({})), Reply::json(&no_list)]).await;
    let client = mock.guest();
    for _ in 0..2 {
      let result = client.watch(&playlist("PLa")).await;
      assert!(matches!(result, Err(Error::Shape(_))), "{result:?}");
    }
  }

  #[tokio::test]
  async fn the_next_page_is_read_with_its_token_only() {
    let answers = [fixture("next_radio_cont"), json!({ "contents": {} })];
    let mock = Mock::start(answers.iter().map(Reply::json)).await;
    let client = mock.guest();
    let token = Continuation::from_token("continuation%3D");
    let page = client.watch_next(&token).await.unwrap();
    let request = &mock.requests()[0];
    assert_anonymous(request, "next");
    let body = request.json();
    assert_eq!(body.str_at("continuation"), Some("continuation%3D"));
    assert_eq!(body.as_object().unwrap().len(), 2);
    assert_eq!(titles(&page.items), ["Text 1", "Text 8"]);
    assert_eq!(page.next.unwrap().as_str(), "continuation-5");
    let result = client.watch_next(&token).await;
    assert!(matches!(result, Err(Error::Shape(_))));
  }

  /// Answers like the service: a row for each id, or 404 when one id is unknown.
  fn queue_of(request: &Request) -> Reply {
    let body = request.json();
    let ids = body.list_at("videoIds");
    if ids.contains(&json!("unknown")) {
      return Reply::new(404, r#"{"error":{"status":"NOT_FOUND"}}"#);
    }
    let rows: Vec<Value> = ids
      .iter()
      .map(|id| {
        json!({ "content": { "playlistPanelVideoRenderer": {
          "videoId": id,
          "title": { "runs": [{ "text": id }] },
        } } })
      })
      .collect();
    Reply::json(&json!({ "queueDatas": rows }))
  }

  #[tokio::test]
  async fn track_lookups_match_ids_when_the_server_omits_duplicates_or_reorders_rows() {
    let mock = Mock::start([Reply::json(&fixture("get_queue"))]).await;
    let ids = ["video-00002", "missing", "video-00001", "video-00002"].map(video);
    let tracks = mock.guest().tracks(&ids).await.unwrap();
    assert_eq!(titles(&tracks), ["Text 7", "Text 1", "Text 7"]);
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn a_long_list_is_read_in_parts_and_keeps_its_order() {
    let mock = Mock::with(queue_of).await;
    let names: Vec<String> = (0..120).map(|n| format!("video-{}", n % 70)).collect();
    let ids: Vec<VideoId> = names.iter().map(|name| video(name)).collect();
    let tracks = mock.guest().tracks(&ids).await.unwrap();
    assert_eq!(titles(&tracks), names);
    let requests = mock.requests();
    assert_anonymous(&requests[0], "music/get_queue");
    let sizes: Vec<usize> = requests
      .iter()
      .map(|request| request.json().list_at("videoIds").len())
      .collect();
    assert_eq!(sizes, [50, 50, 20]);
  }

  #[tokio::test]
  async fn unknown_ids_are_left_out_of_a_list() {
    let mock = Mock::with(queue_of).await;
    let client = mock.guest();
    let ids = ["a", "b", "unknown", "c", "d", "unknown"].map(video);
    let tracks = client.tracks(&ids).await.unwrap();
    assert_eq!(titles(&tracks), ["a", "b", "c", "d"]);
    let sent = mock.requests().len();
    assert!(client.tracks(&[]).await.unwrap().is_empty());
    assert_eq!(mock.requests().len(), sent);
  }

  #[tokio::test]
  async fn a_music_video_row_has_views_and_no_album() {
    let mut answer = fixture("get_queue");
    answer["queueDatas"]
      .as_array_mut()
      .unwrap()
      .insert(1, json!({}));
    let mock = Mock::start([Reply::json(&answer)]).await;
    let ids = ["video-00001", "private", "video-00002"].map(video);
    let tracks = mock.guest().tracks(&ids).await.unwrap();
    assert_eq!(titles(&tracks), ["Text 1", "Text 7"]);
    assert_eq!(tracks[1].kind, TrackKind::Video);
    assert_eq!(tracks[1].plays.as_deref(), Some("1.8B views"));
    assert_eq!(tracks[1].album, None);
  }

  #[tokio::test]
  async fn a_list_stops_at_a_rate_limit_or_an_unknown_answer() {
    let mock = Mock::start([Reply::json(&json!({})), Reply::new(429, "")]).await;
    let client = mock.guest();
    let ids = vec![video("a"); 60];
    let result = client.tracks(&ids).await;
    assert!(matches!(result, Err(Error::Shape(_))));
    let result = client.tracks(&ids).await;
    assert!(matches!(result, Err(Error::RateLimited { .. })));
    assert_eq!(mock.requests().len(), 2);
  }

  #[tokio::test]
  async fn the_related_page_gives_its_titled_rows() {
    let mut answer = fixture("related");
    answer["contents"]["sectionListRenderer"]["contents"]
      .as_array_mut()
      .unwrap()
      .insert(1, json!({ "musicCarouselShelfRenderer": {} }));
    let mock = Mock::start([Reply::json(&answer)]).await;
    let shelves = mock.guest().related_page("MPTRt_a").await.unwrap();
    let request = &mock.requests()[0];
    assert_anonymous(request, "browse");
    assert_eq!(request.json().str_at("browseId"), Some("MPTRt_a"));
    let [songs, playlists] = &shelves[..] else {
      panic!("{shelves:?}")
    };
    assert_eq!(songs.title, "You might also like");
    assert!(matches!(&songs.items[..], [Item::Track(a), Item::Track(_)]
      if a.video_id == Some(video("video-00001")) && a.album.is_some() && a.like.is_none()));
    assert_eq!(playlists.title, "Recommended playlists");
    assert!(matches!(
      playlists.items[..],
      [Item::Playlist(_), Item::Playlist(_)]
    ));
  }

  #[tokio::test]
  async fn a_song_without_a_related_page_is_not_found() {
    let answers = [fixture("related_none"), json!({})];
    let mock = Mock::start(answers.iter().map(Reply::json)).await;
    let client = mock.guest();
    let result = client.related_page("MPTRt_a").await;
    assert!(matches!(result, Err(Error::NotFound)));
    let result = client.related_page("MPTRt_a").await;
    assert!(matches!(result, Err(Error::Shape(_))));
  }

  const LIVE_SONG: &str = "ZVgHPSyEIqk";

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_watch_gives_a_radio() {
    let target = WatchTarget::song_radio(&video(LIVE_SONG));
    let queue = YtMusic::new().unwrap().watch(&target).await.unwrap();
    assert!(queue.infinite && queue.tracks.items.len() > 20);
    assert_eq!(queue.tracks.items[0].video_id, Some(video(LIVE_SONG)));
    assert!(queue.tracks.items.iter().all(|t| !t.artists.is_empty()));
    assert!(queue.lyrics_id.is_some() && queue.related_id.is_some());
    assert!(queue.chips.iter().any(|chip| chip.selected) && queue.chips.len() > 2);
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_watch_next_continues_a_radio() {
    let client = YtMusic::new().unwrap();
    let target = WatchTarget::song_radio(&video(LIVE_SONG));
    let first = client.watch(&target).await.unwrap().tracks;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let second = client.watch_next(&first.next.unwrap()).await.unwrap();
    assert!(second.items.len() > 20 && second.next.is_some());
    assert_ne!(first.items[1].video_id, second.items[0].video_id);
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_tracks_keep_the_order_of_the_ids() {
    let ids = ["dQw4w9WgXcQ", LIVE_SONG, "dQw4w9WgXcQ"].map(video);
    let tracks = YtMusic::new().unwrap().tracks(&ids).await.unwrap();
    let found: Vec<VideoId> = tracks.iter().filter_map(|t| t.video_id.clone()).collect();
    assert_eq!(found, ids);
    assert!(tracks[0].album.is_none() && tracks[1].album.is_some());
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_related_page_gives_rows() {
    let client = YtMusic::new().unwrap();
    let target = WatchTarget::song_radio(&video(LIVE_SONG));
    let related = client.watch(&target).await.unwrap().related_id.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let shelves = client.related_page(&related).await.unwrap();
    assert!(shelves.len() > 2);
    assert!(shelves.iter().all(|shelf| !shelf.title.is_empty()));
  }
}
