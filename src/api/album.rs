use std::time::Duration;

use serde_json::{Value, json};

use super::artist::albums;
use super::explore::{all_items, no_content};
use crate::ids::{AlbumId, PlaylistId, VideoId};
use crate::json::Nav;
use crate::model::{Album, AlbumKind, AlbumRef, BrowseTarget, Item, Track, TrackKind};
use crate::parse::{details, header_sections, items, responsive_track, section_list, thumbnails};
use crate::transport::{Call, MUSIC_ORIGIN};
use crate::{Error, Result, YtMusic};

/// An album page shows no more rows than this. The audio playlist has all of them.
const PAGE_ROWS: usize = 200;

/// An album, single, EP or audiobook with its songs.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct AlbumPage {
  /// The header. Its `playlist_id` saves the album with [`YtMusic::save_playlist`].
  pub album: Album,
  /// The text about the album, for example from Wikipedia.
  pub description: Option<String>,
  /// The album versions of the songs, also when the page shows the music videos.
  pub tracks: Vec<Track>,
  /// The sum of the track times that are known.
  pub duration: Duration,
  /// True when the account saved this album. `None` without a session.
  pub saved: Option<bool>,
  /// Other editions of the same album, for example a deluxe edition.
  pub other_versions: Vec<Album>,
  /// Albums that the page proposes.
  pub related: Vec<Album>,
}

fn album_header(id: &AlbumId, header: &Value) -> Option<Album> {
  let facts = details(header.list_at("subtitle.runs"));
  let play = header
    .list_at("buttons")
    .iter()
    .find_map(|button| button.at("musicPlayButtonRenderer.playNavigationEndpoint"));
  let playlist_id = play.and_then(|endpoint| {
    endpoint
      .str_at("watchPlaylistEndpoint.playlistId")
      .or_else(|| endpoint.str_at("watchEndpoint.playlistId"))
  });
  Some(Album {
    id: id.clone(),
    title: header.text_at("title")?,
    // The page of an upload names the artist in the subtitle.
    artists: match header.get("straplineTextOne") {
      Some(line) => details(line.list_at("runs")).artists,
      None => facts.artists,
    },
    kind: match facts.label.as_deref() {
      Some("Single") => AlbumKind::Single,
      Some("EP") => AlbumKind::Ep,
      Some("Audiobook") => AlbumKind::Audiobook,
      _ => AlbumKind::Album,
    },
    year: facts.year,
    thumbnails: header.get("thumbnail").map(thumbnails).unwrap_or_default(),
    explicit: header.list_at("subtitleBadge").iter().any(|badge| {
      badge.str_at("musicInlineBadgeRenderer.icon.iconType") == Some("MUSIC_EXPLICIT_BADGE")
    }),
    playlist_id: playlist_id.and_then(|id| PlaylistId::new(id).ok()),
  })
}

/// Reads the save button. Its default state holds what a click does, so "like" means
/// not saved, unless the button is toggled.
fn saved(header: &Value) -> Option<bool> {
  header.list_at("buttons").iter().find_map(|button| {
    let toggle = button.get("toggleButtonRenderer")?;
    let toggled = toggle.get("isToggled").and_then(Value::as_bool) == Some(true);
    match toggle.str_at("defaultServiceEndpoint.likeEndpoint.status")? {
      "LIKE" => Some(toggled),
      "INDIFFERENT" => Some(!toggled),
      _ => None,
    }
  })
}

fn on_album(mut track: Track, album: &Album) -> Track {
  if track.artists.is_empty() {
    track.artists = album.artists.clone();
  }
  if track.thumbnails.is_empty() {
    track.thumbnails = album.thumbnails.clone();
  }
  track.album = Some(AlbumRef {
    title: album.title.clone(),
    id: Some(album.id.clone()),
  });
  track
}

fn album_track(row: &Value) -> Option<Track> {
  let row = row.get("musicResponsiveListItemRenderer")?;
  let mut track = responsive_track(row)?;
  // The parser took the song from the credits of a music video.
  let shown = row.str_at("playlistItemData.videoId");
  if track.kind == TrackKind::Video && track.video_id.as_ref().map(VideoId::as_str) != shown {
    track.kind = TrackKind::Song;
  }
  Some(track)
}

/// Returns the page and the number of rows that it shows.
fn album_page(id: &AlbumId, page: &Value) -> Result<(AlbumPage, usize)> {
  const PART: &str = "an album page without a header or a track list";
  let header = header_sections(page)
    .iter()
    .find_map(|section| section.get("musicResponsiveHeaderRenderer"))
    .or_else(|| page.at("header.musicDetailHeaderRenderer"))
    .ok_or_else(|| no_content(page, PART))?;
  let sections = section_list(page)
    .ok_or(Error::Shape(PART))?
    .list_at("contents");
  let rows: Vec<&Value> = sections
    .iter()
    .flat_map(|section| section.list_at("musicShelfRenderer.contents"))
    .collect();
  let mut album = album_header(id, header).ok_or(Error::Shape(PART))?;
  if album.playlist_id.is_none() {
    // An upcoming album has no play button.
    album.playlist_id = rows.iter().find_map(|row| {
      let list = row.str_at(
        "musicResponsiveListItemRenderer.flexColumns.0.musicResponsiveListItemFlexColumnRenderer\
         .text.runs.0.navigationEndpoint.watchEndpoint.playlistId",
      )?;
      PlaylistId::new(list).ok()
    });
  }
  let mut other_versions = Vec::new();
  let mut related = Vec::new();
  for section in sections {
    let Some(cards) = section.get("musicCarouselShelfRenderer") else {
      continue;
    };
    let is_small = cards.str_at("itemSize") == Some("COLLECTION_STYLE_ITEM_SIZE_SMALL");
    let list = if is_small {
      &mut related
    } else {
      &mut other_versions
    };
    list.extend(albums(items(cards.list_at("contents"))));
  }
  let page = AlbumPage {
    description: header.text_at("description.musicDescriptionShelfRenderer.description"),
    tracks: rows
      .iter()
      .filter_map(|row| Some(on_album(album_track(row)?, &album)))
      .collect(),
    duration: Duration::ZERO,
    saved: saved(header),
    other_versions,
    related,
    album,
  };
  Ok((page, rows.len()))
}

impl YtMusic {
  /// The page of an album. An album with more than 200 songs costs a few more calls.
  pub async fn album(&self, id: &AlbumId) -> Result<AlbumPage> {
    let call = Call::read("browse", json!({ "browseId": id }));
    let (mut page, shown) = album_page(id, &self.send(call).await?)?;
    if let Some(list) = page
      .album
      .playlist_id
      .as_ref()
      .filter(|_| shown >= PAGE_ROWS)
    {
      let target = BrowseTarget::new(list.browse_id(), None);
      let all = all_items(self, &target).await?;
      for (number, item) in (1..).zip(all).skip(shown) {
        if let Item::Track(mut track) = item {
          track.track_number = Some(number);
          page.tracks.push(on_album(track, &page.album));
        }
      }
    }
    page.duration = page.tracks.iter().filter_map(|track| track.duration).sum();
    Ok(page)
  }

  /// Finds the album page of an `OLAK5uy_…` playlist.
  pub async fn album_of_playlist(&self, id: &PlaylistId) -> Result<AlbumId> {
    let body = json!({ "url": format!("{MUSIC_ORIGIN}/playlist?list={id}") });
    let answer = self
      .send(Call::read("navigation/resolve_url", body))
      .await?;
    answer
      .str_at("endpoint.browseEndpoint.browseId")
      // An address that leads nowhere resolves to the home feed.
      .filter(|id| !id.starts_with("FEmusic_"))
      .and_then(|id| AlbumId::new(id).ok())
      .ok_or(Error::NotFound)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::{Mock, Reply, fixture};

  const ROWS: &str = "/contents/twoColumnBrowseResultsRenderer/secondaryContents\
    /sectionListRenderer/contents/0/musicShelfRenderer/contents";
  const BUTTONS: &str = "/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content\
    /sectionListRenderer/contents/0/musicResponsiveHeaderRenderer/buttons";

  fn id() -> AlbumId {
    AlbumId::new("MPREb_a").unwrap()
  }

  fn list<'a>(page: &'a mut Value, path: &str) -> &'a mut Vec<Value> {
    page
      .pointer_mut(path)
      .and_then(Value::as_array_mut)
      .unwrap()
  }

  async fn open(page: &Value) -> Result<AlbumPage> {
    let mock = Mock::start([Reply::json(page)]).await;
    mock.guest().album(&id()).await
  }

  #[tokio::test]
  async fn an_album_page_has_a_header_tracks_and_other_releases() {
    let mock = Mock::start([Reply::json(&fixture("album"))]).await;
    let page = mock.guest().album(&id()).await.unwrap();
    let album = &page.album;
    assert_eq!(album.id, id());
    assert_eq!(album.kind, AlbumKind::Album);
    assert_eq!(album.year.as_deref(), Some("1997"));
    assert_eq!(album.artists.len(), 1);
    assert!(album.artists[0].id.is_some());
    assert!(album.playlist_id.as_ref().unwrap().is_album_audio());
    assert!(!album.thumbnails.is_empty() && !album.explicit);
    assert!(page.description.is_some());
    assert_eq!(page.saved, None);
    assert_eq!(page.duration, Duration::from_secs(288 + 388));
    assert_eq!((page.other_versions.len(), page.related.len()), (1, 2));

    let numbers: Vec<_> = page.tracks.iter().map(|t| t.track_number).collect();
    assert_eq!(numbers, [Some(1), Some(2)]);
    for track in &page.tracks {
      assert_eq!(track.artists, album.artists);
      assert_eq!(track.thumbnails, album.thumbnails);
      assert_eq!(track.album.as_ref().unwrap().id, Some(id()));
      assert_eq!(track.kind, TrackKind::Song);
      assert!(track.available && track.plays.is_some());
    }

    let request = &mock.requests()[0];
    assert!(request.path.starts_with("/youtubei/v1/browse?"));
    assert_eq!(request.json().str_at("browseId"), Some("MPREb_a"));
    assert_eq!(request.header("authorization"), None);
  }

  #[tokio::test]
  async fn a_row_with_a_music_video_gives_the_song_of_its_credits() {
    let mut page = fixture("album");
    let row = &list(&mut page, ROWS)[1]["musicResponsiveListItemRenderer"];
    let video = row.str_at("playlistItemData.videoId").unwrap().to_owned();
    let song = row.to_string();
    let song = song.split("\"MPTC").nth(1).unwrap().split('"').next();
    assert_ne!(song, Some(video.as_str()));
    let page = open(&page).await.unwrap();
    assert_eq!(page.tracks[1].video_id.as_ref().map(VideoId::as_str), song);
  }

  #[tokio::test]
  async fn a_malformed_row_is_skipped_and_a_grey_one_stays() {
    let mut page = fixture("album");
    let rows = list(&mut page, ROWS);
    rows.insert(
      1,
      json!({ "musicResponsiveListItemRenderer": { "flexColumns": 3 } }),
    );
    let grey = &mut rows[2]["musicResponsiveListItemRenderer"];
    grey["musicItemRendererDisplayPolicy"] = json!("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT");
    let page = open(&page).await.unwrap();
    assert_eq!(page.tracks.len(), 2);
    assert!(page.tracks[0].available && !page.tracks[1].available);
  }

  #[tokio::test]
  async fn the_save_button_tells_the_state_by_what_a_click_does() {
    let cases = [
      ("LIKE", false, false),
      ("LIKE", true, true),
      ("INDIFFERENT", false, true),
    ];
    for (click, toggled, state) in cases {
      let mut page = fixture("album");
      list(&mut page, BUTTONS)[0] = json!({ "toggleButtonRenderer": {
        "isToggled": toggled,
        "defaultServiceEndpoint": { "likeEndpoint": { "status": click } }
      } });
      assert_eq!(open(&page).await.unwrap().saved, Some(state));
    }
  }

  #[tokio::test]
  async fn an_upcoming_album_takes_its_playlist_from_a_song() {
    let released = open(&fixture("album")).await.unwrap().album.playlist_id;
    let mut page = fixture("album");
    list(&mut page, BUTTONS).clear();
    let upcoming = open(&page).await.unwrap().album.playlist_id;
    assert!(upcoming.is_some());
    assert_eq!(upcoming, released);
  }

  #[tokio::test]
  async fn an_explicit_single_without_other_releases_is_read() {
    let mut page = fixture("album");
    let path = BUTTONS.replace("/buttons", "");
    let header = page.pointer_mut(&path).unwrap();
    header["subtitle"]["runs"][0]["text"] = json!("Single");
    header["subtitleBadge"] = json!([
      { "musicInlineBadgeRenderer": { "icon": { "iconType": "MUSIC_EXPLICIT_BADGE" } } }
    ]);
    list(&mut page, ROWS.split("/0/musicShelf").next().unwrap()).truncate(1);
    let page = open(&page).await.unwrap();
    assert_eq!(page.album.kind, AlbumKind::Single);
    assert!(page.album.explicit);
    assert!(page.other_versions.is_empty() && page.related.is_empty());
  }

  #[tokio::test]
  async fn the_tracks_after_the_page_limit_come_from_the_audio_playlist() {
    let mut page = fixture("album");
    let rows = list(&mut page, ROWS);
    let row = rows[0].clone();
    rows.resize(PAGE_ROWS, row);
    let songs = "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content\
      /sectionListRenderer/contents/0/musicPlaylistShelfRenderer/contents";
    let mut playlist = fixture("song_list");
    let rows = list(&mut playlist, songs);
    let row = rows[0].clone();
    *rows = vec![row; PAGE_ROWS + 3];

    let mock = Mock::start([Reply::json(&page), Reply::json(&playlist)]).await;
    let page = mock.guest().album(&id()).await.unwrap();
    assert_eq!(page.tracks.len(), PAGE_ROWS + 3);
    let last = page.tracks.last().unwrap();
    assert_eq!(last.track_number, Some(203));
    assert_eq!(last.album.as_ref().unwrap().id, Some(id()));
    let asked = mock.requests()[1].json();
    let playlist_id = page.album.playlist_id.unwrap();
    assert_eq!(
      asked.str_at("browseId"),
      Some(playlist_id.browse_id().as_str())
    );
  }

  #[tokio::test]
  async fn an_uploaded_album_opens_with_its_id() {
    let mock = Mock::start([Reply::json(&fixture("doc_uploaded_album"))]).await;
    let id = AlbumId::new("FEmusic_library_privately_owned_release_detailb_po_1").unwrap();
    let page = mock.signed_in().album(&id).await.unwrap();
    assert_eq!(page.album.title, "Album 1");
    assert_eq!(page.album.artists[0].name, "Artist 1");
    assert!(page.album.artists[0].id.is_some());
    assert_eq!(page.album.year.as_deref(), Some("2015"));
    assert_eq!(page.album.thumbnails.len(), 2);
    assert_eq!(page.album.playlist_id.unwrap().as_str(), "MLPRb_po_1");
    assert_eq!(page.tracks.len(), 2);
    assert_eq!(page.tracks[0].kind, TrackKind::Upload);
    assert_eq!(page.tracks[0].artists, page.album.artists);
    assert_eq!(page.duration, Duration::from_secs(423));
    assert_eq!(page.saved, None);
    let request = &mock.requests()[0];
    assert_eq!(request.json().str_at("browseId"), Some(id.as_str()));
    assert!(request.header("authorization").is_some());
  }

  #[tokio::test]
  async fn a_missing_album_is_not_found_and_an_unknown_page_is_an_error() {
    let result = open(&json!({ "microformat": {} })).await;
    assert!(matches!(result, Err(Error::NotFound)), "{result:?}");
    let mut page = fixture("album");
    page["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"].take();
    let result = open(&page).await;
    assert!(matches!(result, Err(Error::Shape(_))), "{result:?}");
    let mut page = fixture("album");
    page["contents"]["twoColumnBrowseResultsRenderer"]["tabs"].take();
    let result = open(&page).await;
    assert!(matches!(result, Err(Error::Shape(_))), "{result:?}");
  }

  #[tokio::test]
  async fn the_album_of_a_playlist_is_resolved_from_its_address() {
    let answer =
      |id: &str| Reply::json(&json!({ "endpoint": { "browseEndpoint": { "browseId": id } } }));
    let unknown = Reply::json(&json!({}));
    let mock = Mock::start([
      answer("MPREb_a"),
      answer("FEmusic_home"),
      answer("VLPLa"),
      unknown,
    ])
    .await;
    let client = mock.guest();
    let list = PlaylistId::new("OLAK5uy_b").unwrap();
    assert_eq!(client.album_of_playlist(&list).await.unwrap(), id());
    for _ in 0..3 {
      let result = client.album_of_playlist(&list).await;
      assert!(matches!(result, Err(Error::NotFound)), "{result:?}");
    }
    let request = &mock.requests()[0];
    assert!(
      request
        .path
        .starts_with("/youtubei/v1/navigation/resolve_url?")
    );
    assert_eq!(
      request.json().str_at("url"),
      Some("https://music.youtube.com/playlist?list=OLAK5uy_b")
    );
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn a_live_album_has_songs_and_is_found_by_its_playlist() {
    let client = YtMusic::new().unwrap();
    let id = AlbumId::new("MPREb_yXhSI4FCUo6").unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let page = client.album(&id).await.unwrap();
    assert!(!page.tracks.is_empty() && !page.duration.is_zero());
    assert!(page.tracks.iter().all(|t| t.kind == TrackKind::Song));
    assert!(!page.album.artists.is_empty());
    assert_eq!(page.saved, None);
    let list = page.album.playlist_id.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(client.album_of_playlist(&list).await.unwrap(), id);
  }
}
