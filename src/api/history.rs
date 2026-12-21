use crate::model::Track;
use crate::{Result, YtMusic};

/// The plays of one period, for example "Today".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HistoryGroup {
  pub title: String,
  pub tracks: Vec<Track>,
}

impl YtMusic {
  /// The listening history, newest first. Remove a row with its `history_token`
  /// and [`YtMusic::send_feedback`].
  pub async fn history(&self) -> Result<Vec<HistoryGroup>> {
    todo!()
  }
}
