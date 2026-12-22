use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::json::Nav;
use crate::model::{ArtistRef, Continuation, Item, Page, Shelf, TrackKind};
use crate::parse::{continuation, items, responsive_item, shelf};
use crate::transport::{Access, Call};
use crate::{Error, Result, YtMusic};

const ENDPOINT: &str = "search";
const LIBRARY_PARAMS: &str = "agIYBA%3D%3D";

/// One kind of search result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SearchFilter {
  /// Album versions of songs, without videos.
  Songs,
  /// Music videos and videos of users.
  Videos,
  /// Albums, singles and EPs.
  Albums,
  /// Artists, without user channels.
  Artists,
  /// Playlists of the YouTube Music editors.
  FeaturedPlaylists,
  /// Playlists of other users.
  CommunityPlaylists,
  /// Podcast shows.
  Podcasts,
  /// Podcast episodes.
  Episodes,
  /// User channels.
  Profiles,
}

impl SearchFilter {
  fn params(self) -> &'static str {
    match self {
      Self::Songs => "EgWKAQIIAWoMEA4QChADEAQQCRAF",
      Self::Videos => "EgWKAQIQAWoMEA4QChADEAQQCRAF",
      Self::Albums => "EgWKAQIYAWoMEA4QChADEAQQCRAF",
      Self::Artists => "EgWKAQIgAWoMEA4QChADEAQQCRAF",
      Self::FeaturedPlaylists => "EgeKAQQoADgBagwQDhAKEAMQBBAJEAU%3D",
      Self::CommunityPlaylists => "EgeKAQQoAEABagwQDhAKEAMQBBAJEAU%3D",
      Self::Podcasts => "EgWKAQJQAWoMEA4QChADEAQQCRAF",
      Self::Episodes => "EgWKAQJIAWoMEA4QChADEAQQCRAF",
      Self::Profiles => "EgWKAQJYAWoMEA4QChADEAQQCRAF",
    }
  }

  fn accepts(self, item: &Item) -> bool {
    match self {
      // Some rows omit the video type. Keep those, but discard known
      // mismatches when a short search is padded with a different shelf.
      Self::Songs => {
        matches!(item, Item::Track(t) if matches!(t.kind, TrackKind::Song | TrackKind::Unknown))
      }
      Self::Videos => {
        matches!(item, Item::Track(t) if matches!(t.kind, TrackKind::Video | TrackKind::Unknown))
      }
      Self::Episodes => {
        matches!(item, Item::Track(t) if matches!(t.kind, TrackKind::Episode | TrackKind::Unknown))
      }
      Self::Albums => matches!(item, Item::Album(_)),
      Self::Artists | Self::Profiles => matches!(item, Item::Artist(_)),
      Self::FeaturedPlaylists | Self::CommunityPlaylists => matches!(item, Item::Playlist(_)),
      Self::Podcasts => matches!(item, Item::Podcast(_)),
    }
  }
}

/// The result of a search over all kinds.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct SearchOverview {
  /// The best match. `None` when the server does not name one.
  pub top: Option<Item>,
  /// Results without a group are in one first shelf with an empty title, the best first.
  pub shelves: Vec<Shelf>,
  /// The query that the server used or proposes instead, after a spelling error.
  pub corrected_query: Option<String>,
}

/// One proposal for an unfinished query.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Suggestion {
  /// A text to search for.
  Query {
    /// The complete query.
    text: String,
    /// True for an earlier query of the signed-in account.
    from_history: bool,
  },
  /// A song, an artist or another item that matches the input.
  Item(Box<Item>),
}

impl YtMusic {
  /// Searches the catalog for one kind of result.
  pub async fn search(&self, query: &str, filter: SearchFilter) -> Result<Page<Item>> {
    if query.trim().is_empty() {
      return Ok(Page::default());
    }
    let body = json!({ "query": query, "params": filter.params() });
    let answer = self.send(Call::read(ENDPOINT, body)).await?;
    result_page(&answer, |item| filter.accepts(item))
  }

  /// The next page of [`YtMusic::search`] or [`YtMusic::search_library`]. The server can
  /// repeat rows of an earlier page.
  pub async fn search_next(&self, next: &Continuation) -> Result<Page<Item>> {
    let answer = self
      .send_continuation(ENDPOINT, next.as_str(), Access::Optional)
      .await?;
    let shelf = answer
      .at("continuationContents.musicShelfContinuation")
      .ok_or(Error::Shape("search continuation"))?;
    Ok(shelf_page(shelf))
  }

  /// Searches all kinds at once, with a few results for each.
  pub async fn search_all(&self, query: &str) -> Result<SearchOverview> {
    if query.trim().is_empty() {
      return Ok(SearchOverview::default());
    }
    let body = json!({ "query": query });
    overview(&self.send(Call::read(ENDPOINT, body)).await?)
  }

  /// Searches the library of the signed-in account.
  pub async fn search_library(&self, query: &str) -> Result<Page<Item>> {
    if query.trim().is_empty() {
      return Ok(Page::default());
    }
    let body = json!({ "query": query, "params": LIBRARY_PARAMS });
    result_page(&self.send(Call::account(ENDPOINT, body)).await?, |_| true)
  }

  /// Completes a query, and names a few items that match it.
  pub async fn search_suggestions(&self, input: &str) -> Result<Vec<Suggestion>> {
    if input.trim().is_empty() {
      return Ok(Vec::new());
    }
    let call = Call::read("music/get_search_suggestions", json!({ "input": input }));
    suggestions(&self.send(call).await?)
  }
}

/// The sections of the open result tab.
fn sections(answer: &Value) -> Result<&[Value]> {
  const LIST: &str = "tabRenderer.content.sectionListRenderer.contents";
  let tabs = answer.list_at("contents.tabbedSearchResultsRenderer.tabs");
  let selected = |tab: &&Value| tab.at("tabRenderer.selected") == Some(&Value::Bool(true));
  tabs
    .iter()
    .find(selected)
    .and_then(|tab| tab.at(LIST))
    .or_else(|| tabs.iter().find_map(|tab| tab.at(LIST)))
    .and_then(Value::as_array)
    .map(Vec::as_slice)
    .ok_or(Error::Shape("search results"))
}

fn shelf_page(shelf: &Value) -> Page<Item> {
  let rows = shelf.list_at("contents");
  Page {
    items: items(rows),
    next: continuation(shelf, rows),
  }
}

/// "No results" is a message in place of the rows. A message without a text is a help link.
fn is_empty_answer(sections: &[Value]) -> bool {
  sections
    .iter()
    .flat_map(|section| section.list_at("itemSectionRenderer.contents"))
    .any(|entry| entry.at("messageRenderer.text").is_some())
}

/// Joins the wanted rows of all groups.
fn result_page(answer: &Value, wanted: impl Fn(&Item) -> bool) -> Result<Page<Item>> {
  let sections = sections(answer)?;
  let mut page = Page::default();
  let mut readable = is_empty_answer(sections);
  for section in sections {
    let group = section
      .at("musicShelfRenderer")
      .or_else(|| section.at("itemSectionRenderer"));
    let Some(mut part) = group.map(shelf_page) else {
      continue;
    };
    readable |= !part.items.is_empty();
    // The server can fill a short page with a group of another kind.
    part.items.retain(&wanted);
    if !part.items.is_empty() {
      page.items.extend(part.items);
      page.next = page.next.or(part.next);
    }
  }
  if readable {
    Ok(page)
  } else {
    Err(Error::Shape("search results"))
  }
}

fn overview(answer: &Value) -> Result<SearchOverview> {
  let sections = sections(answer)?;
  let mut result = SearchOverview::default();
  let mut mixed = Shelf::default();
  for section in sections {
    if let Some(card) = section.at("musicCardShelfRenderer") {
      result.top = top_result(card);
      mixed.items.extend(card_rows(card, result.top.as_ref()));
    } else if let Some(group) = shelf(section) {
      result.shelves.push(group);
    } else {
      let entries = section.list_at("itemSectionRenderer.contents");
      mixed.items.extend(items(entries));
      let correction = entries.iter().find_map(corrected_query);
      result.corrected_query = result.corrected_query.or(correction);
    }
  }
  if !mixed.items.is_empty() {
    result.shelves.insert(0, mixed);
  }
  if result.top.is_none() && result.shelves.is_empty() && !is_empty_answer(sections) {
    return Err(Error::Shape("search results"));
  }
  Ok(result)
}

/// The card holds the same facts as a list row, under other names.
fn top_result(card: &Value) -> Option<Item> {
  let column =
    |key: &str| json!({ "musicResponsiveListItemFlexColumnRenderer": { "text": card.at(key) } });
  responsive_item(&json!({
    "flexColumns": [column("title"), column("subtitle")],
    "navigationEndpoint": card.at("onTap"),
    "thumbnail": card.at("thumbnail"),
    "overlay": card.at("thumbnailOverlay"),
    "badges": card.at("subtitleBadges"),
    "menu": card.at("menu"),
  }))
}

/// The rows of the card. The songs of an artist card do not name the artist.
fn card_rows(card: &Value, top: Option<&Item>) -> Vec<Item> {
  let mut rows = items(card.list_at("contents"));
  if let Some(Item::Artist(artist)) = top {
    for row in &mut rows {
      match row {
        Item::Track(track) if track.artists.is_empty() => track.artists.push(ArtistRef {
          name: artist.name.clone(),
          id: Some(artist.id.clone()),
        }),
        _ => {}
      }
    }
  }
  rows
}

fn corrected_query(entry: &Value) -> Option<String> {
  let notice = entry
    .at("showingResultsForRenderer")
    .or_else(|| entry.at("didYouMeanRenderer"))?;
  notice
    .str_at("correctedQueryEndpoint.searchEndpoint.query")
    .map(str::to_owned)
    .or_else(|| notice.text_at("correctedQuery"))
}

fn suggestions(answer: &Value) -> Result<Vec<Suggestion>> {
  // The server leaves the list out when it has no suggestion.
  if answer.at("contents").is_none() {
    return Ok(Vec::new());
  }
  // The server uses two layouts: a list of sections, or one shelf.
  let groups: Vec<&Value> = ["searchSuggestionsSectionRenderer", "musicShelfRenderer"]
    .iter()
    .flat_map(|key| answer.find_all(key))
    .collect();
  if groups.is_empty() {
    return Err(Error::Shape("search suggestions"));
  }
  Ok(
    groups
      .iter()
      .flat_map(|group| group.list_at("contents"))
      .filter_map(suggestion)
      .collect(),
  )
}

fn suggestion(entry: &Value) -> Option<Suggestion> {
  if let Some(row) = entry.at("musicResponsiveListItemRenderer") {
    return responsive_item(row).map(|item| Suggestion::Item(Box::new(item)));
  }
  let earlier = entry.at("historySuggestionRenderer");
  let query = earlier.or_else(|| entry.at("searchSuggestionRenderer"))?;
  Some(Suggestion::Query {
    text: query
      .str_at("navigationEndpoint.searchEndpoint.query")
      .map(str::to_owned)
      .or_else(|| query.text_at("suggestion"))?,
    from_history: earlier.is_some(),
  })
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;
  use crate::model::{AlbumKind, Track};
  use crate::testing::{Mock, Reply, fixture};

  const ROWS: &str = "/contents/tabbedSearchResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents/1/musicShelfRenderer/contents";

  async fn mock(name: &str) -> Mock {
    Mock::start([Reply::json(&fixture(name))]).await
  }

  fn track(item: &Item) -> &Track {
    match item {
      Item::Track(track) => track,
      other => panic!("not a track: {other:?}"),
    }
  }

  fn assert_guest_search(mock: &Mock, params: Option<&str>) {
    let request = &mock.requests()[0];
    assert_eq!(request.path, "/youtubei/v1/search?prettyPrint=false");
    assert_eq!(request.json().str_at("query"), Some("two words"));
    assert_eq!(request.json().str_at("params"), params);
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("cookie"), Some("SOCS=CAI"));
  }

  #[tokio::test]
  async fn a_filtered_search_gives_a_page_of_songs() {
    let mock = mock("search_songs").await;
    let page = mock
      .guest()
      .search("two words", SearchFilter::Songs)
      .await
      .unwrap();
    assert_guest_search(&mock, Some("EgWKAQIIAWoMEA4QChADEAQQCRAF"));
    assert_eq!(page.items.len(), 2);
    assert!(page.next.is_some());
    let song = track(&page.items[0]);
    assert_eq!(song.kind, TrackKind::Song);
    assert!(song.video_id.is_some());
    assert_eq!(song.artists[0].name, "Text 2");
    assert!(song.artists[0].id.is_some());
    assert_eq!(song.album.as_ref().unwrap().title, "Text 3");
    assert_eq!(song.duration, Some(Duration::from_secs(300)));
    assert_eq!(song.plays.as_deref(), Some("240M plays"));
  }

  #[tokio::test]
  async fn a_search_of_the_guest_side_does_not_name_the_account() {
    let mock = mock("search_songs").await;
    let account = mock.signed_in();
    let guest = account.guest();
    guest
      .search("two words", SearchFilter::Songs)
      .await
      .unwrap();
    assert_guest_search(&mock, Some("EgWKAQIIAWoMEA4QChADEAQQCRAF"));
    assert!(account.is_signed_in());
  }

  #[tokio::test]
  async fn the_next_page_comes_from_the_search_endpoint() {
    let mock = mock("search_podcasts_next").await;
    let token = Continuation::from_token("token%3D");
    let page = mock.guest().search_next(&token).await.unwrap();
    let request = &mock.requests()[0];
    assert_eq!(request.path, "/youtubei/v1/search?prettyPrint=false");
    assert_eq!(request.json().str_at("continuation"), Some("token%3D"));
    assert_eq!(page.items.len(), 2);
    assert!(matches!(&page.items[0], Item::Podcast(show) if show.author.is_some()));
    assert!(page.next.is_some());
  }

  #[tokio::test]
  async fn unrelated_groups_do_not_put_episodes_in_the_song_or_video_results() {
    let mock = Mock::start(
      [
        "search_episodes",
        "search_episodes",
        "search_songs",
        "search_songs",
      ]
      .map(|name| Reply::json(&fixture(name))),
    )
    .await;
    let client = mock.guest();
    for filter in [
      SearchFilter::Songs,
      SearchFilter::Videos,
      SearchFilter::Episodes,
      SearchFilter::Videos,
    ] {
      let page = client.search("two words", filter).await.unwrap();
      assert!(page.items.is_empty() && page.next.is_none(), "{filter:?}");
    }
  }

  #[tokio::test]
  async fn an_episode_names_its_show_and_not_its_date() {
    let mock = mock("search_episodes").await;
    let page = mock
      .guest()
      .search("two words", SearchFilter::Episodes)
      .await
      .unwrap();
    let episode = track(&page.items[0]);
    assert_eq!(episode.kind, TrackKind::Episode);
    let names: Vec<_> = episode.artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Text 3"]);
  }

  #[tokio::test]
  async fn no_results_is_an_empty_answer() {
    let answer = || Reply::json(&fixture("search_none"));
    let mock = Mock::start([answer(), answer()]).await;
    let client = mock.guest();
    let page = client.search("two words", SearchFilter::Artists).await;
    assert_eq!(page.unwrap(), Page::default());
    let overview = client.search_all("two words").await;
    assert_eq!(overview.unwrap(), SearchOverview::default());
  }

  #[tokio::test]
  async fn an_empty_query_sends_nothing() {
    let mock = Mock::start([]).await;
    let client = mock.signed_in();
    let songs = client.search(" ", SearchFilter::Songs).await.unwrap();
    assert!(songs.items.is_empty());
    assert!(client.search_library("").await.unwrap().items.is_empty());
    assert!(client.search_all("\t").await.unwrap().shelves.is_empty());
    assert!(client.search_suggestions(" ").await.unwrap().is_empty());
    assert!(mock.requests().is_empty());
  }

  #[tokio::test]
  async fn a_bad_row_between_good_rows_is_skipped() {
    let mut answer = fixture("search_songs");
    let rows = answer.pointer_mut(ROWS).unwrap().as_array_mut().unwrap();
    let bad = [
      json!({ "musicResponsiveListItemRenderer": { "flexColumns": [] } }),
      json!({ "newRenderer": {} }),
      Value::Null,
    ];
    rows.splice(1..1, bad);
    let mock = Mock::start([Reply::json(&answer)]).await;
    let page = mock
      .guest()
      .search("two words", SearchFilter::Songs)
      .await
      .unwrap();
    assert_eq!(page.items.len(), 2);
  }

  #[tokio::test]
  async fn a_group_of_another_kind_is_left_out_with_its_next_page() {
    let mock = mock("search_songs").await;
    let page = mock
      .guest()
      .search("two words", SearchFilter::FeaturedPlaylists)
      .await;
    assert_eq!(page.unwrap(), Page::default());
  }

  #[tokio::test]
  async fn a_page_without_a_readable_row_is_an_error() {
    let mut answer = fixture("search_songs");
    *answer.pointer_mut(ROWS).unwrap() = json!([{ "newRenderer": {} }]);
    let mock = Mock::start([Reply::json(&answer)]).await;
    let page = mock.guest().search("two words", SearchFilter::Songs).await;
    assert!(matches!(page, Err(Error::Shape(_))), "{page:?}");
  }

  #[tokio::test]
  async fn a_library_search_reads_results_without_a_group() {
    let mock = mock("search_all").await;
    let page = mock.signed_in().search_library("two words").await.unwrap();
    assert_eq!(page.items.len(), 6);
    assert!(matches!(page.items[2], Item::Album(_)), "{page:?}");
  }

  #[tokio::test]
  async fn an_unknown_answer_is_an_error() {
    let unknown = json!({ "contents": { "tabbedSearchResultsRenderer": { "tabs": [{ "tabRenderer": {
      "content": { "sectionListRenderer": { "contents": [{ "newRenderer": {} }] } } } }] } } });
    for answer in [json!({}), json!({ "contents": {} }), unknown] {
      let mock = Mock::with(move |_| Reply::json(&answer)).await;
      let client = mock.guest();
      let page = client.search("two words", SearchFilter::Songs).await;
      assert!(matches!(page, Err(Error::Shape(_))));
      let overview = client.search_all("two words").await;
      assert!(matches!(overview, Err(Error::Shape(_))));
      let next = client.search_next(&Continuation::from_token("t")).await;
      assert!(matches!(next, Err(Error::Shape(_))));
    }
  }

  #[tokio::test]
  async fn a_search_over_all_kinds_gives_the_top_result_and_a_mixed_shelf() {
    let mock = mock("search_all").await;
    let found = mock.guest().search_all("two words").await.unwrap();
    assert_guest_search(&mock, None);
    let Some(Item::Artist(artist)) = &found.top else {
      panic!("{:?}", found.top);
    };
    assert_eq!(artist.name, "Text 1");
    assert_eq!(artist.audience.as_deref(), Some("213M monthly audience"));
    assert!(!artist.thumbnails.is_empty());
    assert_eq!(found.corrected_query, None);

    assert_eq!(found.shelves.len(), 1);
    assert_eq!(found.shelves[0].title, "");
    let kinds: Vec<_> = found.shelves[0]
      .items
      .iter()
      .map(|item| match item {
        Item::Track(track) if track.kind == TrackKind::Episode => "episode",
        Item::Track(_) => "track",
        Item::Album(_) => "album",
        Item::Artist(_) => "artist",
        Item::Playlist(_) => "playlist",
        Item::Podcast(_) => "podcast",
      })
      .collect();
    assert_eq!(
      kinds,
      [
        "track", "track", "track", "playlist", "album", "artist", "episode", "podcast"
      ]
    );
    // The first row is a song of the artist card, which does not repeat the name.
    let song = track(&found.shelves[0].items[0]);
    assert_eq!(song.artists[0].name, "Text 1");
    assert_eq!(song.artists[0].id.as_ref(), Some(&artist.id));
    assert_eq!(song.duration, Some(Duration::from_secs(310)));
  }

  #[tokio::test]
  async fn a_corrected_query_and_a_video_as_the_top_result_are_read() {
    let mock = mock("search_all_corrected").await;
    let found = mock.guest().search_all("two words").await.unwrap();
    assert_eq!(found.corrected_query.as_deref(), Some("query"));
    let top = track(found.top.as_ref().unwrap());
    assert_eq!(top.kind, TrackKind::Video);
    assert!(top.available);
    assert_eq!(top.artists[0].name, "Text 7");
    assert_eq!(top.duration, Some(Duration::from_secs(237)));
    assert_eq!(top.plays.as_deref(), Some("1.6B views"));
  }

  #[test]
  fn a_proposed_query_is_read() {
    let entry = json!({ "didYouMeanRenderer": {
      "correctedQuery": { "runs": [{ "text": "two " }, { "text": "words" }] } } });
    assert_eq!(corrected_query(&entry).as_deref(), Some("two words"));
  }

  #[tokio::test]
  async fn an_album_as_the_top_result_keeps_its_audio_playlist() {
    let mock = mock("search_all_album").await;
    let found = mock.guest().search_all("two words").await.unwrap();
    let Some(Item::Album(album)) = &found.top else {
      panic!("{:?}", found.top);
    };
    assert_eq!(album.kind, AlbumKind::Album);
    assert_eq!(album.year.as_deref(), Some("1997"));
    assert_eq!(album.artists.len(), 1);
    assert!(album.playlist_id.as_ref().unwrap().is_album_audio());
    assert!(found.shelves.is_empty());
  }

  #[test]
  fn an_album_that_needs_premium_names_its_audio_playlist() {
    let row = json!({
      "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": {
        "text": { "runs": [{ "text": "Text 1" }] } } }],
      "navigationEndpoint": { "browseEndpoint": {
        "browseId": "MPREb_item-1",
        "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
          "pageType": "MUSIC_PAGE_TYPE_ALBUM" } } } },
      "overlay": { "musicItemThumbnailOverlayRenderer": { "content": { "musicPlayButtonRenderer": {
        "playNavigationEndpoint": { "showDialogCommand": {} } } } } },
      "menu": { "menuRenderer": { "items": [
        { "menuNavigationItemRenderer": { "navigationEndpoint": {
          "watchPlaylistEndpoint": { "playlistId": "RDAMPLOLAK5uy_list-1" } } } },
        { "toggleMenuServiceItemRenderer": { "toggledServiceEndpoint": {
          "likeEndpoint": { "target": { "playlistId": "OLAK5uy_list-1" } } } } },
      ] } },
    });
    let Some(Item::Album(album)) = responsive_item(&row) else {
      panic!("not an album");
    };
    assert_eq!(album.playlist_id.unwrap().as_str(), "OLAK5uy_list-1");
  }

  #[tokio::test]
  async fn titled_groups_stay_separate_shelves() {
    let mock = mock("search_songs").await;
    let found = mock.guest().search_all("two words").await.unwrap();
    assert_eq!(found.top, None);
    assert_eq!(found.shelves.len(), 1);
    assert_eq!(found.shelves[0].title, "Songs");
    assert_eq!(found.shelves[0].items.len(), 2);
  }

  #[tokio::test]
  async fn a_library_search_needs_the_session_and_joins_the_groups() {
    let mock = mock("doc_search_library").await;
    let refused = mock.guest().search_library("two words").await;
    assert!(matches!(refused, Err(Error::SignInRequired)));
    assert!(mock.requests().is_empty());

    let page = mock.signed_in().search_library("two words").await.unwrap();
    let request = &mock.requests()[0];
    assert_eq!(request.json().str_at("params"), Some("agIYBA%3D%3D"));
    assert!(request.header("authorization").is_some());
    let Item::Artist(artist) = &page.items[0] else {
      panic!("{:?}", page.items[0]);
    };
    assert!(artist.id.as_str().starts_with("UC"));
    assert_eq!(track(&page.items[1]).artists[0].name, "Text 1");
    assert_eq!(page.next, Some(Continuation::from_token("continuation-1")));
  }

  #[tokio::test]
  async fn suggestions_hold_queries_and_items_in_both_layouts() {
    for name in ["search_suggestions", "search_suggestions_shelf"] {
      let mock = mock(name).await;
      let found = mock.guest().search_suggestions("two w").await.unwrap();
      let request = &mock.requests()[0];
      assert_eq!(
        request.path,
        "/youtubei/v1/music/get_search_suggestions?prettyPrint=false"
      );
      assert_eq!(request.json().str_at("input"), Some("two w"));
      assert_eq!(request.header("authorization"), None);
      let query = Suggestion::Query {
        text: "query".to_owned(),
        from_history: false,
      };
      assert_eq!(found[..2], [query.clone(), query], "{name}");
      let [Suggestion::Item(artist), Suggestion::Item(song)] = &found[2..] else {
        panic!("{name}: {found:?}");
      };
      assert!(matches!(**artist, Item::Artist(_)), "{name}");
      let song = track(song);
      assert_eq!(song.kind, TrackKind::Song, "{name}");
      assert!(song.album.as_ref().unwrap().id.is_some(), "{name}");
    }
  }

  #[tokio::test]
  async fn an_earlier_query_is_marked() {
    let mock = mock("doc_search_history").await;
    let found = mock.signed_in().search_suggestions("te").await.unwrap();
    let query = |text: &str, from_history| Suggestion::Query {
      text: text.to_owned(),
      from_history,
    };
    assert_eq!(found, [query("Text 1", true), query("Text 2", false)]);
  }

  #[tokio::test]
  async fn no_suggestion_is_an_empty_list_and_an_unknown_list_is_an_error() {
    let unknown = json!({ "contents": [{ "newRenderer": {} }] });
    let mock = Mock::start([Reply::json(&json!({})), Reply::json(&unknown)]).await;
    let client = mock.guest();
    assert!(client.search_suggestions("zz").await.unwrap().is_empty());
    assert!(matches!(
      client.search_suggestions("zz").await,
      Err(Error::Shape(_))
    ));
  }

  const LIVE_PAUSE: Duration = Duration::from_millis(500);

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_each_filter_gives_its_kind_and_a_next_page() {
    use SearchFilter::*;
    let client = YtMusic::new().unwrap();
    let mut next = None;
    for filter in [
      Songs,
      Videos,
      Albums,
      Artists,
      FeaturedPlaylists,
      CommunityPlaylists,
      Podcasts,
      Episodes,
      Profiles,
    ] {
      let page = client.search("jazz", filter).await.unwrap();
      assert!(!page.items.is_empty(), "{filter:?}");
      for item in &page.items {
        if let Item::Track(track) = item {
          assert!(track.video_id.is_some() && !track.artists.is_empty());
        }
      }
      next = next.or(page.next);
      tokio::time::sleep(LIVE_PAUSE).await;
    }
    let second = client.search_next(&next.unwrap()).await.unwrap();
    assert!(!second.items.is_empty());
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_a_search_over_all_kinds_gives_a_top_result() {
    let client = YtMusic::new().unwrap();
    let found = client.search_all("jazz").await.unwrap();
    assert!(found.top.is_some());
    assert!(found.shelves.iter().any(|shelf| shelf.items.len() > 5));
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_suggestions_complete_a_query() {
    let client = YtMusic::new().unwrap();
    let found = client.search_suggestions("jaz").await.unwrap();
    assert!(found.iter().any(|s| matches!(s, Suggestion::Query { .. })));
  }
}
