use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::json::Nav;
use crate::model::{Album, Artist, Continuation, Item, Page, Playlist, Podcast, Track};
use crate::parse::{continuation, items, responsive_track};
use crate::transport::{Access, Call};
use crate::{Error, PlaylistId, Result, YtMusic};

const PLAYLISTS: &str = "FEmusic_liked_playlists";
const SONGS: &str = "FEmusic_liked_videos";
const ALBUMS: &str = "FEmusic_liked_albums";
const ARTISTS: &str = "FEmusic_library_corpus_artists";
const PODCASTS: &str = "FEmusic_library_non_music_audio_list";

/// The order of a library list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum SortOrder {
  /// The newest first.
  #[default]
  Recent,
  /// From A to Z.
  TitleAscending,
  /// From Z to A.
  TitleDescending,
}

impl SortOrder {
  fn params(self) -> &'static str {
    match self {
      SortOrder::Recent => "ggMGKgQIABAB",
      SortOrder::TitleAscending => "ggMGKgQIARAA",
      SortOrder::TitleDescending => "ggMGKgQIARAB",
    }
  }
}

/// The rows of a library page.
pub(super) struct List<'a> {
  rows: &'a [Value],
  next: Option<Continuation>,
}

impl<'a> List<'a> {
  fn new(renderer: &'a Value, rows: &str) -> Self {
    let rows = renderer.list_at(rows);
    Self {
      rows,
      next: continuation(renderer, rows),
    }
  }

  /// Reads the entries and skips a bad one. A list where no entry is readable is an error:
  /// a host that copies the library must not take it for an empty library.
  fn read<T>(self, read: impl Fn(&'a Value) -> Option<T>) -> Result<Page<T>> {
    let entries: Vec<&Value> = self.rows.iter().filter(|row| !is_button(row)).collect();
    let items: Vec<T> = entries.iter().filter_map(|row| read(row)).collect();
    if items.is_empty() && !entries.is_empty() {
      return Err(Error::Shape("library entries"));
    }
    Ok(Page {
      items,
      next: self.next,
    })
  }

  /// Reads a list of cards and keeps the ones that `pick` accepts.
  fn cards<T>(self, pick: impl Fn(&Value, Item) -> Option<T>) -> Result<Page<T>> {
    let page = self.read(|row| match items(std::slice::from_ref(row)).pop()? {
      // A card with an unknown target is read as a track.
      Item::Track(_) => None,
      item => Some((row, item)),
    })?;
    Ok(Page {
      items: page
        .items
        .into_iter()
        .filter_map(|(row, item)| pick(row, item))
        .collect(),
      next: page.next,
    })
  }
}

fn renderer(row: &Value) -> Option<&Value> {
  row
    .at("musicTwoRowItemRenderer")
    .or_else(|| row.at("musicResponsiveListItemRenderer"))
}

/// True for the tiles "New playlist" and "Add podcast" and for the row "Shuffle all".
fn is_button(row: &Value) -> bool {
  const ACTIONS: [&str; 3] = [
    "createPlaylistEndpoint",
    "openPopupAction",
    "watchPlaylistEndpoint",
  ];
  renderer(row)
    .filter(|entry| entry.at("playlistItemData").is_none())
    .and_then(|entry| entry.at("navigationEndpoint"))
    .is_some_and(|endpoint| ACTIONS.iter().any(|action| endpoint.at(action).is_some()))
}

/// The section list of the selected tab.
pub(super) fn selected_tab(answer: &Value) -> Result<&Value> {
  let tabs = answer.list_at("contents.singleColumnBrowseResultsRenderer.tabs");
  let is_selected = |tab: &&Value| tab.at("tabRenderer.selected") == Some(&Value::Bool(true));
  tabs
    .iter()
    .find(is_selected)
    .or(tabs.first())
    .and_then(|tab| tab.at("tabRenderer.content.sectionListRenderer"))
    .ok_or(Error::Shape("library page"))
}

/// The sections of a section list, without the wrapper that some of them have.
pub(super) fn sections(list: &Value) -> impl Iterator<Item = &Value> {
  let unwrap = |section| match Value::at(section, "itemSectionRenderer") {
    Some(wrapper) => wrapper.list_at("contents"),
    None => std::slice::from_ref(section),
  };
  list.list_at("contents").iter().flat_map(unwrap)
}

/// True for the notice of an empty list, for example "No albums yet". The page of a server
/// failure is a notice too, but it has no headline.
pub(super) fn is_empty_notice(section: &Value) -> bool {
  section.at("messageRenderer.text").is_some()
}

fn first_list(section_list: &Value) -> Result<List<'_>> {
  // An empty list has a notice, never a renderer without rows.
  let list = sections(section_list).find_map(|section| {
    let (list, rows) = match section.at("gridRenderer") {
      Some(grid) => (grid, "items"),
      None => (section.at("musicShelfRenderer")?, "contents"),
    };
    list.at(rows)?;
    Some(List::new(list, rows))
  });
  match list {
    Some(list) => Ok(List {
      // The uploaded songs have the next page one level higher.
      next: list.next.or_else(|| continuation(section_list, &[])),
      ..list
    }),
    None if sections(section_list).any(is_empty_notice) => Ok(List {
      rows: &[],
      next: None,
    }),
    None => Err(Error::Shape("library list")),
  }
}

fn next_list(answer: &Value) -> Result<List<'_>> {
  let page = answer
    .at("continuationContents")
    .ok_or(Error::Shape("next library page"))?;
  if let Some(grid) = page.at("gridContinuation") {
    return Ok(List::new(grid, "items"));
  }
  if let Some(shelf) = page.at("musicShelfContinuation") {
    return Ok(List::new(shelf, "contents"));
  }
  page
    .at("sectionListContinuation")
    .map_or(Err(Error::Shape("next library page")), first_list)
}

/// An own playlist has an "edit" entry in its menu.
fn is_owned(row: &Value, id: &PlaylistId) -> bool {
  let menu = renderer(row).map_or(&[][..], |entry| entry.list_at("menu.menuRenderer.items"));
  menu.iter().any(|item| {
    item.str_at("menuNavigationItemRenderer.navigationEndpoint.playlistEditorEndpoint.playlistId")
      == Some(id.as_str())
  })
}

fn playlists(list: List<'_>) -> Result<Page<Playlist>> {
  list.cards(|row, item| {
    let Item::Playlist(mut playlist) = item else {
      return None;
    };
    playlist.owned = Some(is_owned(row, &playlist.id));
    // An automatic playlist has a description in the place of the author.
    let description = playlist.description.as_ref();
    playlist
      .author
      .take_if(|author| author.id.is_none() && Some(&author.name) == description);
    Some(playlist)
  })
}

pub(super) fn albums(list: List<'_>) -> Result<Page<Album>> {
  list.cards(|row, item| {
    let Item::Album(mut album) = item else {
      return None;
    };
    if album.playlist_id.is_none() {
      let menu = renderer(row)?.list_at("menu.menuRenderer.items");
      album.playlist_id = menu
        .iter()
        .filter_map(|item| {
          item.str_at(
            "menuNavigationItemRenderer.navigationEndpoint.watchPlaylistEndpoint.playlistId",
          )
        })
        .filter_map(|id| PlaylistId::new(id).ok())
        .find(PlaylistId::is_album_audio);
    }
    Some(album)
  })
}

pub(super) fn artists(list: List<'_>) -> Result<Page<Artist>> {
  list.cards(|_, item| match item {
    Item::Artist(artist) => Some(artist),
    _ => None,
  })
}

fn podcasts(list: List<'_>) -> Result<Page<Podcast>> {
  list.cards(|_, item| match item {
    Item::Podcast(podcast) => Some(podcast),
    _ => None,
  })
}

pub(super) fn songs(list: List<'_>) -> Result<Page<Track>> {
  list.read(|row| {
    let song = row.at("musicResponsiveListItemRenderer")?;
    song.at("playlistItemData")?;
    responsive_track(song)
  })
}

type Reader<T> = fn(List<'_>) -> Result<Page<T>>;

impl YtMusic {
  pub(super) async fn library_page<T>(
    &self,
    browse_id: &str,
    order: Option<SortOrder>,
    read: Reader<T>,
  ) -> Result<Page<T>> {
    let mut body = json!({ "browseId": browse_id });
    if let Some(order) = order {
      body["params"] = json!(order.params());
    }
    let answer = self.send(Call::account("browse", body)).await?;
    read(first_list(selected_tab(&answer)?)?)
  }

  pub(super) async fn library_next<T>(
    &self,
    next: &Continuation,
    read: Reader<T>,
  ) -> Result<Page<T>> {
    let answer = self
      .send_continuation("browse", next.as_str(), Access::Account)
      .await?;
    read(next_list(&answer)?)
  }

  /// Own and saved playlists. Own ones have `owned: Some(true)`.
  pub async fn library_playlists(&self) -> Result<Page<Playlist>> {
    self.library_page(PLAYLISTS, None, playlists).await
  }

  /// The next page of [`YtMusic::library_playlists`].
  pub async fn library_playlists_next(&self, next: &Continuation) -> Result<Page<Playlist>> {
    self.library_next(next, playlists).await
  }

  /// The songs that were saved to the library. Liked songs are a playlist of their own.
  pub async fn library_songs(&self, order: SortOrder) -> Result<Page<Track>> {
    self.library_page(SONGS, Some(order), songs).await
  }

  /// The next page of [`YtMusic::library_songs`].
  pub async fn library_songs_next(&self, next: &Continuation) -> Result<Page<Track>> {
    self.library_next(next, songs).await
  }

  /// The albums that the account saved.
  pub async fn library_albums(&self, order: SortOrder) -> Result<Page<Album>> {
    self.library_page(ALBUMS, Some(order), albums).await
  }

  /// The next page of [`YtMusic::library_albums`].
  pub async fn library_albums_next(&self, next: &Continuation) -> Result<Page<Album>> {
    self.library_next(next, albums).await
  }

  /// The artists that the account subscribes to.
  pub async fn library_artists(&self, order: SortOrder) -> Result<Page<Artist>> {
    self.library_page(ARTISTS, Some(order), artists).await
  }

  /// The next page of [`YtMusic::library_artists`].
  pub async fn library_artists_next(&self, next: &Continuation) -> Result<Page<Artist>> {
    self.library_next(next, artists).await
  }

  /// The podcast shows that the account saved.
  pub async fn library_podcasts(&self) -> Result<Page<Podcast>> {
    self.library_page(PODCASTS, None, podcasts).await
  }

  /// The next page of [`YtMusic::library_podcasts`].
  pub async fn library_podcasts_next(&self, next: &Continuation) -> Result<Page<Podcast>> {
    self.library_next(next, podcasts).await
  }
}

#[cfg(test)]
pub(super) mod tests {
  use std::sync::Arc;
  use std::time::Duration;

  use super::*;
  use crate::ids::VideoId;
  use crate::pace::Pace;
  use crate::testing::{Mock, Reply, fixture};

  /// A client for a test with many calls.
  pub(crate) fn without_pace(mut client: YtMusic) -> YtMusic {
    Arc::get_mut(&mut client.inner).unwrap().pace = Arc::new(Pace::new(1000.0, 1000.0));
    client
  }

  pub(crate) fn page_with(sections: Value) -> Value {
    let list = json!({ "sectionListRenderer": { "contents": sections } });
    let tab = json!({ "tabRenderer": { "selected": true, "content": list } });
    json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [tab] } } })
  }

  fn notice(message: Value) -> Value {
    page_with(json!([{ "itemSectionRenderer": { "contents": [{ "messageRenderer": message }] } }]))
  }

  #[tokio::test]
  async fn library_playlists_know_their_owner_and_skip_the_new_playlist_tile() {
    let page = fixture("doc_library_playlists");
    let grid = &page["contents"]["singleColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]["content"]
      ["sectionListRenderer"]["contents"][0]["gridRenderer"];
    let next =
      json!({ "continuationContents": { "gridContinuation": { "items": grid["items"] } } });
    let mock = Mock::start([Reply::json(&page), Reply::json(&next)]).await;
    let client = mock.signed_in();
    let first = client.library_playlists().await.unwrap();
    let facts: Vec<_> = first
      .items
      .iter()
      .map(|p| {
        (
          p.id.as_str(),
          p.owned,
          p.author.as_ref().map(|a| a.name.as_str()),
          p.track_count,
        )
      })
      .collect();
    assert_eq!(
      facts,
      [
        ("LM", Some(false), None, None),
        ("PLgym", Some(true), Some("Ann"), Some(1012)),
        (
          "RDCLAK5uy_quiet",
          Some(false),
          Some("YouTube Music"),
          Some(50)
        ),
        ("SE", Some(false), None, None),
      ]
    );

    let second = client.library_playlists_next(&first.next.unwrap()).await;
    let second = second.unwrap();
    assert_eq!((second.items.len(), second.next), (4, None));
    let requests = mock.requests();
    assert_eq!(requests[0].path, "/youtubei/v1/browse?prettyPrint=false");
    assert_eq!(
      requests[0].json().str_at("browseId"),
      Some("FEmusic_liked_playlists")
    );
    assert_eq!(requests[0].json().at("params"), None);
    assert_eq!(
      requests[1].json().str_at("continuation"),
      Some("playlists-2")
    );
    assert!(requests[1].header("authorization").is_some());
  }

  #[tokio::test]
  async fn library_songs_skip_the_shuffle_row_and_a_bad_row() {
    let mock = Mock::start([Reply::json(&fixture("doc_library_songs"))]).await;
    let client = mock.signed_in();
    let page = client.library_songs(SortOrder::TitleAscending).await;
    let page = page.unwrap();
    let ids: Vec<_> = page.items.iter().map(|t| t.video_id.clone()).collect();
    assert_eq!(ids, ["vidA", "vidB"].map(|id| VideoId::new(id).ok()));
    assert_eq!(page.items[0].duration, Some(Duration::from_secs(181)));
    assert_eq!(page.items[1].duration, None);
    let state = page.items[0].library.clone().unwrap();
    assert!(state.in_library);
    assert_eq!(state.remove_token.as_deref(), Some("remove-1"));
    assert_eq!(page.next, Some(Continuation::from_token("songs-2")));
    let body = mock.requests()[0].json();
    assert_eq!(body.str_at("browseId"), Some("FEmusic_liked_videos"));
    assert_eq!(body.str_at("params"), Some("ggMGKgQIARAA"));
  }

  #[tokio::test]
  async fn library_albums_have_the_playlist_that_plays_them() {
    let mock = Mock::start([Reply::json(&fixture("doc_library_albums"))]).await;
    let page = mock.signed_in().library_albums(SortOrder::Recent).await;
    let facts: Vec<_> = page
      .unwrap()
      .items
      .into_iter()
      .map(|a| (a.id.to_string(), a.playlist_id.unwrap().to_string(), a.year))
      .collect();
    let row =
      |id: &str, list: &str, year: &str| (id.to_owned(), list.to_owned(), Some(year.to_owned()));
    assert_eq!(
      facts,
      [
        row("MPREb_first", "OLAK5uy_first", "2021"),
        row("MPREb_one", "OLAK5uy_one", "1999")
      ]
    );
    let body = mock.requests()[0].json();
    assert_eq!(body.str_at("params"), Some("ggMGKgQIABAB"));
  }

  #[tokio::test]
  async fn library_artists_and_podcasts_keep_only_their_kind() {
    let mock = Mock::start([
      Reply::json(&fixture("doc_library_artists")),
      Reply::json(&fixture("doc_library_podcasts")),
    ])
    .await;
    let client = mock.signed_in();
    let artists = client.library_artists(SortOrder::TitleDescending).await;
    let artists = artists.unwrap().items;
    let ids: Vec<_> = artists.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(ids, ["UCann", "UCbob"]);
    assert_eq!(artists[0].audience.as_deref(), Some("19.2K subscribers"));
    let podcasts = client.library_podcasts().await.unwrap();
    assert_eq!(podcasts.items.len(), 1);
    assert_eq!(podcasts.items[0].id.as_str(), "PLnight");
    assert!(podcasts.next.is_some());
  }

  #[tokio::test]
  async fn only_a_notice_with_a_headline_is_an_empty_library() {
    let empty = notice(json!({
      "text": { "runs": [{ "text": "No albums yet" }] }, "icon": { "iconType": "ALBUM" },
    }));
    let failure = notice(json!({
      "subtext": { "messageSubtextRenderer": { "text": { "runs": [{ "text": "Something went wrong" }] } } },
    }));
    let sign_in = notice(json!({
      "text": { "runs": [{ "text": "Sign in" }] },
      "button": { "buttonRenderer": { "navigationEndpoint": { "signInEndpoint": {} } } },
    }));
    let pages = [
      &empty,
      &failure,
      &sign_in,
      &json!({}),
      &page_with(json!([])),
    ];
    let mock = Mock::start(pages.map(Reply::json)).await;
    let client = mock.signed_in();
    let albums = || client.library_albums(SortOrder::Recent);
    assert_eq!(albums().await.unwrap(), Page::default());
    assert!(matches!(albums().await, Err(Error::Shape(_))));
    assert!(matches!(albums().await, Err(Error::SessionExpired)));
    assert!(matches!(albums().await, Err(Error::Shape(_))));
    assert!(matches!(albums().await, Err(Error::Shape(_))));
  }

  #[tokio::test]
  async fn a_list_without_a_readable_entry_is_not_an_empty_library() {
    let new_tile = json!({ "musicTwoRowItemRenderer": {
      "title": { "runs": [{ "text": "New playlist" }] },
      "navigationEndpoint": { "createPlaylistEndpoint": {} },
    } });
    let grid = |items: Value| page_with(json!([{ "gridRenderer": { "items": items } }]));
    let mock = Mock::start([
      Reply::json(&grid(json!([new_tile]))),
      Reply::json(&grid(json!([new_tile, { "newCardRenderer": {} }]))),
      Reply::json(&json!({ "continuationContents": {} })),
      Reply::json(&json!({})),
    ])
    .await;
    let client = mock.signed_in();
    assert!(client.library_playlists().await.unwrap().items.is_empty());
    let unknown = client.library_playlists().await;
    assert!(matches!(unknown, Err(Error::Shape(_))));
    for _ in 0..2 {
      let next = Continuation::from_token("x");
      let result = client.library_playlists_next(&next).await;
      assert!(matches!(result, Err(Error::Shape(_))));
    }
  }

  #[tokio::test]
  async fn a_changed_page_is_not_an_empty_library() {
    let title = json!({ "runs": [{ "text": "Ann" }] });
    let untyped_row = json!({ "musicResponsiveListItemRenderer": {
      "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": { "text": title } }],
      "navigationEndpoint": { "browseEndpoint": { "browseId": "UCann" } },
    } });
    let wrapped_tile = json!({ "musicTwoRowItemRenderer": {
      "title": title,
      "navigationEndpoint": { "newCommand": { "browseEndpoint": { "browseId": "VLPLgym" } } },
    } });
    let pages = [
      json!({ "musicShelfRenderer": { "contents": [untyped_row] } }),
      json!({ "gridRenderer": { "items": [wrapped_tile] } }),
      json!({ "gridRenderer": { "newItems": [wrapped_tile] } }),
    ];
    let mock = Mock::start(pages.map(|list| Reply::json(&page_with(json!([list]))))).await;
    let client = mock.signed_in();
    let artists = client.library_artists(SortOrder::Recent).await;
    assert!(matches!(artists, Err(Error::Shape(_))), "{artists:?}");
    for _ in 0..2 {
      let playlists = client.library_playlists().await;
      assert!(matches!(playlists, Err(Error::Shape(_))), "{playlists:?}");
    }
  }

  #[tokio::test]
  async fn a_playlist_with_only_an_author_under_its_title_keeps_the_author() {
    let endpoint = |id: &str, kind: &str| {
      json!({ "browseEndpoint": { "browseId": id, "browseEndpointContextSupportedConfigs": {
        "browseEndpointContextMusicConfig": { "pageType": kind },
      } } })
    };
    let ann = endpoint("UCann", "MUSIC_PAGE_TYPE_USER_CHANNEL");
    let tile = json!({ "musicTwoRowItemRenderer": {
      "title": { "runs": [{ "text": "Gym" }] },
      "subtitle": { "runs": [{ "text": "Ann", "navigationEndpoint": ann }] },
      "navigationEndpoint": endpoint("VLPLgym", "MUSIC_PAGE_TYPE_PLAYLIST"),
    } });
    let page = page_with(json!([{ "gridRenderer": { "items": [tile] } }]));
    let mock = Mock::start([Reply::json(&page)]).await;
    let page = mock.signed_in().library_playlists().await.unwrap();
    assert_eq!(page.items[0].author.as_ref().unwrap().name, "Ann");
  }

  #[tokio::test]
  async fn a_library_call_without_a_session_sends_nothing() {
    let mock = Mock::start([]).await;
    let result = mock.guest().library_playlists().await;
    assert!(matches!(result, Err(Error::SignInRequired)));
    assert!(mock.requests().is_empty());
  }

  #[tokio::test]
  async fn sixty_pages_of_saved_songs_keep_their_order() {
    const PAGES: usize = 60;
    const ROWS: usize = 100;
    let mock = Mock::with(|request| {
      let body = request.json();
      let page: usize = body
        .str_at("continuation")
        .map_or(0, |t| t.parse().unwrap());
      let rows: Vec<Value> = (page * ROWS..(page + 1) * ROWS)
        .map(|n| {
          let title = json!({ "text": { "runs": [{ "text": format!("Song {n}") }] } });
          json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": title }],
            "playlistItemData": { "videoId": format!("vid{n}") },
          } })
        })
        .collect();
      let mut shelf = json!({ "contents": rows });
      if page + 1 < PAGES {
        let token = (page + 1).to_string();
        shelf["continuations"] = json!([{ "nextContinuationData": { "continuation": token } }]);
      }
      Reply::json(&match page {
        0 => page_with(json!([{ "musicShelfRenderer": shelf }])),
        _ => json!({ "continuationContents": { "musicShelfContinuation": shelf } }),
      })
    })
    .await;
    let client = without_pace(mock.signed_in());
    let mut page = client.library_songs(SortOrder::Recent).await.unwrap();
    let mut songs = page.items;
    while let Some(next) = page.next {
      page = client.library_songs_next(&next).await.unwrap();
      songs.append(&mut page.items);
    }
    assert_eq!(mock.requests().len(), PAGES);
    assert_eq!(songs.len(), PAGES * ROWS);
    assert!(
      songs
        .iter()
        .enumerate()
        .all(|(n, song)| song.title == format!("Song {n}"))
    );
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn each_live_account_page_asks_a_guest_to_sign_in() {
    let client = YtMusic::new().unwrap();
    let pages = [
      PLAYLISTS,
      SONGS,
      ALBUMS,
      ARTISTS,
      PODCASTS,
      "FEmusic_history",
    ];
    let uploads = ["tracks", "releases", "artists"]
      .map(|kind| format!("FEmusic_library_privately_owned_{kind}"));
    for id in pages.into_iter().chain(uploads.iter().map(String::as_str)) {
      let mut body = json!({ "browseId": id });
      if id != PLAYLISTS && id != PODCASTS && id != "FEmusic_history" {
        body["params"] = json!(SortOrder::TitleDescending.params());
      }
      let answer = client.send(Call::read("browse", body)).await.unwrap();
      let section = sections(selected_tab(&answer).unwrap()).next().unwrap();
      let message = section.at("messageRenderer").unwrap();
      assert!(message.find("signInEndpoint").is_some(), "{id}");
      tokio::time::sleep(Duration::from_millis(500)).await;
    }
  }
}
