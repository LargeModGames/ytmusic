use serde::{Deserialize, Serialize};

use super::WatchTarget;
use crate::ids::ChannelId;
use crate::model::{Album, Artist, BrowseTarget, Shelf};
use crate::{Result, YtMusic};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ArtistSection {
  TopSongs,
  Albums,
  Singles,
  Videos,
  LivePerformances,
  Playlists,
  FeaturedOn,
  Podcasts,
  Episodes,
  Related,
  Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArtistShelf {
  pub section: ArtistSection,
  pub shelf: Shelf,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArtistPage {
  pub artist: Artist,
  pub description: Option<String>,
  pub subscribers: Option<String>,
  /// `None` without a session.
  pub subscribed: Option<bool>,
  /// The channel that a subscription uses. It can differ from the page id.
  pub subscribe_id: ChannelId,
  pub shuffle: Option<WatchTarget>,
  pub radio: Option<WatchTarget>,
  pub shelves: Vec<ArtistShelf>,
}

impl ArtistPage {
  pub fn shelf(&self, section: ArtistSection) -> Option<&Shelf> {
    self
      .shelves
      .iter()
      .find(|entry| entry.section == section)
      .map(|entry| &entry.shelf)
  }
}

impl YtMusic {
  pub async fn artist(&self, id: &ChannelId) -> Result<ArtistPage> {
    let _ = id;
    todo!()
  }

  /// All albums or singles behind the "more" target of an artist shelf.
  pub async fn artist_releases(&self, more: &BrowseTarget) -> Result<Vec<Album>> {
    let _ = more;
    todo!()
  }

  /// Subscribes to a channel or removes the subscription.
  pub async fn set_subscribed(&self, id: &ChannelId, subscribed: bool) -> Result<()> {
    let _ = (id, subscribed);
    todo!()
  }
}
