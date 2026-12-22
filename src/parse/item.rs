use serde_json::{Value, json};

use super::{Details, browse_target, details, page_type, thumbnails};
use crate::ids::{AlbumId, ChannelId, PlaylistId, SetVideoId, VideoId};
use crate::json::Nav;
use crate::model::{
  Album, AlbumKind, Artist, BrowseTarget, Item, LibraryState, LikeStatus, Playlist, Podcast, Shelf,
  Track, TrackKind,
};

fn track_kind(watch: Option<&Value>) -> TrackKind {
  let kind = watch.and_then(|w| {
    w.str_at("watchEndpointMusicSupportedConfigs.watchEndpointMusicConfig.musicVideoType")
  });
  match kind.map(|k| k.strip_prefix("MUSIC_VIDEO_TYPE_").unwrap_or(k)) {
    Some("ATV") => TrackKind::Song,
    Some("PRIVATELY_OWNED_TRACK") => TrackKind::Upload,
    Some("PODCAST_EPISODE") => TrackKind::Episode,
    Some("OMV" | "UGC" | "OFFICIAL_SOURCE_MUSIC" | "SHOULDER") => TrackKind::Video,
    _ => TrackKind::Unknown,
  }
}

fn is_explicit(row: &Value, badges: &str) -> bool {
  row.list_at(badges).iter().any(|badge| {
    badge.str_at("musicInlineBadgeRenderer.icon.iconType") == Some("MUSIC_EXPLICIT_BADGE")
  })
}

/// The like button of a guest opens a sign-in dialog, and its status means nothing.
fn like_status(row: &Value) -> Option<LikeStatus> {
  let button = row.find("likeButtonRenderer")?;
  if button.at("likeCommand.modalEndpoint").is_some() {
    return None;
  }
  match button.str_at("likeStatus")? {
    "LIKE" => Some(LikeStatus::Liked),
    "DISLIKE" => Some(LikeStatus::Disliked),
    "INDIFFERENT" => Some(LikeStatus::Indifferent),
    _ => None,
  }
}

/// The menu of a queue row offers to remove a like. It does not tell a dislike from no rating.
fn liked_by_menu(row: &Value) -> Option<LikeStatus> {
  let action = row
    .list_at("menu.menuRenderer.items")
    .iter()
    .find_map(|item| {
      let toggle = item.at("toggleMenuServiceItemRenderer")?;
      let toggled = toggle.at("isToggled").and_then(Value::as_bool) == Some(true);
      let side = if toggled {
        "toggledServiceEndpoint"
      } else {
        "defaultServiceEndpoint"
      };
      toggle.at(side)?.str_at("likeEndpoint.status")
    })?;
  (action == "INDIFFERENT").then_some(LikeStatus::Liked)
}

/// The menu entry that adds the song to the library or removes it.
fn library_state(row: &Value) -> Option<LibraryState> {
  const NOT_SAVED: [&str; 2] = ["LIBRARY_ADD", "BOOKMARK_BORDER"];
  const SAVED: [&str; 3] = ["LIBRARY_REMOVE", "LIBRARY_SAVED", "BOOKMARK"];
  let token = |toggle: &Value, side: &str| {
    toggle
      .str_at(&format!("{side}.feedbackEndpoint.feedbackToken"))
      .map(str::to_owned)
  };
  row
    .list_at("menu.menuRenderer.items")
    .iter()
    .find_map(|item| {
      let toggle = item.at("toggleMenuServiceItemRenderer")?;
      let icon = toggle.str_at("defaultIcon.iconType")?;
      let first = token(toggle, "defaultServiceEndpoint")?;
      let second = token(toggle, "toggledServiceEndpoint");
      let toggled = toggle.at("isToggled").and_then(Value::as_bool) == Some(true);
      if NOT_SAVED.contains(&icon) {
        Some(LibraryState {
          in_library: toggled,
          add_token: Some(first),
          remove_token: second,
        })
      } else if SAVED.contains(&icon) {
        Some(LibraryState {
          in_library: !toggled,
          add_token: second,
          remove_token: Some(first),
        })
      } else {
        None
      }
    })
}

fn menu_service<'a>(row: &'a Value, endpoint: &str) -> Option<&'a Value> {
  row
    .list_at("menu.menuRenderer.items")
    .iter()
    .find_map(|item| {
      item
        .at("menuServiceItemRenderer.serviceEndpoint")?
        .at(endpoint)
    })
}

/// Other menu entries, such as "not interested", carry a feedback token too.
fn history_token(row: &Value) -> Option<String> {
  row
    .list_at("menu.menuRenderer.items")
    .iter()
    .filter_map(|item| item.at("menuServiceItemRenderer"))
    .find(|entry| entry.str_at("icon.iconType") == Some("REMOVE_FROM_HISTORY"))?
    .str_at("serviceEndpoint.feedbackEndpoint.feedbackToken")
    .map(str::to_owned)
}

/// The "view credits" entry names the song version of a row that plays a video.
fn credited_song(row: &Value) -> Option<VideoId> {
  row
    .list_at("menu.menuRenderer.items")
    .iter()
    .find_map(|item| {
      let id =
        item.str_at("menuNavigationItemRenderer.navigationEndpoint.browseEndpoint.browseId")?;
      VideoId::new(id.strip_prefix("MPTC")?).ok()
    })
}

fn column(row: &Value, index: usize) -> &[Value] {
  row.list_at(&format!(
    "flexColumns.{index}.musicResponsiveListItemFlexColumnRenderer.text.runs"
  ))
}

fn row_details(row: &Value) -> Details {
  let mut facts = details(column(row, 1));
  for index in 2..row.list_at("flexColumns").len() {
    let more = details(column(row, index));
    let has_album_link = more.album.as_ref().is_some_and(|album| album.id.is_some());
    if has_album_link {
      facts.album = more.album;
    } else if let (None, Some(name)) = (&facts.album, more.artists.first()) {
      // A text without a link after the artist column is the album of an upload.
      if name.id.is_none() {
        facts.album = Some(crate::model::AlbumRef {
          title: name.name.clone(),
          id: None,
        });
      }
    }
    facts.duration = facts.duration.or(more.duration);
    facts.statistics.extend(more.statistics);
  }
  let fixed = row.text_at("fixedColumns.0.musicResponsiveListItemFixedColumnRenderer.text");
  facts.duration = facts
    .duration
    .or_else(|| super::clock(&fixed.unwrap_or_default()));
  facts
}

/// Parses a song or video row, also one that is deleted or not available.
pub(crate) fn responsive_track(row: &Value) -> Option<Track> {
  let title = row.text_at("flexColumns.0.musicResponsiveListItemFlexColumnRenderer.text")?;
  let watch = row
    .at("overlay.musicItemThumbnailOverlayRenderer.content.musicPlayButtonRenderer.playNavigationEndpoint.watchEndpoint")
    .or_else(|| column(row, 0).first()?.at("navigationEndpoint.watchEndpoint"));
  let video_id = row
    .str_at("playlistItemData.videoId")
    .or_else(|| watch?.str_at("videoId"))
    .and_then(|id| VideoId::new(id).ok());
  let removal = menu_service(row, "playlistEditEndpoint");
  let set_video_id = row
    .str_at("playlistItemData.playlistSetVideoId")
    .or_else(|| watch?.str_at("playlistSetVideoId"))
    .or_else(|| {
      removal?
        .list_at("actions")
        .iter()
        .find_map(|action| action.str_at("setVideoId"))
    })
    .and_then(|id| SetVideoId::new(id).ok());
  let facts = row_details(row);
  let kind = track_kind(watch);
  Some(Track {
    available: video_id.is_some() && !greyed_out(row),
    // An upload has no credits, and its own id is the only one that plays.
    video_id: match kind {
      TrackKind::Video | TrackKind::Unknown if row.at("index").is_some() => {
        credited_song(row).or(video_id)
      }
      _ => video_id,
    },
    title,
    artists: facts.artists,
    album: facts.album,
    duration: facts.duration,
    thumbnails: row.at("thumbnail").map(thumbnails).unwrap_or_default(),
    kind,
    explicit: is_explicit(row, "badges"),
    track_number: row.text_at("index").and_then(|n| n.trim().parse().ok()),
    set_video_id,
    like: like_status(row),
    library: library_state(row),
    plays: facts.statistics.into_iter().next(),
    history_token: history_token(row),
    upload_id: row
      .at("menu")
      .and_then(|menu| menu.find("musicDeletePrivatelyOwnedEntityCommand"))
      .and_then(|command| command.str_at("entityId"))
      .map(str::to_owned),
  })
}

/// Parses a row of a mixed list. Rows of an unknown type give `None`.
pub(crate) fn responsive_item(row: &Value) -> Option<Item> {
  let Some(endpoint) = row.at("navigationEndpoint") else {
    return responsive_track(row).map(Item::Track);
  };
  let title = row.text_at("flexColumns.0.musicResponsiveListItemFlexColumnRenderer.text")?;
  let pictures = row.at("thumbnail").map(thumbnails).unwrap_or_default();
  let Some(kind) = page_type(endpoint) else {
    // The "Shuffle all" row is not a song.
    let is_button = endpoint.at("watchPlaylistEndpoint").is_some();
    return responsive_track(row)
      .filter(|_| !is_button)
      .map(Item::Track);
  };
  let facts = row_details(row);
  card(
    kind,
    endpoint,
    title,
    facts,
    pictures,
    is_explicit(row, "badges"),
    None,
    row,
  )
}

#[allow(clippy::too_many_arguments)]
fn card(
  kind: &str,
  endpoint: &Value,
  title: String,
  facts: Details,
  thumbnails: Vec<crate::model::Thumbnail>,
  explicit: bool,
  subtitle: Option<String>,
  row: &Value,
) -> Option<Item> {
  let browse_id = endpoint.str_at("browseEndpoint.browseId")?;
  match kind {
    "ALBUM" | "AUDIOBOOK" | "LIBRARY_ALBUM" | "PRIVATELY_OWNED_RELEASE_DETAIL_PAGE" => {
      Some(Item::Album(Album {
        id: AlbumId::new(browse_id).ok()?,
        title,
        artists: facts.artists,
        kind: match facts.label.as_deref() {
          Some("Single") => AlbumKind::Single,
          Some("EP") => AlbumKind::Ep,
          Some("Audiobook") => AlbumKind::Audiobook,
          _ => AlbumKind::Album,
        },
        year: facts.year,
        thumbnails,
        explicit,
        playlist_id: play_playlist(row),
      }))
    }
    "ARTIST"
    | "AUDIOBOOK_ARTIST"
    | "USER_CHANNEL"
    | "LIBRARY_ARTIST"
    | "PRIVATELY_OWNED_ARTIST_DETAIL_PAGE" => Some(Item::Artist(Artist {
      id: ChannelId::new(browse_id).ok()?,
      name: title,
      thumbnails,
      audience: facts.statistics.into_iter().next(),
    })),
    "PLAYLIST" => Some(Item::Playlist(Playlist {
      id: PlaylistId::new(browse_id).ok()?,
      title,
      track_count: facts.track_count(),
      // A plain text on its own names the artists in the playlist.
      author: facts.artists.into_iter().next().filter(|author| {
        author.id.is_some() || facts.label.is_some() || !facts.statistics.is_empty()
      }),
      description: subtitle,
      thumbnails,
      owned: None,
    })),
    "PODCAST_SHOW_DETAIL_PAGE" => Some(Item::Podcast(Podcast {
      id: PlaylistId::new(browse_id.strip_prefix("MPSP").unwrap_or(browse_id)).ok()?,
      title,
      author: facts.artists.into_iter().next(),
      thumbnails,
    })),
    "NON_MUSIC_AUDIO_TRACK_PAGE" => Some(Item::Track(Track {
      video_id: VideoId::new(browse_id.strip_prefix("MPED").unwrap_or(browse_id)).ok(),
      title,
      artists: facts.artists,
      duration: facts.duration,
      thumbnails,
      kind: TrackKind::Episode,
      explicit,
      available: !greyed_out(row),
      ..Track::default()
    })),
    _ => None,
  }
}

/// The playlist that the play button of a card starts, or that its "save" entry names.
fn play_playlist(row: &Value) -> Option<PlaylistId> {
  let button = row.at("thumbnailOverlay").or_else(|| row.at("overlay"));
  let played = button
    .and_then(|button| {
      button.at(
        "musicItemThumbnailOverlayRenderer.content.musicPlayButtonRenderer.playNavigationEndpoint",
      )
    })
    .and_then(|endpoint| {
      endpoint
        .str_at("watchPlaylistEndpoint.playlistId")
        .or_else(|| endpoint.str_at("watchEndpoint.playlistId"))
    });
  // Without Premium, the play button of some albums opens an offer.
  let saved = || {
    row
      .list_at("menu.menuRenderer.items")
      .iter()
      .find_map(|item| {
        item.str_at(
          "toggleMenuServiceItemRenderer.toggledServiceEndpoint.likeEndpoint.target.playlistId",
        )
      })
  };
  played
    .or_else(saved)
    .and_then(|id| PlaylistId::new(id).ok())
}

/// Parses a square or wide card.
pub(crate) fn two_row_item(card_json: &Value) -> Option<Item> {
  let title = card_json.text_at("title")?;
  let pictures = card_json
    .at("thumbnailRenderer")
    .map(thumbnails)
    .unwrap_or_default();
  let explicit = is_explicit(card_json, "subtitleBadges");
  let facts = details(card_json.list_at("subtitle.runs"));
  let endpoint = card_json.at("navigationEndpoint")?;
  if let Some(kind) = page_type(endpoint) {
    let subtitle = card_json.text_at("subtitle");
    return card(
      kind, endpoint, title, facts, pictures, explicit, subtitle, card_json,
    );
  }
  if let Some(watch) = endpoint.at("watchEndpoint") {
    return Some(Item::Track(Track {
      video_id: Some(VideoId::new(watch.str_at("videoId")?).ok()?),
      title,
      artists: facts.artists,
      album: facts.album,
      duration: facts.duration,
      thumbnails: pictures,
      kind: track_kind(Some(watch)),
      explicit,
      available: true,
      plays: facts.statistics.into_iter().next(),
      ..Track::default()
    }));
  }
  let mix = endpoint.str_at("watchPlaylistEndpoint.playlistId")?;
  Some(Item::Playlist(Playlist {
    id: PlaylistId::new(mix).ok()?,
    title,
    author: None,
    description: card_json.text_at("subtitle"),
    track_count: None,
    thumbnails: pictures,
    owned: None,
  }))
}

/// Parses a card of the newer view model form, which only an account gets.
fn lockup(view: &Value) -> Option<Item> {
  two_row_item(&json!({
    "title": { "simpleText": view.str_at("metadata.lockupMetadataViewModel.title.content")? },
    "thumbnailRenderer": view.at("contentImage.thumbnailViewModel.image"),
    "navigationEndpoint": view.at("rendererContext.commandContext.onTap.innertubeCommand"),
  }))
}

fn greyed_out(row: &Value) -> bool {
  row.str_at("musicItemRendererDisplayPolicy")
    == Some("MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT")
}

/// Parses a podcast episode row.
pub(crate) fn episode(row: &Value) -> Option<Track> {
  let length = row.list_at("playbackProgress.musicPlaybackProgressRenderer.durationText.runs");
  Some(Track {
    video_id: Some(VideoId::new(row.str_at("onTap.watchEndpoint.videoId")?).ok()?),
    title: row.text_at("title")?,
    // The name of the show. The page of a channel leaves it out.
    artists: details(row.list_at("secondTitle.runs")).artists,
    duration: length
      .iter()
      .find_map(|run| super::clock(run.str_at("text")?)),
    thumbnails: row.at("thumbnail").map(thumbnails).unwrap_or_default(),
    kind: TrackKind::Episode,
    available: !greyed_out(row),
    history_token: history_token(row),
    plays: details(row.list_at("subtitle.runs"))
      .statistics
      .into_iter()
      .next(),
    ..Track::default()
  })
}

/// Parses one entry of the "up next" panel.
pub(crate) fn panel_track(entry: &Value) -> Option<Track> {
  let video = entry.at("playlistPanelVideoRenderer").or_else(|| {
    entry.at("playlistPanelVideoWrapperRenderer.primaryRenderer.playlistPanelVideoRenderer")
  })?;
  let facts = details(video.list_at("longBylineText.runs"));
  Some(Track {
    video_id: Some(VideoId::new(video.str_at("videoId")?).ok()?),
    title: video.text_at("title")?,
    artists: facts.artists,
    album: facts.album,
    duration: video.text_at("lengthText").and_then(|t| super::clock(&t)),
    thumbnails: video.at("thumbnail").map(thumbnails).unwrap_or_default(),
    kind: track_kind(video.at("navigationEndpoint.watchEndpoint")),
    explicit: is_explicit(video, "badges"),
    available: video.at("unplayableText").is_none(),
    set_video_id: video
      .str_at("playlistSetVideoId")
      .and_then(|id| SetVideoId::new(id).ok()),
    like: like_status(video).or_else(|| liked_by_menu(video)),
    library: library_state(video),
    plays: facts.statistics.into_iter().next(),
    ..Track::default()
  })
}

/// Parses one titled section of a page. Sections without items give `None`.
pub(crate) fn shelf(section: &Value) -> Option<Shelf> {
  let list = section
    .at("musicCarouselShelfRenderer")
    .or_else(|| section.at("musicImmersiveCarouselShelfRenderer"));
  if let Some(carousel) = list {
    let header = carousel
      .at("header.musicCarouselShelfBasicHeaderRenderer")
      .or_else(|| carousel.at("header.musicImmersiveCarouselShelfBasicHeaderRenderer"));
    let more = header.and_then(|h| {
      let button = h.at("moreContentButton.buttonRenderer.navigationEndpoint");
      let title = h.at("title.runs.0.navigationEndpoint");
      browse_target(button.or(title)?)
    });
    return filled(Shelf {
      title: header.and_then(|h| h.text_at("title")).unwrap_or_default(),
      strapline: header.and_then(|h| h.text_at("strapline")),
      items: items(carousel.list_at("contents")),
      more,
    });
  }
  if let Some(rows) = section.at("musicShelfRenderer") {
    let more = rows
      .at("bottomEndpoint")
      .or_else(|| rows.at("title.runs.0.navigationEndpoint"))
      .and_then(browse_target);
    return filled(Shelf {
      title: rows.text_at("title").unwrap_or_default(),
      strapline: None,
      items: items(rows.list_at("contents")),
      more,
    });
  }
  if let Some(grid) = section.at("musicGridCarouselShelfViewModel") {
    let more = grid.at("headerTrailingButton.buttonViewModel.onTap.innertubeCommand");
    return filled(Shelf {
      title: grid
        .str_at("header.sectionHeaderViewModel.headline.content")
        .unwrap_or_default()
        .to_owned(),
      strapline: None,
      items: items(grid.list_at("contents")),
      more: more.and_then(browse_target),
    });
  }
  let grid = section.at("gridRenderer")?;
  filled(Shelf {
    title: grid
      .text_at("header.gridHeaderRenderer.title")
      .unwrap_or_default(),
    strapline: None,
    items: items(grid.list_at("items")),
    more: None,
  })
}

fn filled(shelf: Shelf) -> Option<Shelf> {
  (!shelf.items.is_empty()).then_some(shelf)
}

/// Parses the known cards and rows of a list, and skips the others.
pub(crate) fn items(entries: &[Value]) -> Vec<Item> {
  entries
    .iter()
    .filter_map(|entry| {
      if let Some(card) = entry.at("musicTwoRowItemRenderer") {
        two_row_item(card)
      } else if let Some(row) = entry.at("musicMultiRowListItemRenderer") {
        episode(row).map(Item::Track)
      } else if let Some(view) = entry.at("lockupViewModel") {
        lockup(view)
      } else {
        responsive_item(entry.at("musicResponsiveListItemRenderer")?)
      }
    })
    .collect()
}

impl BrowseTarget {
  /// Makes a target from a stored page id.
  pub fn new(browse_id: impl Into<String>, params: Option<String>) -> Self {
    Self {
      browse_id: browse_id.into(),
      params,
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn card_json(kind: &str, id: &str, subtitle: Value) -> Value {
    json!({ "musicTwoRowItemRenderer": {
      "title": { "runs": [{ "text": "Card" }] },
      "subtitle": { "runs": subtitle },
      "navigationEndpoint": { "browseEndpoint": {
        "browseId": id,
        "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
          "pageType": format!("MUSIC_PAGE_TYPE_{kind}")
        } }
      } }
    } })
  }

  #[test]
  fn a_playlist_has_an_author_only_when_the_text_names_one() {
    let author = |subtitle: Value| {
      let cards = items(&[card_json("PLAYLIST", "VLPLa", subtitle)]);
      let [Item::Playlist(list)] = cards.as_slice() else {
        panic!("{cards:?}");
      };
      list.author.as_ref().map(|author| author.name.clone())
    };
    let dot = json!({ "text": " • " });
    assert_eq!(author(json!([{ "text": "One, Two & Three" }])), None);
    let labelled = json!([{ "text": "Playlist" }, dot, { "text": "Ann" }]);
    assert_eq!(author(labelled).as_deref(), Some("Ann"));
    let counted = json!([{ "text": "Ann" }, dot, { "text": "12 tracks" }]);
    assert_eq!(author(counted).as_deref(), Some("Ann"));
  }

  #[test]
  fn the_author_of_an_audiobook_is_an_artist() {
    let subtitle = json!([{ "text": "5 subscribers" }]);
    let cards = items(&[card_json("AUDIOBOOK_ARTIST", "UCa", subtitle)]);
    assert!(matches!(cards.as_slice(), [Item::Artist(_)]), "{cards:?}");
  }

  #[test]
  fn a_row_for_a_guest_has_no_like_status() {
    let like = |button: Value| {
      responsive_track(&json!({
        "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": {
          "text": { "runs": [{ "text": "A" }] },
        } }],
        "menu": { "menuRenderer": { "topLevelButtons": [{ "likeButtonRenderer": button }] } },
      }))
      .unwrap()
      .like
    };
    let guest = json!({
      "likeStatus": "INDIFFERENT",
      "likeCommand": { "modalEndpoint": { "modal": {} } },
    });
    assert_eq!(like(guest), None);
    let account = json!({
      "likeStatus": "INDIFFERENT",
      "serviceEndpoints": [{ "likeEndpoint": { "status": "LIKE" } }],
    });
    assert_eq!(like(account), Some(LikeStatus::Indifferent));
  }

  #[test]
  fn the_menu_of_a_queue_row_tells_a_liked_song() {
    let like = |action: &str, other: &str, toggled: bool| {
      let entry = json!({ "toggleMenuServiceItemRenderer": {
        "defaultServiceEndpoint": { "likeEndpoint": { "status": action } },
        "toggledServiceEndpoint": { "likeEndpoint": { "status": other } },
        "isToggled": toggled,
      } });
      let row = json!({ "playlistPanelVideoRenderer": {
        "videoId": "a",
        "title": { "runs": [{ "text": "A" }] },
        "menu": { "menuRenderer": { "items": [{}, entry] } },
      } });
      panel_track(&row).unwrap().like
    };
    assert_eq!(like("INDIFFERENT", "LIKE", false), Some(LikeStatus::Liked));
    assert_eq!(like("LIKE", "INDIFFERENT", true), Some(LikeStatus::Liked));
    assert_eq!(like("LIKE", "INDIFFERENT", false), None);
  }

  fn row_with_menu(items: Value) -> Value {
    let title = json!({ "text": { "runs": [{ "text": "Song" }] } });
    json!({
      "flexColumns": [{ "musicResponsiveListItemFlexColumnRenderer": title }],
      "menu": { "menuRenderer": { "items": items } },
    })
  }

  #[test]
  fn only_the_history_entry_of_a_menu_gives_the_history_token() {
    let entry = |icon: &str, token: &str| {
      json!({ "menuServiceItemRenderer": {
        "icon": { "iconType": icon },
        "serviceEndpoint": { "feedbackEndpoint": { "feedbackToken": token } },
      } })
    };
    let home = responsive_track(&row_with_menu(json!([entry("NOT_INTERESTED", "a")])));
    assert_eq!(home.unwrap().history_token, None);
    let menu = json!([
      entry("NOT_INTERESTED", "a"),
      entry("REMOVE_FROM_HISTORY", "b")
    ]);
    let history = responsive_track(&row_with_menu(menu)).unwrap();
    assert_eq!(history.history_token.as_deref(), Some("b"));
  }

  #[test]
  fn an_upload_gives_the_id_of_its_delete_dialog() {
    let command = json!({ "musicDeletePrivatelyOwnedEntityCommand": { "entityId": "t_po_1" } });
    let button = json!({ "confirmButton": { "buttonRenderer": { "command": command } } });
    let dialog = json!({ "content": { "confirmDialogRenderer": button } });
    let menu = json!([{ "menuNavigationItemRenderer": {
      "navigationEndpoint": { "confirmDialogEndpoint": dialog },
    } }]);
    let track = responsive_track(&row_with_menu(menu)).unwrap();
    assert_eq!(track.upload_id.as_deref(), Some("t_po_1"));
  }

  #[test]
  fn an_episode_row_keeps_its_length_and_skips_its_date() {
    let row = |id: &str| {
      json!({ "musicMultiRowListItemRenderer": {
        "title": { "runs": [{ "text": "Part one" }] },
        "subtitle": { "runs": [{ "text": "18 views" }, { "text": " • " }, { "text": "Dec 11" }] },
        "onTap": { "watchEndpoint": { "videoId": id } },
        "playbackProgress": { "musicPlaybackProgressRenderer": {
          "durationText": { "runs": [{ "text": " • " }, { "text": "2 hr 42 min" }] }
        } }
      } })
    };
    let rows = items(&[row("bad id"), row("video-00001")]);
    let [Item::Track(track)] = rows.as_slice() else {
      panic!("{rows:?}");
    };
    assert_eq!(track.title, "Part one");
    assert_eq!(track.kind, TrackKind::Episode);
    assert_eq!(track.duration, Some(std::time::Duration::from_secs(9720)));
    assert_eq!(track.plays.as_deref(), Some("18 views"));
    assert!(track.artists.is_empty());
  }

  #[test]
  fn a_greyed_out_episode_keeps_its_id_but_is_not_playable() {
    let rows = items(&[json!({ "musicMultiRowListItemRenderer": {
      "title": { "runs": [{ "text": "Part one" }] },
      "musicItemRendererDisplayPolicy": "MUSIC_ITEM_RENDERER_DISPLAY_POLICY_GREY_OUT",
      "onTap": { "watchEndpoint": { "videoId": "video-00001" } }
    } })]);
    assert!(
      matches!(&rows[..], [Item::Track(track)] if track.video_id.is_some() && !track.available)
    );
  }

  #[test]
  fn an_episode_row_outside_its_channel_names_the_show() {
    let show = json!({ "text": "Show", "navigationEndpoint": { "browseEndpoint": {
      "browseId": "MPSPPLa",
      "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
        "pageType": "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE"
      } }
    } } });
    let rows = items(&[json!({ "musicMultiRowListItemRenderer": {
      "title": { "runs": [{ "text": "Part one" }] },
      "secondTitle": { "runs": [show] },
      "onTap": { "watchEndpoint": { "videoId": "video-00001" } }
    } })]);
    let [Item::Track(track)] = rows.as_slice() else {
      panic!("{rows:?}");
    };
    assert_eq!(track.artists.len(), 1);
    assert_eq!(track.artists[0].name, "Show");
  }
}
