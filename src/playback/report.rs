use std::time::Duration;

use crate::ids::VideoId;
use crate::{Result, YtMusic};

impl YtMusic {
  /// Adds a play to the listening history of the signed-in account.
  pub async fn report_play(&self, id: &VideoId, listened: Duration) -> Result<()> {
    let _ = (id, listened);
    todo!()
  }
}
