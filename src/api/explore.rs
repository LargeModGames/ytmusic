use crate::model::{BrowseTarget, Category, Continuation, Page, Shelf};
use crate::{Result, YtMusic};

/// The home feed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Home {
  pub shelves: Page<Shelf>,
  /// The filters above the feed, for example "Workout". Open one with [`YtMusic::home_for`].
  pub chips: Vec<Category>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MoodGroup {
  pub title: String,
  pub moods: Vec<Category>,
}

/// A page of shelves behind a mood or a "more" button.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BrowsePage {
  pub title: Option<String>,
  pub shelves: Page<Shelf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Country {
  /// The two-letter code. `ZZ` is the global chart.
  pub code: String,
  pub selected: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Charts {
  pub shelves: Vec<Shelf>,
  pub countries: Vec<Country>,
}

impl YtMusic {
  /// The home feed. It is personal with a session.
  pub async fn home(&self) -> Result<Home> {
    todo!()
  }

  /// The home feed behind one of its chips.
  pub async fn home_for(&self, chip: &BrowseTarget) -> Result<Home> {
    let _ = chip;
    todo!()
  }

  pub async fn home_next(&self, next: &Continuation) -> Result<Page<Shelf>> {
    let _ = next;
    todo!()
  }

  /// New releases, trends and new music videos.
  pub async fn explore(&self) -> Result<Vec<Shelf>> {
    todo!()
  }

  pub async fn new_releases(&self) -> Result<Vec<Shelf>> {
    todo!()
  }

  /// The charts of a country, or of the region of this client.
  pub async fn charts(&self, country: Option<&str>) -> Result<Charts> {
    let _ = country;
    todo!()
  }

  pub async fn moods(&self) -> Result<Vec<MoodGroup>> {
    todo!()
  }

  /// Opens a mood, or the page behind the "more" button of a shelf.
  pub async fn browse(&self, target: &BrowseTarget) -> Result<BrowsePage> {
    let _ = target;
    todo!()
  }

  pub async fn browse_next(&self, next: &Continuation) -> Result<Page<Shelf>> {
    let _ = next;
    todo!()
  }
}
