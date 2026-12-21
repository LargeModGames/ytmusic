use serde::{Deserialize, Serialize};

use crate::model::{Continuation, Item, Page, Shelf};
use crate::{Result, YtMusic};

/// One kind of search result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SearchFilter {
  Songs,
  Videos,
  Albums,
  Artists,
  /// Playlists of the YouTube Music editors.
  FeaturedPlaylists,
  /// Playlists of other users.
  CommunityPlaylists,
  Podcasts,
  Episodes,
  Profiles,
}

/// The result of a search over all kinds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchOverview {
  pub top: Option<Item>,
  pub shelves: Vec<Shelf>,
  /// The query that the server searched for instead, after a spelling error.
  pub corrected_query: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Suggestion {
  Query {
    text: String,
    /// True for an earlier query of the signed-in account.
    from_history: bool,
  },
  Item(Box<Item>),
}

impl YtMusic {
  /// Searches the catalog for one kind of result.
  pub async fn search(&self, query: &str, filter: SearchFilter) -> Result<Page<Item>> {
    let _ = (query, filter);
    todo!()
  }

  pub async fn search_next(&self, next: &Continuation) -> Result<Page<Item>> {
    let _ = next;
    todo!()
  }

  /// Searches all kinds at once, with a few results for each.
  pub async fn search_all(&self, query: &str) -> Result<SearchOverview> {
    let _ = query;
    todo!()
  }

  /// Searches the library of the signed-in account.
  pub async fn search_library(&self, query: &str) -> Result<Page<Item>> {
    let _ = query;
    todo!()
  }

  pub async fn search_suggestions(&self, input: &str) -> Result<Vec<Suggestion>> {
    let _ = input;
    todo!()
  }
}
