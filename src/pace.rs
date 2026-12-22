//! Keeps the request rate low enough for a server that blocks fast clients.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::{Error, Result};

const FIRST_COOL_DOWN: Duration = Duration::from_secs(60);
const LONGEST_COOL_DOWN: Duration = Duration::from_secs(30 * 60);
/// A rounded wait can end some nanoseconds too early. The next one must not spin.
const SHORTEST_WAIT: Duration = Duration::from_millis(1);

#[derive(Debug)]
struct Bucket {
  burst: f64,
  rate: f64,
  tokens: f64,
  counted_at: Instant,
}

impl Bucket {
  /// Takes a token, or gives the time until there is one.
  fn take(&mut self) -> Option<Duration> {
    let now = Instant::now();
    let earned = (now - self.counted_at).as_secs_f64() * self.rate;
    self.tokens = (self.tokens + earned).min(self.burst);
    self.counted_at = now;
    if self.tokens >= 1.0 {
      self.tokens -= 1.0;
      return None;
    }
    let missing = Duration::from_secs_f64((1.0 - self.tokens) / self.rate);
    Some(missing.max(SHORTEST_WAIT))
  }
}

#[derive(Debug)]
struct Block {
  until: Option<Instant>,
  next_cool_down: Duration,
}

impl Default for Block {
  fn default() -> Self {
    Self {
      until: None,
      next_cool_down: FIRST_COOL_DOWN,
    }
  }
}

/// Who sends a call. The server can refuse one side and still serve the other.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Side {
  Guest,
  Account,
}

/// A token bucket for both sides, with a cool-down for each side after a rate limit answer.
#[derive(Debug)]
pub(crate) struct Pace {
  /// The first turn in the queue holds the lock while it waits. The others keep their order.
  bucket: tokio::sync::Mutex<Bucket>,
  blocks: [Mutex<Block>; 2],
}

impl Pace {
  /// `burst` requests can start at once after a quiet time, then `rate` requests each second.
  pub(crate) fn new(burst: f64, rate: f64) -> Self {
    Self {
      bucket: tokio::sync::Mutex::new(Bucket {
        burst,
        rate,
        tokens: burst,
        counted_at: Instant::now(),
      }),
      blocks: Default::default(),
    }
  }

  fn block(&self, side: Side) -> MutexGuard<'_, Block> {
    self.blocks[side as usize]
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
  }

  fn check_block(&self, side: Side) -> Result<()> {
    let now = Instant::now();
    match self.block(side).until {
      Some(until) if now < until => Err(Error::RateLimited {
        retry_after: Some(until - now),
      }),
      _ => Ok(()),
    }
  }

  /// Waits for a free slot. It fails at once during a cool-down. A turn that is dropped
  /// while it waits takes no slot.
  pub(crate) async fn wait_turn(&self, side: Side) -> Result<()> {
    self.check_block(side)?;
    let mut bucket = self.bucket.lock().await;
    loop {
      self.check_block(side)?;
      let Some(wait) = bucket.take() else {
        return Ok(());
      };
      tokio::time::sleep(wait).await;
    }
  }

  /// Blocks new requests of one side for the time that the server names, or for a growing
  /// time. While a block runs, only a named time can move its end, and only to a later time.
  pub(crate) fn cool_down(&self, side: Side, named: Option<Duration>) {
    let mut block = self.block(side);
    let now = Instant::now();
    if let Some(end) = block.until.filter(|end| now < *end) {
      if let Some(named) = named {
        block.until = Some(end.max(now + named.min(LONGEST_COOL_DOWN)));
      }
      return;
    }
    let recovered = block
      .until
      .is_some_and(|until| now > until + LONGEST_COOL_DOWN);
    if recovered {
      block.next_cool_down = FIRST_COOL_DOWN;
    }
    let pause = named.unwrap_or(block.next_cool_down).min(LONGEST_COOL_DOWN);
    block.until = Some(now + pause);
    block.next_cool_down = (block.next_cool_down * 2).min(LONGEST_COOL_DOWN);
  }
}

#[cfg(test)]
mod tests {
  use std::sync::Arc;

  use super::*;

  #[tokio::test(start_paused = true)]
  async fn a_burst_starts_at_once_and_the_rest_waits() {
    let pace = Pace::new(12.0, 4.0);
    let start = Instant::now();
    for _ in 0..12 {
      pace.wait_turn(Side::Guest).await.unwrap();
    }
    assert_eq!(start.elapsed(), Duration::ZERO);
    for _ in 0..4 {
      pace.wait_turn(Side::Guest).await.unwrap();
    }
    assert!(start.elapsed() >= Duration::from_millis(990));
  }

  #[tokio::test(start_paused = true)]
  async fn a_rate_limit_blocks_and_each_next_block_is_longer() {
    let pace = Pace::new(12.0, 4.0);
    pace.cool_down(Side::Guest, None);
    assert!(matches!(
      pace.wait_turn(Side::Guest).await,
      Err(Error::RateLimited { retry_after: Some(t) }) if t == FIRST_COOL_DOWN
    ));
    tokio::time::advance(FIRST_COOL_DOWN).await;
    pace.wait_turn(Side::Guest).await.unwrap();
    pace.cool_down(Side::Guest, None);
    tokio::time::advance(FIRST_COOL_DOWN).await;
    assert!(pace.wait_turn(Side::Guest).await.is_err());
  }

  #[tokio::test(start_paused = true)]
  async fn a_dropped_turn_takes_no_slot() {
    let pace = Pace::new(30.0, 0.075);
    for _ in 0..30 {
      pace.wait_turn(Side::Guest).await.unwrap();
    }
    let start = Instant::now();
    for _ in 0..10 {
      let turn = tokio::time::timeout(Duration::from_millis(1), pace.wait_turn(Side::Guest));
      assert!(turn.await.is_err());
    }
    pace.wait_turn(Side::Guest).await.unwrap();
    let slot = Duration::from_millis(13_333);
    assert!(start.elapsed() >= slot && start.elapsed() < slot + Duration::from_millis(10));
  }

  #[tokio::test(start_paused = true)]
  async fn a_block_that_starts_during_a_wait_stops_the_turn() {
    let pace = Pace::new(1.0, 1.0);
    pace.wait_turn(Side::Guest).await.unwrap();
    let (turn, ()) = tokio::join!(pace.wait_turn(Side::Guest), async {
      tokio::time::sleep(Duration::from_millis(1)).await;
      pace.cool_down(Side::Guest, None);
    });
    assert!(matches!(turn, Err(Error::RateLimited { .. })));
  }

  #[tokio::test(start_paused = true)]
  async fn waiting_turns_of_both_sides_start_in_order_and_at_the_rate() {
    let pace = Arc::new(Pace::new(12.0, 3.0));
    for _ in 0..12 {
      pace.wait_turn(Side::Guest).await.unwrap();
    }
    let start = Instant::now();
    let mut turns = tokio::task::JoinSet::new();
    for place in 1..=300_u32 {
      let pace = Arc::clone(&pace);
      let side = [Side::Guest, Side::Account][place as usize % 2];
      turns.spawn(async move {
        pace.wait_turn(side).await.unwrap();
        (place, start.elapsed())
      });
    }
    for expected in 1..=300 {
      let (place, waited) = turns.join_next().await.unwrap().unwrap();
      assert_eq!(place, expected);
      let slot = Duration::from_secs(1) * place / 3;
      assert!(
        waited >= slot && waited < slot + Duration::from_millis(3),
        "{waited:?} {slot:?}"
      );
    }
  }

  #[tokio::test(start_paused = true)]
  async fn a_wait_is_never_too_short_to_move_the_clock() {
    let mut bucket = Bucket {
      burst: 12.0,
      rate: 3.0,
      tokens: 1.0 - f64::EPSILON,
      counted_at: Instant::now(),
    };
    assert_eq!(bucket.take(), Some(SHORTEST_WAIT));
  }

  #[tokio::test(start_paused = true)]
  async fn a_refusal_during_a_block_moves_its_end_only_to_a_later_named_time() {
    let pace = Pace::new(12.0, 4.0);
    let left = || pace.block(Side::Guest).until.unwrap() - Instant::now();
    pace.cool_down(Side::Guest, None);
    pace.cool_down(Side::Guest, None);
    pace.cool_down(Side::Guest, Some(Duration::from_secs(5)));
    assert_eq!(left(), FIRST_COOL_DOWN);
    pace.cool_down(Side::Guest, Some(Duration::from_secs(90)));
    assert_eq!(left(), Duration::from_secs(90));
    pace.cool_down(Side::Guest, Some(LONGEST_COOL_DOWN * 2));
    assert_eq!(left(), LONGEST_COOL_DOWN);
    tokio::time::advance(LONGEST_COOL_DOWN).await;
    pace.cool_down(Side::Guest, None);
    assert_eq!(left(), FIRST_COOL_DOWN * 2);
  }
}
