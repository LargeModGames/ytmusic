use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::library::{is_empty_notice, sections, selected_tab};
use crate::ids::{ChannelId, PlaylistId, SetVideoId, VideoId};
use crate::json::Nav;
use crate::model::{ArtistRef, Continuation, Page, Playlist, Privacy, Track};
use crate::parse::{details, header_sections, responsive_track, thumbnails};
use crate::transport::{Access, Call};
use crate::{Error, Result, YtMusic};

/// True for the liked songs, the saved episodes and the new episodes of an account.
fn is_account_list(id: &PlaylistId) -> bool {
  matches!(id.as_str(), "LM" | "SE" | "RDPN")
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlaylistPage {
  /// The title is empty for a podcast show, because its page has no header.
  pub playlist: Playlist,
  /// True when the signed-in account can edit the playlist.
  pub owned: bool,
  pub collaborative: bool,
  /// `None` for a playlist of another account.
  pub privacy: Option<Privacy>,
  /// True when the account saved a playlist of another account. `None` without a session.
  pub saved: Option<bool>,
  /// Entries without a video stay in the list, so each row keeps its position.
  pub tracks: Page<Track>,
}

/// What an add does with a song that is already in the playlist.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Duplicates {
  /// The server refuses the whole edit.
  #[default]
  Refuse,
  Allow,
}

/// One change of a playlist. A call applies its edits in order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaylistEdit {
  Add {
    video: VideoId,
    duplicates: Duplicates,
  },
  /// Removes one entry. Other entries of the same video stay.
  Remove {
    entry: SetVideoId,
    video: VideoId,
  },
  /// Moves an entry before another one, or to the end.
  Move {
    entry: SetVideoId,
    before: Option<SetVideoId>,
  },
  Rename(String),
  Describe(String),
  SetPrivacy(Privacy),
}

/// The identity that the server gave to an added entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddedEntry {
  pub video: VideoId,
  pub entry: SetVideoId,
}

fn privacy_name(privacy: Privacy) -> &'static str {
  match privacy {
    Privacy::Public => "PUBLIC",
    Privacy::Unlisted => "UNLISTED",
    Privacy::Private => "PRIVATE",
  }
}

fn read_privacy(name: &str) -> Option<Privacy> {
  [Privacy::Public, Privacy::Unlisted, Privacy::Private]
    .into_iter()
    .find(|privacy| privacy_name(*privacy) == name)
}

/// The account behind the small pictures of the header.
fn read_author(header: &Value) -> Option<ArtistRef> {
  let owner = header.at("facepile.avatarStackViewModel")?;
  let channel =
    owner.str_at("rendererContext.commandContext.onTap.innertubeCommand.browseEndpoint.browseId");
  Some(ArtistRef {
    name: owner.str_at("text.content")?.to_owned(),
    id: channel.and_then(|id| ChannelId::new(id).ok()),
  })
}

/// The "save" button names the action of its next click.
fn read_saved(header: &Value) -> Option<bool> {
  header.list_at("buttons").iter().find_map(|button| {
    let button = button.at("toggleButtonRenderer")?;
    let toggled = button.at("isToggled") == Some(&Value::Bool(true));
    match button.str_at("defaultServiceEndpoint.likeEndpoint.status")? {
      "LIKE" => Some(toggled),
      "INDIFFERENT" => Some(!toggled),
      _ => None,
    }
  })
}

/// An entry that cannot be read. It keeps its position and the ids that an edit needs.
fn unreadable(row: &Value) -> Track {
  let ids = row
    .at("musicResponsiveListItemRenderer.playlistItemData")
    .unwrap_or(&Value::Null);
  let video_id = ids.str_at("videoId");
  let set_video_id = ids.str_at("playlistSetVideoId");
  Track {
    video_id: video_id.and_then(|id| VideoId::new(id).ok()),
    set_video_id: set_video_id.and_then(|id| SetVideoId::new(id).ok()),
    ..Track::default()
  }
}

fn read_tracks(rows: &[Value]) -> Result<Page<Track>> {
  const PAGE: &str = "CONTINUATION_REQUEST_TYPE_BROWSE";
  let (more, entries): (Vec<&Value>, Vec<&Value>) = rows
    .iter()
    .partition(|row| row.at("continuationItemRenderer").is_some());
  let is_known = |row: &&Value| row.at("musicResponsiveListItemRenderer").is_some();
  if !entries.is_empty() && !entries.iter().any(is_known) {
    return Err(Error::Shape("playlist entries"));
  }
  let next = match more.last() {
    Some(row) => {
      let commands = row.find_all("continuationCommand");
      let token = commands
        .iter()
        .filter(|command| command.str_at("request").is_none_or(|kind| kind == PAGE))
        .find_map(|command| command.str_at("token"));
      // Without the token, the list would look complete.
      let token = token.ok_or(Error::Shape("playlist continuation"))?;
      Some(Continuation::from_token(token))
    }
    None => None,
  };
  let read = |row: &Value| responsive_track(row.at("musicResponsiveListItemRenderer")?);
  Ok(Page {
    items: entries
      .into_iter()
      .map(|row| read(row).unwrap_or_else(|| unreadable(row)))
      .collect(),
    next,
  })
}

/// The rows of the page. The `continuations` next to the shelf are suggestions, not tracks.
fn first_rows<'a>(id: &PlaylistId, answer: &'a Value) -> Result<&'a [Value]> {
  // The server answers a missing, private or just created playlist without contents.
  let contents = answer.at("contents").ok_or(Error::NotFound)?;
  let shelf = contents
    .list_at("twoColumnBrowseResultsRenderer.secondaryContents.sectionListRenderer.contents")
    .iter()
    .find_map(|section| section.at("musicPlaylistShelfRenderer"));
  match shelf {
    Some(shelf) => Ok(shelf.list_at("contents")),
    None
      if is_account_list(id)
        && selected_tab(answer).is_ok_and(|list| sections(list).any(is_empty_notice)) =>
    {
      Ok(&[])
    }
    None => Err(Error::Shape("playlist tracks")),
  }
}

fn read_page(id: &PlaylistId, answer: &Value) -> Result<PlaylistPage> {
  let tracks = read_tracks(first_rows(id, answer)?)?;
  let sections = header_sections(answer);
  let own = sections
    .iter()
    .find_map(|section| section.at("musicEditablePlaylistDetailHeaderRenderer"));
  let header = match own {
    Some(own) => own.at("header.musicResponsiveHeaderRenderer"),
    None => sections
      .iter()
      .find_map(|section| section.at("musicResponsiveHeaderRenderer")),
  };
  if header.is_none() && !sections.is_empty() {
    return Err(Error::Shape("playlist header"));
  }
  let header = header.unwrap_or(&Value::Null);
  let collaboration = header
    .at("facepile")
    .and_then(|faces| faces.find("showEngagementPanelEndpoint"))
    .and_then(|panel| panel.str_at("identifier.tag"));
  Ok(PlaylistPage {
    playlist: Playlist {
      id: id.clone(),
      title: header.text_at("title").unwrap_or_default(),
      author: read_author(header),
      description: header.text_at("description.musicDescriptionShelfRenderer.description"),
      track_count: details(header.list_at("secondSubtitle.runs")).track_count(),
      thumbnails: header.at("thumbnail").map(thumbnails).unwrap_or_default(),
      owned: Some(own.is_some()),
    },
    owned: own.is_some(),
    collaborative: collaboration == Some("PAplaylist_collaborate"),
    privacy: own
      .and_then(|own| own.str_at("editHeader.musicPlaylistEditHeaderRenderer.privacy"))
      .and_then(read_privacy),
    saved: read_saved(header),
    tracks,
  })
}

impl YtMusic {
  /// The header and the first page of tracks. `PlaylistId::liked_songs()` works too.
  pub async fn playlist(&self, id: &PlaylistId) -> Result<PlaylistPage> {
    let body = json!({ "browseId": id.browse_id() });
    let call = if is_account_list(id) {
      Call::account("browse", body)
    } else {
      Call::read("browse", body)
    };
    match read_page(id, &self.send(call).await?) {
      // A dead session gets the same answer for a private playlist.
      Err(Error::NotFound) if self.is_signed_in() => Err(self.or_signed_out(Error::NotFound).await),
      page => page,
    }
  }

  pub async fn playlist_next(&self, next: &Continuation) -> Result<Page<Track>> {
    let answer = self
      .send_continuation("browse", next.as_str(), Access::Optional)
      .await?;
    let rows = answer
      .list_at("onResponseReceivedActions")
      .iter()
      .find_map(|action| action.at("appendContinuationItemsAction"))
      .ok_or(Error::Shape("next playlist page"))?;
    read_tracks(rows.list_at("continuationItems"))
  }

  pub async fn create_playlist(
    &self,
    _title: &str,
    _description: &str,
    _privacy: Privacy,
    _videos: &[VideoId],
  ) -> Result<PlaylistId> {
    todo!()
  }

  pub async fn delete_playlist(&self, _id: &PlaylistId) -> Result<()> {
    todo!()
  }

  pub async fn edit_playlist(
    &self,
    _id: &PlaylistId,
    _edits: &[PlaylistEdit],
  ) -> Result<Vec<AddedEntry>> {
    todo!()
  }
}

#[cfg(test)]
mod tests {
  use std::time::Duration;

  use super::*;
  use crate::api::library::tests::without_pace;
  use crate::testing::{fixture, Mock, Reply};

  fn list() -> PlaylistId {
    PlaylistId::new("PLgym").unwrap()
  }

  fn video(id: &str) -> VideoId {
    VideoId::new(id).unwrap()
  }

  fn entry(id: &str) -> SetVideoId {
    SetVideoId::new(id).unwrap()
  }

  fn menu() -> Reply {
    Reply::json(&fixture("doc_account_menu"))
  }

  #[tokio::test]
  async fn a_guest_reads_a_public_playlist_without_its_suggestions() {
    let mock = Mock::start([Reply::json(&fixture("playlist"))]).await;
    let id = PlaylistId::new("PLlist-00000001").unwrap();
    let page = mock.guest().playlist(&id).await.unwrap();
    assert_eq!(page.playlist.id, id);
    assert_eq!(page.playlist.title, "Text 17");
    assert_eq!(page.playlist.track_count, Some(18));
    assert_eq!(page.playlist.thumbnails.len(), 2);
    let author = page.playlist.author.unwrap();
    assert_eq!(author.name, "Text 18");
    assert_eq!(author.id.unwrap().as_str(), "UCchannel-00000000000002");
    assert_eq!((page.owned, page.playlist.owned), (false, Some(false)));
    assert_eq!((page.privacy, page.saved), (None, None));
    assert!(!page.collaborative);

    assert_eq!(page.tracks.items.len(), 2);
    assert_eq!(page.tracks.next, None);
    let track = &page.tracks.items[0];
    assert_eq!(track.video_id, Some(video("video-00001")));
    assert_eq!(track.set_video_id, Some(entry("SET0000000000001")));
    assert_eq!(track.duration, Some(Duration::from_secs(291)));
    assert!(track.available && track.album.is_some());

    let request = &mock.requests()[0];
    assert_eq!(request.path, "/youtubei/v1/browse?prettyPrint=false");
    assert_eq!(request.json().str_at("browseId"), Some("VLPLlist-00000001"));
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("cookie"), Some("SOCS=CAI"));
  }

  #[tokio::test]
  async fn the_next_page_continues_with_its_token() {
    let mock = Mock::start([Reply::json(&fixture("playlist_next"))]).await;
    let token = Continuation::from_token("tracks-2");
    let page = mock.guest().playlist_next(&token).await.unwrap();
    assert_eq!(page.items.len(), 2);
    assert!(page.items.iter().all(|t| t.set_video_id.is_some()));
    assert_eq!(page.next, Some(Continuation::from_token("token-3")));
    let body = mock.requests()[0].json();
    assert_eq!(body.str_at("continuation"), Some("tracks-2"));
    assert_eq!(body.at("browseId"), None);
  }

  #[tokio::test]
  async fn an_own_playlist_keeps_the_position_of_each_entry() {
    let mock = Mock::start([Reply::json(&fixture("doc_playlist_owned"))]).await;
    let page = mock.signed_in().playlist(&list()).await.unwrap();
    assert!(page.owned && !page.collaborative);
    assert_eq!(page.privacy, Some(Privacy::Private));
    assert_eq!(page.saved, None);
    assert_eq!(page.playlist.description.as_deref(), Some("Loud songs"));
    assert_eq!(page.playlist.track_count, Some(105));
    let rows: Vec<_> = page
      .tracks
      .items
      .iter()
      .map(|t| {
        (
          t.set_video_id.as_ref().unwrap().as_str(),
          t.video_id.as_ref().map(VideoId::as_str),
          t.available,
          t.duration.map(|d| d.as_secs()),
        )
      })
      .collect();
    assert_eq!(
      rows,
      [
        ("SET1", Some("vidA"), true, Some(181)),
        ("SET2", Some("vidA"), true, Some(181)),
        ("SET3", None, false, None),
        ("SET4", Some("vidC"), false, Some(34)),
        ("SET5", Some("vidD"), true, None),
        ("SET6", Some("vidE"), false, None),
      ]
    );
    assert_eq!(page.tracks.next, Some(Continuation::from_token("tracks-2")));
  }

  #[tokio::test]
  async fn the_header_tells_a_saved_and_a_shared_playlist() {
    let mut page = fixture("playlist");
    let header = &mut page["contents"]["twoColumnBrowseResultsRenderer"]["tabs"][0]["tabRenderer"]
      ["content"]["sectionListRenderer"]["contents"][0]["musicResponsiveHeaderRenderer"];
    header["facepile"] = json!({ "avatarStackViewModel": { "rendererContext": {
      "commandContext": { "onTap": { "innertubeCommand": { "showEngagementPanelEndpoint": {
        "identifier": { "tag": "PAplaylist_collaborate" },
      } } } },
    } } });
    let mut answers = Vec::new();
    for (next_click, toggled) in [("LIKE", false), ("LIKE", true), ("INDIFFERENT", false)] {
      let header = &mut page["contents"]["twoColumnBrowseResultsRenderer"]["tabs"][0]
        ["tabRenderer"]["content"]["sectionListRenderer"]["contents"][0]
        ["musicResponsiveHeaderRenderer"];
      header["buttons"] = json!([{ "toggleButtonRenderer": {
        "isToggled": toggled,
        "defaultServiceEndpoint": { "likeEndpoint": { "status": next_click } },
      } }]);
      answers.push(Reply::json(&page));
    }
    let mock = Mock::start(answers).await;
    let client = mock.signed_in();
    for saved in [false, true, true] {
      let page = client.playlist(&list()).await.unwrap();
      assert_eq!(page.saved, Some(saved));
      assert!(page.collaborative);
      assert_eq!(page.playlist.author, None);
    }
  }

  #[tokio::test]
  async fn a_page_without_contents_is_not_found_and_an_unknown_one_is_an_error() {
    let missing = json!({ "microformat": { "microformatDataRenderer": { "noindex": true } } });
    let mock = Mock::start([
      Reply::json(&missing),
      Reply::json(&json!({ "contents": { "newPageRenderer": {} } })),
      Reply::json(&json!({})),
    ])
    .await;
    let guest = mock.guest();
    assert!(matches!(
      guest.playlist(&list()).await,
      Err(Error::NotFound)
    ));
    assert!(matches!(
      guest.playlist(&list()).await,
      Err(Error::Shape(_))
    ));
    let next = Continuation::from_token("x");
    assert!(matches!(
      guest.playlist_next(&next).await,
      Err(Error::Shape(_))
    ));

    let guest_menu = json!({ "actions": [{ "openPopupAction": { "popup": {
      "multiPageMenuRenderer": { "sections": [] },
    } } }] });
    let mock = Mock::start([
      Reply::json(&missing),
      menu(),
      Reply::json(&missing),
      Reply::json(&guest_menu),
    ])
    .await;
    let client = mock.signed_in();
    assert!(matches!(
      client.playlist(&list()).await,
      Err(Error::NotFound)
    ));
    let result = client.playlist(&list()).await;
    assert!(matches!(result, Err(Error::SessionExpired)));
  }

  #[tokio::test]
  async fn an_empty_playlist_and_a_page_without_a_header_are_read() {
    let mut page = fixture("doc_playlist_owned");
    let columns = &mut page["contents"]["twoColumnBrowseResultsRenderer"];
    let section = &mut columns["secondaryContents"]["sectionListRenderer"]["contents"][0];
    *section = json!({ "musicPlaylistShelfRenderer": { "emptyState": { "messageRenderer": {} } } });
    let empty = Reply::json(&page);
    let columns = &mut page["contents"]["twoColumnBrowseResultsRenderer"];
    columns["tabs"] = json!([{ "tabRenderer": { "content": { "sectionListRenderer": {} } } }]);
    let podcast = Reply::json(&page);
    let columns = &mut page["contents"]["twoColumnBrowseResultsRenderer"];
    columns["tabs"][0]["tabRenderer"]["content"]["sectionListRenderer"] =
      json!({ "contents": [{ "newHeaderRenderer": {} }] });
    let unknown = Reply::json(&page);
    let mock = Mock::start([empty, podcast, unknown]).await;
    let client = mock.signed_in();
    let page = client.playlist(&list()).await.unwrap();
    assert_eq!((page.owned, page.tracks), (true, Page::default()));
    let page = client.playlist(&list()).await.unwrap();
    assert_eq!((page.owned, page.playlist.title.as_str()), (false, ""));
    let result = client.playlist(&list()).await;
    assert!(matches!(result, Err(Error::Shape(_))));
  }

  #[tokio::test]
  async fn a_lost_continuation_or_unknown_entries_do_not_look_like_a_full_list() {
    let page = |items: Value| {
      Reply::json(&json!({ "onResponseReceivedActions": [
        { "appendContinuationItemsAction": { "continuationItems": items } },
      ] }))
    };
    let mock = Mock::start([
      page(json!([])),
      page(json!([{ "continuationItemRenderer": { "newEndpoint": {} } }])),
      page(json!([{ "newRowRenderer": {} }])),
    ])
    .await;
    let guest = mock.guest();
    let next = Continuation::from_token("x");
    assert_eq!(guest.playlist_next(&next).await.unwrap(), Page::default());
    for _ in 0..2 {
      let result = guest.playlist_next(&next).await;
      assert!(matches!(result, Err(Error::Shape(_))));
    }
  }

  #[tokio::test]
  async fn liked_songs_need_a_session() {
    let mock = Mock::start([Reply::json(&fixture("doc_playlist_owned"))]).await;
    let liked = PlaylistId::liked_songs();
    let result = mock.guest().playlist(&liked).await;
    assert!(matches!(result, Err(Error::SignInRequired)));
    assert!(mock.requests().is_empty());
    mock.signed_in().playlist(&liked).await.unwrap();
    assert_eq!(mock.requests()[0].json().str_at("browseId"), Some("VLLM"));
  }

  #[tokio::test]
  async fn sixty_pages_of_a_playlist_keep_their_order() {
    const PAGES: usize = 60;
    const ROWS: usize = 100;
    let mock = Mock::with(|request| {
      let body = request.json();
      let page: usize = body
        .str_at("continuation")
        .map_or(0, |t| t.parse().unwrap());
      let mut rows: Vec<Value> = (page * ROWS..(page + 1) * ROWS)
        .map(|n| {
          let ids = json!({ "videoId": "same", "playlistSetVideoId": format!("SET{n}") });
          let title = json!({ "text": { "runs": [{ "text": "Song" }] } });
          json!({ "musicResponsiveListItemRenderer": {
            "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": title }],
            "playlistItemData": ids,
          } })
        })
        .collect();
      if page + 1 < PAGES {
        let command = json!({ "token": (page + 1).to_string() });
        let endpoint = json!({ "continuationCommand": command });
        rows.push(json!({ "continuationItemRenderer": { "continuationEndpoint": endpoint } }));
      }
      if page > 0 {
        let items = json!({ "continuationItems": rows });
        let actions = json!([{ "appendContinuationItemsAction": items }]);
        return Reply::json(&json!({ "onResponseReceivedActions": actions }));
      }
      let mut first = fixture("doc_playlist_owned");
      first["contents"]["twoColumnBrowseResultsRenderer"]["secondaryContents"]
        ["sectionListRenderer"]["contents"][0]["musicPlaylistShelfRenderer"]["contents"] =
        json!(rows);
      Reply::json(&first)
    })
    .await;
    let client = without_pace(mock.signed_in());
    let mut page = client.playlist(&list()).await.unwrap().tracks;
    let mut tracks = page.items;
    while let Some(next) = page.next {
      page = client.playlist_next(&next).await.unwrap();
      tracks.append(&mut page.items);
    }
    assert_eq!(mock.requests().len(), PAGES);
    assert_eq!(tracks.len(), PAGES * ROWS);
    assert!(tracks
      .iter()
      .enumerate()
      .all(|(n, track)| track.set_video_id == Some(entry(&format!("SET{n}")))));
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn a_live_playlist_gives_two_pages() {
    let client = YtMusic::new().unwrap();
    let id = PlaylistId::new("PL2HEDIx6Li8j_jT8JI90WmXeQ657UUKSH").unwrap();
    let page = client.playlist(&id).await.unwrap();
    assert!(!page.playlist.title.is_empty() && page.playlist.author.is_some());
    assert!(page.playlist.track_count > Some(200));
    assert_eq!((page.owned, page.saved, page.privacy), (false, None, None));
    let next = client.playlist_next(&page.tracks.next.unwrap()).await;
    let next = next.unwrap();
    for tracks in [&page.tracks.items, &next.items] {
      assert_eq!(tracks.len(), 100);
      assert!(tracks.iter().all(|t| t.set_video_id.is_some()));
      assert!(tracks.iter().any(|t| t.duration.is_some()));
    }
    assert!(next.next.is_some());
    let missing = PlaylistId::new("PLthisdoesnotexist0000000000000000").unwrap();
    let missing = client.playlist(&missing).await;
    assert!(matches!(missing, Err(Error::NotFound)));
  }
}
