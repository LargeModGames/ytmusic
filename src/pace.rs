//! Keeps the request rate low enough for a server that blocks fast clients.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::{Error, Result};

const FIRST_COOL_DOWN: Duration = Duration::from_secs(60);
const LONGEST_COOL_DOWN: Duration = Duration::from_secs(30 * 60);

#[derive(Debug)]
struct State {
  burst: f64,
  rate: f64,
  tokens: f64,
  counted_at: Instant,
  blocked_until: Option<Instant>,
  next_cool_down: Duration,
}

/// A token bucket with a cool-down after a rate limit answer.
#[derive(Debug)]
pub(crate) struct Pace(Mutex<State>);

impl Pace {
  /// `burst` requests can start at once after a quiet time, then `rate` requests each second.
  pub(crate) fn new(burst: f64, rate: f64) -> Self {
    Self(Mutex::new(State {
      burst,
      rate,
      tokens: burst,
      counted_at: Instant::now(),
      blocked_until: None,
      next_cool_down: FIRST_COOL_DOWN,
    }))
  }

  fn state(&self) -> MutexGuard<'_, State> {
    self.0.lock().unwrap_or_else(PoisonError::into_inner)
  }

  /// Waits for a free slot. It fails at once during a cool-down.
  pub(crate) async fn wait_turn(&self) -> Result<()> {
    let wait = {
      let mut state = self.state();
      let now = Instant::now();
      if let Some(until) = state.blocked_until {
        if now < until {
          return Err(Error::RateLimited {
            retry_after: Some(until - now),
          });
        }
      }
      let earned = (now - state.counted_at).as_secs_f64() * state.rate;
      state.tokens = (state.tokens + earned).min(state.burst) - 1.0;
      state.counted_at = now;
      Duration::from_secs_f64((-state.tokens).max(0.0) / state.rate)
    };
    if !wait.is_zero() {
      tokio::time::sleep(wait).await;
    }
    Ok(())
  }

  /// Blocks new requests for the time that the server names, or for a growing time.
  pub(crate) fn cool_down(&self, named: Option<Duration>) {
    let mut state = self.state();
    let now = Instant::now();
    let recovered = state
      .blocked_until
      .is_some_and(|until| now > until + LONGEST_COOL_DOWN);
    if recovered {
      state.next_cool_down = FIRST_COOL_DOWN;
    }
    let pause = named.unwrap_or(state.next_cool_down).min(LONGEST_COOL_DOWN);
    state.blocked_until = Some(now + pause);
    state.next_cool_down = (state.next_cool_down * 2).min(LONGEST_COOL_DOWN);
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[tokio::test(start_paused = true)]
  async fn a_burst_starts_at_once_and_the_rest_waits() {
    let pace = Pace::new(12.0, 4.0);
    let start = Instant::now();
    for _ in 0..12 {
      pace.wait_turn().await.unwrap();
    }
    assert_eq!(start.elapsed(), Duration::ZERO);
    for _ in 0..4 {
      pace.wait_turn().await.unwrap();
    }
    assert!(start.elapsed() >= Duration::from_millis(990));
  }

  #[tokio::test(start_paused = true)]
  async fn a_rate_limit_blocks_and_each_next_block_is_longer() {
    let pace = Pace::new(12.0, 4.0);
    pace.cool_down(None);
    assert!(matches!(
      pace.wait_turn().await,
      Err(Error::RateLimited { retry_after: Some(t) }) if t == FIRST_COOL_DOWN
    ));
    tokio::time::advance(FIRST_COOL_DOWN).await;
    pace.wait_turn().await.unwrap();
    pace.cool_down(None);
    tokio::time::advance(FIRST_COOL_DOWN).await;
    assert!(pace.wait_turn().await.is_err());
  }
}
