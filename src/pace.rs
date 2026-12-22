//! Keeps the request rate low enough for a server that blocks fast clients.

use std::collections::BTreeSet;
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
  /// The numbers of the turns that wait, the oldest one first.
  waiting: BTreeSet<u64>,
}

impl Bucket {
  /// Takes a token, or gives the time until the next one. A turn leaves one token for each
  /// older turn. A full bucket serves any turn, because the older ones are not polled then.
  fn take(&mut self, number: u64) -> Option<Duration> {
    let now = Instant::now();
    let earned = (now - self.counted_at).as_secs_f64() * self.rate;
    self.tokens = (self.tokens + earned).min(self.burst);
    self.counted_at = now;
    let older = self.waiting.range(..number).count() as f64;
    if self.tokens >= (older + 1.0).min(self.burst) {
      self.tokens -= 1.0;
      return None;
    }
    let missing = Duration::from_secs_f64((self.tokens.floor() + 1.0 - self.tokens) / self.rate);
    Some(missing.max(SHORTEST_WAIT))
  }
}

/// A place in the queue of the bucket. A drop gives it up.
struct Turn<'a> {
  bucket: &'a Mutex<Bucket>,
  number: u64,
}

impl<'a> Turn<'a> {
  fn new(bucket: &'a Mutex<Bucket>) -> Self {
    let waiting = &mut lock(bucket).waiting;
    let number = waiting.last().map_or(0, |last| last + 1);
    waiting.insert(number);
    Self { bucket, number }
  }
}

impl Drop for Turn<'_> {
  fn drop(&mut self) {
    lock(self.bucket).waiting.remove(&self.number);
  }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
  mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
  bucket: Mutex<Bucket>,
  blocks: [Mutex<Block>; 2],
}

impl Pace {
  /// `burst` requests can start at once after a quiet time, then `rate` requests each second.
  pub(crate) fn new(burst: f64, rate: f64) -> Self {
    Self {
      bucket: Mutex::new(Bucket {
        burst,
        rate,
        tokens: burst,
        counted_at: Instant::now(),
        waiting: BTreeSet::new(),
      }),
      blocks: Default::default(),
    }
  }

  fn block(&self, side: Side) -> MutexGuard<'_, Block> {
    lock(&self.blocks[side as usize])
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
    let turn = Turn::new(&self.bucket);
    loop {
      self.check_block(side)?;
      let wait = lock(&self.bucket).take(turn.number);
      match wait {
        Some(wait) => tokio::time::sleep(wait).await,
        None => return Ok(()),
      }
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
  use std::future::{Future, poll_fn};
  use std::sync::Arc;
  use std::task::Poll;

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
  async fn a_turn_moves_up_when_the_one_before_it_is_dropped() {
    let pace = Pace::new(2.0, 1.0);
    for _ in 0..2 {
      pace.wait_turn(Side::Guest).await.unwrap();
    }
    let start = Instant::now();
    let dropped = tokio::time::timeout(Duration::from_millis(1), pace.wait_turn(Side::Guest));
    let (dropped, turn) = tokio::join!(dropped, pace.wait_turn(Side::Guest));
    assert!(dropped.is_err() && turn.is_ok());
    assert!(start.elapsed() < Duration::from_millis(1010));
  }

  #[tokio::test(start_paused = true)]
  async fn turns_that_nobody_polls_do_not_stop_the_others() {
    for (unpolled, slots) in [(1, 2), (20, 12)] {
      let pace = Pace::new(12.0, 3.0);
      for _ in 0..12 {
        pace.wait_turn(Side::Guest).await.unwrap();
      }
      let start = Instant::now();
      let mut turns: Vec<_> = (0..unpolled)
        .map(|_| Box::pin(pace.wait_turn(Side::Guest)))
        .collect();
      for turn in &mut turns {
        assert!(poll_fn(|cx| Poll::Ready(turn.as_mut().poll(cx).is_pending())).await);
      }
      let turn = pace.wait_turn(Side::Account);
      let result = tokio::time::timeout(Duration::from_secs(60), turn).await;
      result.expect("the turn ends").unwrap();
      let slot = Duration::from_secs(1) * slots / 3;
      assert!(start.elapsed() >= slot && start.elapsed() < slot + Duration::from_millis(20));
    }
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
      waiting: BTreeSet::new(),
    };
    assert_eq!(bucket.take(0), Some(SHORTEST_WAIT));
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
