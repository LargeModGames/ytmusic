//! Links that people share.

use url::Url;

use crate::ids::{AlbumId, ChannelId, PlaylistId, VideoId};
use crate::transport::MUSIC_ORIGIN;

/// The target of a YouTube Music or YouTube address.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Link {
  /// A song or a video.
  Track {
    /// The song.
    video: VideoId,
    /// The queue that the link opens around the song.
    playlist: Option<PlaylistId>,
  },
  /// A playlist, a mix or a radio.
  Playlist(PlaylistId),
  /// An album, single or EP.
  Album(AlbumId),
  /// An artist or a user channel.
  Artist(ChannelId),
  /// A podcast show.
  Podcast(PlaylistId),
}

impl Link {
  /// Reads a music.youtube.com, youtube.com or youtu.be address. It sends no request.
  pub fn parse(text: &str) -> Option<Self> {
    let text = text.trim();
    let url = match Url::parse(text) {
      Ok(url) if matches!(url.scheme(), "http" | "https") => url,
      _ => Url::parse(&format!("https://{text}")).ok()?,
    };
    if !url.username().is_empty() || url.password().is_some() {
      return None;
    }
    let path: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    let param = |name: &str| {
      url
        .query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
    };
    let list = || PlaylistId::new(param("list")?).ok();
    let track = |id: &str| {
      Some(Link::Track {
        video: VideoId::new(id).ok()?,
        playlist: list(),
      })
    };
    match url.host_str()? {
      "youtu.be" => match path[..] {
        [id] => track(id),
        _ => None,
      },
      "music.youtube.com" | "www.youtube.com" | "m.youtube.com" | "youtube.com" => match path[..] {
        ["watch"] => match param("v") {
          Some(id) => track(&id),
          None => list().map(Link::Playlist),
        },
        ["shorts", id] => track(id),
        ["playlist"] => list().map(Link::Playlist),
        ["browse", id] if id.starts_with("MPED") => track(id.strip_prefix("MPED")?),
        ["browse", id] => browse_link(id),
        ["channel", id, ..] => ChannelId::new(id).ok().map(Link::Artist),
        // The site uses this path for an episode, and a video id has 11 characters.
        ["podcast", id] if id.len() == 11 => track(id),
        ["podcast", id] => PlaylistId::new(id).ok().map(Link::Podcast),
        _ => None,
      },
      _ => None,
    }
  }

  /// The music.youtube.com address to share.
  pub fn url(&self) -> String {
    let path = match self {
      Link::Track {
        video,
        playlist: Some(list),
      } => format!("watch?v={video}&list={list}"),
      Link::Track {
        video,
        playlist: None,
      } => format!("watch?v={video}"),
      Link::Playlist(id) => format!("playlist?list={id}"),
      Link::Album(id) => format!("browse/{id}"),
      Link::Artist(id) => format!("channel/{id}"),
      Link::Podcast(id) => format!("browse/MPSP{id}"),
    };
    format!("{MUSIC_ORIGIN}/{path}")
  }
}

fn browse_link(id: &str) -> Option<Link> {
  if let Some(show) = id.strip_prefix("MPSP") {
    return PlaylistId::new(show).ok().map(Link::Podcast);
  }
  if id.starts_with("VL") {
    return PlaylistId::new(id).ok().map(Link::Playlist);
  }
  let album = AlbumId::new(id).ok().map(Link::Album);
  album.or_else(|| ChannelId::new(id).ok().map(Link::Artist))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn track(video: &str, playlist: Option<&str>) -> Option<Link> {
    Some(Link::Track {
      video: VideoId::new(video).unwrap(),
      playlist: playlist.map(|id| PlaylistId::new(id).unwrap()),
    })
  }

  fn playlist(id: &str) -> Option<Link> {
    Some(Link::Playlist(PlaylistId::new(id).unwrap()))
  }

  #[test]
  fn each_host_and_scheme_gives_the_same_track() {
    for text in [
      "https://music.youtube.com/watch?v=video-00001",
      "http://www.youtube.com/watch?v=video-00001&feature=shared",
      "https://m.youtube.com/watch?app=desktop&v=video-00001",
      "youtube.com/watch?v=video-00001#t=30",
      "  HTTPS://Music.YouTube.com/watch/?v=video-00001&si=abc  ",
      "youtu.be/video-00001?si=abc",
      "https://youtu.be/video-00001",
      "https://www.youtube.com/shorts/video-00001?feature=share",
      "music.youtube.com/podcast/video-00001",
      "music.youtube.com/browse/MPEDvideo-00001?si=abc",
    ] {
      assert_eq!(Link::parse(text), track("video-00001", None), "{text}");
    }
  }

  #[test]
  fn a_track_keeps_a_valid_list_and_drops_a_bad_one() {
    for list in ["PLlist-1", "RDAMVMvideo-00001", "OLAK5uy_list-1"] {
      let text = format!("https://music.youtube.com/watch?v=video-00001&list={list}&si=x");
      assert_eq!(Link::parse(&text), track("video-00001", Some(list)));
      let short = format!("youtu.be/video-00001?list={list}");
      assert_eq!(Link::parse(&short), track("video-00001", Some(list)));
    }
    for list in ["", "a%20b", "a/b"] {
      let text = format!("https://music.youtube.com/watch?v=video-00001&list={list}");
      assert_eq!(Link::parse(&text), track("video-00001", None), "{list:?}");
    }
  }

  #[test]
  fn list_pages_give_their_kind() {
    assert_eq!(
      Link::parse("https://www.youtube.com/playlist?si=x&list=PLlist-1"),
      playlist("PLlist-1")
    );
    assert_eq!(
      Link::parse("music.youtube.com/playlist?list=OLAK5uy_list-1"),
      playlist("OLAK5uy_list-1")
    );
    assert_eq!(
      Link::parse("music.youtube.com/watch?list=RDCLAK5uy_a"),
      playlist("RDCLAK5uy_a")
    );
    assert_eq!(
      Link::parse("music.youtube.com/browse/VLPLlist-1"),
      playlist("PLlist-1")
    );
    let artist = Some(Link::Artist(ChannelId::new("UCartist").unwrap()));
    for text in [
      "music.youtube.com/channel/UCartist",
      "music.youtube.com/browse/UCartist",
      "music.youtube.com/browse/MPLAUCartist",
      "www.youtube.com/channel/UCartist/videos",
    ] {
      assert_eq!(Link::parse(text), artist, "{text}");
    }
    let show = Some(Link::Podcast(PlaylistId::new("PLshow-list-1").unwrap()));
    for text in [
      "music.youtube.com/browse/MPSPPLshow-list-1",
      "music.youtube.com/podcast/PLshow-list-1",
    ] {
      assert_eq!(Link::parse(text), show, "{text}");
    }
  }

  #[test]
  fn another_host_or_page_is_refused() {
    for text in [
      "",
      "a song title",
      "video-00001",
      "https://youtube.com.evil.test/watch?v=video-00001",
      "https://music.youtube.com@evil.test/watch?v=video-00001",
      "https://evil.test@music.youtube.com/watch?v=video-00001",
      "https://evil.test/music.youtube.com/watch?v=video-00001",
      "https://evil.test/?u=https://youtu.be/video-00001",
      "https://notyoutu.be/video-00001",
      "ftp://music.youtube.com/watch?v=video-00001",
      "javascript://music.youtube.com/watch?v=video-00001",
      "spotify:track:abc",
      "https://music.youtube.com/",
      "https://music.youtube.com/watch",
      "https://music.youtube.com/watch?v=",
      "https://music.youtube.com/watch?v=a%2Fb",
      "https://music.youtube.com/playlist",
      "https://music.youtube.com/browse/FEmusic_home",
      "https://music.youtube.com/channel/abc",
      "https://www.youtube.com/@someone",
      "https://youtu.be/",
    ] {
      assert_eq!(Link::parse(text), None, "{text}");
    }
  }

  #[test]
  fn an_address_of_a_link_reads_back_as_the_same_link() {
    let links = [
      track("video-00001", None),
      track("video-00001", Some("PLlist-1")),
      playlist("PLlist-1"),
      playlist("LM"),
      Some(Link::Album(AlbumId::new("MPREb_item-1").unwrap())),
      Some(Link::Artist(ChannelId::new("UCartist").unwrap())),
      Some(Link::Podcast(PlaylistId::new("PLshow-1").unwrap())),
    ];
    for link in links.into_iter().flatten() {
      let url = link.url();
      assert!(url.starts_with("https://music.youtube.com/"), "{url}");
      assert_eq!(Link::parse(&url), Some(link), "{url}");
    }
  }
}
