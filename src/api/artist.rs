use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::WatchTarget;
use super::explore::{all_items, no_content};
use crate::ids::{ChannelId, PlaylistId, VideoId};
use crate::json::Nav;
use crate::model::{Album, AlbumKind, Artist, BrowseTarget, Item, Shelf};
use crate::parse::{header_sections, section_list, shelf, thumbnails};
use crate::transport::Call;
use crate::{Error, Result, YtMusic};

/// The start of the params of a release page. The byte after the shared part is the
/// release type: 1 for albums, 2 for singles and EPs.
const ALBUM_PARAMS: &str = "ggMIegYIAR";
const SINGLE_PARAMS: &str = "ggMIegYIAh";

/// What a shelf of an artist page holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[non_exhaustive]
pub enum ArtistSection {
  /// The most played songs.
  TopSongs,
  /// Albums, without singles and EPs.
  Albums,
  /// Singles and EPs.
  Singles,
  /// Music videos.
  Videos,
  /// Videos of concerts and other live performances.
  LivePerformances,
  /// Playlists of the artist or of other users.
  Playlists,
  /// Playlists of the YouTube Music editors with songs of the artist.
  FeaturedOn,
  /// Podcast shows of the channel.
  Podcasts,
  /// Podcast episodes of the channel.
  Episodes,
  /// Similar artists.
  Related,
  /// A shelf of another kind.
  Other,
}

/// One shelf of an artist page.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ArtistShelf {
  /// The kind of the cards.
  pub section: ArtistSection,
  /// The cards. Its `more` target opens the full list.
  pub shelf: Shelf,
}

/// The page of an artist or of a user channel.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ArtistPage {
  /// The name, the picture and the size of the audience.
  pub artist: Artist,
  /// The text about the artist.
  pub description: Option<String>,
  /// The subscriber count as the server writes it.
  pub subscribers: Option<String>,
  /// `None` without a session.
  pub subscribed: Option<bool>,
  /// The channel that a subscription uses. It can differ from the page id.
  pub subscribe_id: ChannelId,
  /// Starts the songs of the artist in a random order. `None` for most user channels.
  pub shuffle: Option<WatchTarget>,
  /// Starts an endless radio from the artist. `None` for most user channels.
  pub radio: Option<WatchTarget>,
  /// The shelves in the order of the page.
  pub shelves: Vec<ArtistShelf>,
}

impl ArtistPage {
  /// The first shelf of one kind.
  pub fn shelf(&self, section: ArtistSection) -> Option<&Shelf> {
    self
      .shelves
      .iter()
      .find(|entry| entry.section == section)
      .map(|entry| &entry.shelf)
  }
}

fn header(page: &Value) -> Option<&Value> {
  let top = page.get("header").and_then(|header| {
    header
      .get("musicImmersiveHeaderRenderer")
      .or_else(|| header.get("musicVisualHeaderRenderer"))
      // An uploaded artist.
      .or_else(|| header.get("musicHeaderRenderer"))
  });
  top.or_else(|| {
    header_sections(page)
      .iter()
      .find_map(|section| section.get("musicResponsiveHeaderRenderer"))
  })
}

fn watch_target(button: Option<&Value>) -> Option<WatchTarget> {
  let endpoint = button?.at("buttonRenderer.navigationEndpoint")?;
  let watch = endpoint
    .get("watchEndpoint")
    .or_else(|| endpoint.get("watchPlaylistEndpoint"))?;
  Some(WatchTarget {
    video_id: watch.str_at("videoId").and_then(|id| VideoId::new(id).ok()),
    playlist_id: watch
      .str_at("playlistId")
      .and_then(|id| PlaylistId::new(id).ok()),
    params: watch.str_at("params").map(str::to_owned),
  })
}

/// Names a shelf by its cards and its "more" target. The English title decides only
/// between videos and live performances, which are the same cards.
fn section_of(section: &Value, shelf: &Shelf) -> ArtistSection {
  let more = shelf.more.as_ref();
  match shelf.items.first() {
    // A shelf of videos can hold cards of episodes too.
    Some(Item::Track(_)) if section.find("musicMultiRowListItemRenderer").is_some() => {
      ArtistSection::Episodes
    }
    Some(Item::Track(_)) if section.get("musicShelfRenderer").is_some() => ArtistSection::TopSongs,
    // The songs of this artist that the account saved.
    Some(Item::Track(_)) if more.is_some_and(|more| more.browse_id.starts_with("MPLA")) => {
      ArtistSection::Other
    }
    Some(Item::Track(_)) => {
      let is_playlist = more.is_some_and(|more| more.browse_id.starts_with("VL"));
      if !is_playlist && shelf.title == "Live performances" {
        ArtistSection::LivePerformances
      } else {
        ArtistSection::Videos
      }
    }
    Some(Item::Album(album)) => {
      let params = more.and_then(|more| more.params.as_deref());
      match params {
        Some(params) if params.starts_with(ALBUM_PARAMS) => ArtistSection::Albums,
        Some(params) if params.starts_with(SINGLE_PARAMS) => ArtistSection::Singles,
        _ if matches!(album.kind, AlbumKind::Single | AlbumKind::Ep) => ArtistSection::Singles,
        _ => ArtistSection::Albums,
      }
    }
    // Only the editors of the service have no link, and they make the "Featured on" lists.
    Some(Item::Playlist(list)) if list.author.as_ref().is_some_and(|by| by.id.is_some()) => {
      ArtistSection::Playlists
    }
    Some(Item::Playlist(_)) => ArtistSection::FeaturedOn,
    Some(Item::Podcast(_)) => ArtistSection::Podcasts,
    Some(Item::Artist(_)) => ArtistSection::Related,
    None => ArtistSection::Other,
  }
}

fn artist_page(id: &ChannelId, page: &Value, signed_in: bool) -> Result<ArtistPage> {
  const PART: &str = "an artist page without a header";
  let header = header(page).ok_or_else(|| no_content(page, PART))?;
  let list = section_list(page).map_or(&[][..], |list| list.list_at("contents"));
  let sections: Vec<&Value> = header_sections(page).iter().chain(list).collect();
  let subscription = header.find("subscribeButtonRenderer");
  let subscribe_id = subscription
    .and_then(|button| ChannelId::new(button.str_at("channelId")?).ok())
    .unwrap_or_else(|| id.clone());
  let subscribers = subscription.and_then(|button| {
    button
      .text_at("longSubscriberCountText")
      .or_else(|| button.text_at("subscriberCountText"))
  });
  let shelves = sections
    .iter()
    .filter_map(|section| {
      let shelf = shelf(section)?;
      Some(ArtistShelf {
        section: section_of(section, &shelf),
        shelf,
      })
    })
    .collect();
  Ok(ArtistPage {
    artist: Artist {
      id: id.clone(),
      name: header.text_at("title").ok_or(Error::Shape(PART))?,
      thumbnails: header
        .get("foregroundThumbnail")
        .or_else(|| header.get("thumbnail"))
        .map(thumbnails)
        .unwrap_or_default(),
      audience: header
        .text_at("monthlyListenerCount")
        .or_else(|| subscribers.clone()),
    },
    description: header.text_at("description").or_else(|| {
      sections
        .iter()
        .find_map(|section| section.text_at("musicDescriptionShelfRenderer.description"))
    }),
    subscribers,
    subscribed: subscription
      .filter(|_| signed_in)
      .and_then(|button| button.get("subscribed")?.as_bool()),
    subscribe_id,
    shuffle: watch_target(header.get("playButton")),
    radio: watch_target(header.get("startRadioButton")),
    shelves,
  })
}

pub(super) fn albums(items: Vec<Item>) -> Vec<Album> {
  items
    .into_iter()
    .filter_map(|item| match item {
      Item::Album(album) => Some(album),
      _ => None,
    })
    .collect()
}

impl YtMusic {
  /// The page of an artist or of a user channel.
  pub async fn artist(&self, id: &ChannelId) -> Result<ArtistPage> {
    let call = Call::read("browse", json!({ "browseId": id }));
    artist_page(id, &self.send(call).await?, self.is_signed_in())
  }

  /// All albums or singles behind the "more" target of an artist shelf. It reads at most
  /// 20 pages, so the list of an artist with more releases is not complete.
  pub async fn artist_releases(&self, more: &BrowseTarget) -> Result<Vec<Album>> {
    Ok(albums(all_items(self, more).await?))
  }

  /// Subscribes to a channel or removes the subscription. For the artist of a page, use
  /// [`ArtistPage::subscribe_id`].
  pub async fn set_subscribed(&self, id: &ChannelId, subscribed: bool) -> Result<()> {
    let endpoint = if subscribed {
      "subscription/subscribe"
    } else {
      "subscription/unsubscribe"
    };
    let body = json!({ "channelIds": [id] });
    self.change(endpoint, body).await?;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::testing::{Mock, Reply, fixture};

  const ID: &str = "UCchannel-00000000000001";

  fn id() -> ChannelId {
    ChannelId::new(ID).unwrap()
  }

  fn kinds(page: &ArtistPage) -> Vec<ArtistSection> {
    page.shelves.iter().map(|shelf| shelf.section).collect()
  }

  #[tokio::test]
  async fn an_artist_page_has_a_header_and_every_shelf() {
    let mock = Mock::start([Reply::json(&fixture("artist"))]).await;
    let page = mock.guest().artist(&id()).await.unwrap();
    assert_eq!(page.artist.id, id());
    assert!(!page.artist.name.is_empty());
    assert!(!page.artist.thumbnails.is_empty());
    assert_eq!(
      page.artist.audience.as_deref(),
      Some("213M monthly audience")
    );
    assert_eq!(page.subscribers.as_deref(), Some("5.52M subscribers"));
    assert_eq!(page.subscribed, None);
    assert_ne!(page.subscribe_id, id());
    assert!(page.description.is_some());
    let shuffle = page.shuffle.as_ref().unwrap();
    assert!(shuffle.video_id.is_some() && shuffle.params.is_some());
    let list = shuffle.playlist_id.as_ref().unwrap();
    assert!(list.as_str().starts_with("RDAO"), "{list}");
    let list = page.radio.as_ref().unwrap().playlist_id.as_ref().unwrap();
    assert!(list.as_str().starts_with("RDEM"), "{list}");
    assert_eq!(
      kinds(&page),
      [
        ArtistSection::TopSongs,
        ArtistSection::Albums,
        ArtistSection::Singles,
        ArtistSection::Videos,
        ArtistSection::LivePerformances,
        ArtistSection::FeaturedOn,
        ArtistSection::Playlists,
        ArtistSection::Related,
      ]
    );
    let songs = page.shelf(ArtistSection::TopSongs).unwrap();
    assert_eq!(songs.items.len(), 2);
    assert!(songs.more.is_some());
    assert!(page.shelf(ArtistSection::Podcasts).is_none());

    let request = &mock.requests()[0];
    assert!(request.path.starts_with("/youtubei/v1/browse?"));
    assert_eq!(request.json().str_at("browseId"), Some(ID));
    assert_eq!(request.header("authorization"), None);
  }

  #[tokio::test]
  async fn a_channel_page_has_episodes_podcasts_and_own_playlists() {
    let mock = Mock::start([Reply::json(&fixture("channel"))]).await;
    let page = mock.signed_in().artist(&id()).await.unwrap();
    assert!(!page.artist.thumbnails.is_empty());
    assert_eq!(page.artist.audience.as_deref(), Some("259 subscribers"));
    assert_eq!(page.subscribed, Some(false));
    assert_eq!(page.subscribe_id, id());
    assert_eq!((page.shuffle.as_ref(), page.radio.as_ref()), (None, None));
    assert_eq!(
      kinds(&page),
      [
        ArtistSection::Episodes,
        ArtistSection::Podcasts,
        ArtistSection::Videos,
        ArtistSection::Playlists,
      ]
    );
  }

  #[tokio::test]
  async fn the_picture_of_a_channel_is_not_its_banner() {
    let mut page = fixture("channel");
    let header = &mut page["header"]["musicVisualHeaderRenderer"];
    let picture = thumbnails(&header["foregroundThumbnail"]);
    header["thumbnail"] = json!({ "thumbnails": [{ "url": "https://example.com/banner" }] });
    let mock = Mock::start([Reply::json(&page)]).await;
    let page = mock.guest().artist(&id()).await.unwrap();
    assert_eq!(page.artist.thumbnails, picture);
  }

  #[test]
  fn a_video_shelf_can_start_with_an_episode() {
    let section = json!({ "musicCarouselShelfRenderer": { "contents": [
      { "musicTwoRowItemRenderer": {
        "title": { "runs": [{ "text": "One" }] },
        "navigationEndpoint": { "browseEndpoint": {
          "browseId": "MPEDvideo-00001",
          "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
            "pageType": "MUSIC_PAGE_TYPE_NON_MUSIC_AUDIO_TRACK_PAGE"
          } }
        } }
      } }
    ] } });
    let shelf = shelf(&section).unwrap();
    let section = section_of(&section, &shelf);
    assert_eq!(section, ArtistSection::Videos);
  }

  #[tokio::test]
  async fn a_two_column_page_gives_the_same_shelves() {
    let mut page = fixture("channel");
    let tabs = page["contents"]["singleColumnBrowseResultsRenderer"].take();
    page["contents"] = json!({ "twoColumnBrowseResultsRenderer": tabs });
    let mock = Mock::start([Reply::json(&page)]).await;
    let page = mock.guest().artist(&id()).await.unwrap();
    assert_eq!(page.shelves.len(), 4);
  }

  #[test]
  fn a_channel_can_show_the_playlists_of_others() {
    let section = json!({ "musicCarouselShelfRenderer": { "contents": [
      { "musicTwoRowItemRenderer": {
        "title": { "runs": [{ "text": "One" }] },
        "subtitle": { "runs": [{ "text": "Playlist" }, { "text": " • " }, {
          "text": "Other",
          "navigationEndpoint": { "browseEndpoint": {
            "browseId": "UCother",
            "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
              "pageType": "MUSIC_PAGE_TYPE_USER_CHANNEL"
            } }
          } }
        }] },
        "navigationEndpoint": { "browseEndpoint": {
          "browseId": "VLPLa",
          "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
            "pageType": "MUSIC_PAGE_TYPE_PLAYLIST"
          } }
        } }
      } }
    ] } });
    let shelf = shelf(&section).unwrap();
    let section = section_of(&section, &shelf);
    assert_eq!(section, ArtistSection::Playlists);
  }

  #[test]
  fn the_saved_songs_of_the_account_are_not_a_video_shelf() {
    let section = json!({ "musicCarouselShelfRenderer": {
      "header": { "musicCarouselShelfBasicHeaderRenderer": {
        "moreContentButton": { "buttonRenderer": { "navigationEndpoint": {
          "browseEndpoint": { "browseId": "MPLAUCa", "params": "p" }
        } } }
      } },
      "contents": [{ "musicTwoRowItemRenderer": {
        "title": { "runs": [{ "text": "One" }] },
        "navigationEndpoint": { "watchEndpoint": { "videoId": "video-00001" } }
      } }]
    } });
    let shelf = shelf(&section).unwrap();
    let section = section_of(&section, &shelf);
    assert_eq!(section, ArtistSection::Other);
  }

  #[test]
  fn releases_are_told_apart_without_a_title() {
    let shelf = |params: Option<&str>, subtitle: &str| {
      let more = params.map(|params| {
        json!({ "buttonRenderer": { "navigationEndpoint": { "browseEndpoint": {
          "browseId": "MPADUCa", "params": params
        } } } })
      });
      shelf(&json!({ "musicCarouselShelfRenderer": {
        "header": { "musicCarouselShelfBasicHeaderRenderer": {
          "title": { "runs": [{ "text": "Veröffentlichungen" }] },
          "moreContentButton": more,
        } },
        "contents": [{ "musicTwoRowItemRenderer": {
          "title": { "runs": [{ "text": "One" }] },
          "subtitle": { "runs": [{ "text": subtitle }] },
          "navigationEndpoint": { "browseEndpoint": {
            "browseId": "MPREb_a",
            "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
              "pageType": "MUSIC_PAGE_TYPE_ALBUM"
            } }
          } }
        } }]
      } }))
      .unwrap()
    };
    let section = |shelf: &Shelf| section_of(&Value::Null, shelf);
    let albums = shelf(Some("ggMIegYIARoCAQI%3D"), "2025");
    assert_eq!(section(&albums), ArtistSection::Albums);
    let singles = shelf(Some("ggMIegYIAhoCAQI%3D"), "2025");
    assert_eq!(section(&singles), ArtistSection::Singles);
    assert_eq!(section(&shelf(None, "2025")), ArtistSection::Albums);
    assert_eq!(section(&shelf(None, "EP")), ArtistSection::Singles);
  }

  #[tokio::test]
  async fn an_uploaded_artist_opens_with_its_id() {
    let mock = Mock::start([Reply::json(&fixture("doc_uploaded_artist"))]).await;
    let id = ChannelId::new("FEmusic_library_privately_owned_artist_detaila_po_1").unwrap();
    let page = mock.signed_in().artist(&id).await.unwrap();
    assert_eq!(page.artist.name, "Artist 1");
    assert_eq!(page.subscribed, None);
    let [Item::Track(first), Item::Track(_)] = page.shelves[0].shelf.items.as_slice() else {
      panic!("{:?}", page.shelves);
    };
    assert_eq!(first.title, "Song 1");
    assert!(first.available);
    let request = &mock.requests()[0];
    assert_eq!(request.json().str_at("browseId"), Some(id.as_str()));
  }

  #[tokio::test]
  async fn a_missing_artist_is_not_found_and_an_unknown_page_is_an_error() {
    let missing = json!({ "microformat": {} });
    let unknown = json!({ "contents": { "otherRenderer": {} } });
    let mock = Mock::start([Reply::json(&missing), Reply::json(&unknown)]).await;
    let client = mock.guest();
    let result = client.artist(&id()).await;
    assert!(matches!(result, Err(Error::NotFound)), "{result:?}");
    let result = client.artist(&id()).await;
    assert!(matches!(result, Err(Error::Shape(_))), "{result:?}");
  }

  #[tokio::test]
  async fn the_releases_of_an_artist_are_read_to_the_end() {
    let mut last = fixture("releases_next");
    let grid = &mut last["continuationContents"]["gridContinuation"];
    grid["continuations"].take();
    grid["items"]
      .as_array_mut()
      .unwrap()
      .insert(1, json!({ "musicTwoRowItemRenderer": {} }));
    let replies = ["releases", "releases_next"].map(|name| Reply::json(&fixture(name)));
    let mock = Mock::start(replies.into_iter().chain([Reply::json(&last)])).await;
    let more = BrowseTarget::new("MPADUCa", Some("p%3D".to_owned()));
    let albums = mock.guest().artist_releases(&more).await.unwrap();
    assert_eq!(albums.len(), 6);
    assert!(albums.iter().all(|album| album.kind == AlbumKind::Single));
    assert!(albums[0].playlist_id.is_some());
    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].json().str_at("params"), Some("p%3D"));
    assert!(requests[2].json().str_at("continuation").is_some());
  }

  #[tokio::test]
  async fn a_release_list_without_an_end_stops() {
    let (first, next) = (fixture("releases"), fixture("releases_next"));
    let mock = Mock::with(move |request| {
      let is_next = request.json().get("continuation").is_some();
      Reply::json(if is_next { &next } else { &first })
    })
    .await;
    let more = BrowseTarget::new("MPADUCa", None);
    let albums = mock.guest().artist_releases(&more).await.unwrap();
    assert_eq!(mock.requests().len(), 20);
    assert_eq!(albums.len(), 40);
  }

  #[tokio::test]
  async fn a_subscription_is_changed_with_the_channel_id() {
    let mock = Mock::with(|_| Reply::json(&json!({}))).await;
    let client = mock.signed_in();
    client.set_subscribed(&id(), true).await.unwrap();
    client.set_subscribed(&id(), false).await.unwrap();
    let requests = mock.requests();
    assert!(
      requests[0]
        .path
        .starts_with("/youtubei/v1/subscription/subscribe?")
    );
    assert!(
      requests[1]
        .path
        .starts_with("/youtubei/v1/subscription/unsubscribe?")
    );
    assert_eq!(requests[0].json()["channelIds"], json!([ID]));
    assert!(requests[0].header("authorization").is_some());

    let result = mock.guest().set_subscribed(&id(), true).await;
    assert!(matches!(result, Err(Error::SignInRequired)));
    assert_eq!(mock.requests().len(), 2);
  }

  #[tokio::test]
  async fn a_refused_subscription_does_not_ask_for_a_sign_in() {
    let menu = Reply::json(&fixture("doc_account_menu"));
    let mock = Mock::start([Reply::new(401, "{}"), menu]).await;
    let result = mock.signed_in().set_subscribed(&id(), true).await;
    assert!(matches!(result, Err(Error::Rejected)));
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn a_live_artist_has_songs_and_releases() {
    let client = YtMusic::new().unwrap();
    let id = ChannelId::new("UCr_iyUANcn9OX_yy9piYoLw").unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let page = client.artist(&id).await.unwrap();
    assert!(!page.artist.name.is_empty());
    assert!(page.shuffle.is_some() && page.radio.is_some());
    assert!(page.shelf(ArtistSection::TopSongs).is_some());
    let shelf = page.shelf(ArtistSection::Albums).unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let albums = client.artist_releases(shelf.more.as_ref().unwrap()).await;
    assert!(albums.unwrap().len() > shelf.items.len());
  }
}
