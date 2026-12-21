//! Typed ids. Each one holds the plain form, without the browse prefixes that some endpoints add.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::Error;

fn is_id(text: &str) -> bool {
  // The ids of uploads hold the names of the album and the artist.
  !text.is_empty()
    && text.len() <= 2048
    && text
      .bytes()
      .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

macro_rules! id {
  ($(#[$doc:meta])* $name:ident, $kind:literal, |$text:ident| $parse:expr) => {
    $(#[$doc])*
    #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(try_from = "String", into = "String")]
    pub struct $name(String);

    impl $name {
      /// Checks the form of an id and removes a browse prefix.
      pub fn new(id: impl AsRef<str>) -> Result<Self, Error> {
        let $text = id.as_ref();
        let plain: Option<&str> = $parse;
        match plain {
          Some(plain) if is_id(plain) => Ok(Self(plain.to_owned())),
          _ => Err(Error::InvalidId { kind: $kind }),
        }
      }

      /// The plain id.
      pub fn as_str(&self) -> &str {
        &self.0
      }
    }

    impl fmt::Display for $name {
      fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
      }
    }

    impl FromStr for $name {
      type Err = Error;
      fn from_str(text: &str) -> Result<Self, Error> {
        Self::new(text)
      }
    }

    impl TryFrom<String> for $name {
      type Error = Error;
      fn try_from(text: String) -> Result<Self, Error> {
        Self::new(text)
      }
    }

    impl From<$name> for String {
      fn from(id: $name) -> String {
        id.0
      }
    }

    impl AsRef<str> for $name {
      fn as_ref(&self) -> &str {
        &self.0
      }
    }
  };
}

id!(
  /// A song, a video or an uploaded track.
  VideoId,
  "video id",
  |text| Some(text)
);
id!(
  /// A playlist, a mix or a radio, without the `VL` browse prefix.
  PlaylistId,
  "playlist id",
  |text| Some(text.strip_prefix("VL").unwrap_or(text))
);
id!(
  /// An album, single or EP page (`MPREb_…`), or an uploaded album.
  AlbumId,
  "album id",
  |text| (text.starts_with("MPRE") || text.starts_with("FEmusic_library_privately_owned_release"))
    .then_some(text)
);
id!(
  /// An artist or a user channel (`UC…`), without the `MPLA` library prefix.
  ChannelId,
  "channel id",
  |text| {
    let plain = text.strip_prefix("MPLA").unwrap_or(text);
    (plain.starts_with("UC") || plain.starts_with("FEmusic_library_privately_owned_artist"))
      .then_some(plain)
  }
);
id!(
  /// One entry of a playlist. The same video can be in a playlist more than once.
  SetVideoId,
  "playlist entry id",
  |text| Some(text)
);

impl PlaylistId {
  /// The playlist of all liked songs of the signed-in account.
  pub fn liked_songs() -> Self {
    Self("LM".to_owned())
  }

  /// The page id of this playlist for the browse endpoint.
  pub(crate) fn browse_id(&self) -> String {
    format!("VL{}", self.0)
  }

  /// True for a playlist that holds the audio of one album.
  pub fn is_album_audio(&self) -> bool {
    self.0.starts_with("OLAK5uy_")
  }

  /// True for a mix that the server makes for each listener or seed. It has no
  /// end, and most have no page: read it with [`YtMusic::watch`](crate::YtMusic::watch).
  /// The curated `RDCLAK` playlists are not among them.
  pub fn is_generated(&self) -> bool {
    self.0.starts_with("RD") && !self.0.starts_with("RDCLAK5uy_")
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn browse_prefixes_are_removed() {
    assert_eq!(PlaylistId::new("VLPLabc").unwrap().as_str(), "PLabc");
    assert_eq!(PlaylistId::new("PLabc").unwrap().browse_id(), "VLPLabc");
    assert_eq!(ChannelId::new("MPLAUCabc").unwrap().as_str(), "UCabc");
  }

  #[test]
  fn a_curated_playlist_is_no_mix() {
    let is_mix = |id: &str| PlaylistId::new(id).unwrap().is_generated();
    assert!(is_mix("RDAMVMvideo") && is_mix("RDTMAK5uy_a") && is_mix("RDEMa"));
    assert!(!is_mix("RDCLAK5uy_a") && !is_mix("PLa"));
  }

  #[test]
  fn an_id_with_a_path_or_a_space_is_refused() {
    for bad in ["", "a b", "a/b", "../x", "a?b", "é"] {
      assert!(VideoId::new(bad).is_err(), "{bad:?}");
    }
    assert!(VideoId::new("a".repeat(3000)).is_err());
    assert!(AlbumId::new("PLabc").is_err());
    assert!(ChannelId::new("abc").is_err());
  }
}
