use std::time::Duration;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What went wrong in a call. No variant holds a URL, a header or a cookie.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
  #[error("YouTube Music did not answer: {0}")]
  Network(#[source] reqwest::Error),
  #[error("YouTube Music did not answer in time")]
  Timeout,
  #[error("YouTube Music rate limited this client (HTTP 429 Too Many Requests)")]
  RateLimited { retry_after: Option<Duration> },
  /// The call reads or changes an account, and the client has no session.
  #[error("this needs a YouTube Music sign-in")]
  SignInRequired,
  /// The server no longer accepts the session that the client sent.
  #[error("the YouTube Music session ended, sign in again")]
  SessionExpired,
  #[error("YouTube Music answered HTTP {status}{}", reason.as_deref().map(|r| format!(": {r}")).unwrap_or_default())]
  Http { status: u16, reason: Option<String> },
  /// The answer had no part that the parser knows.
  #[error("YouTube Music sent an unknown answer ({0})")]
  Shape(&'static str),
  #[error("YouTube Music has no such item, or it is private")]
  NotFound,
  #[error("not a valid {kind}")]
  InvalidId { kind: &'static str },
  /// The account has no permission, or the server did not apply the change.
  #[error("YouTube Music refused the change")]
  Rejected,
  #[error("this track cannot be played: {reason}")]
  Unplayable { reason: String },
  #[error("sign-in failed: {0}")]
  Login(String),
}

impl Error {
  /// True when a new try of the same read can succeed without a user action.
  pub fn is_transient(&self) -> bool {
    match self {
      Error::Network(_) | Error::Timeout | Error::RateLimited { .. } => true,
      Error::Http { status, .. } => *status >= 500,
      _ => false,
    }
  }

  /// True when only a new sign-in can repair the failure.
  pub fn needs_sign_in(&self) -> bool {
    matches!(self, Error::SignInRequired | Error::SessionExpired)
  }
}

impl From<reqwest::Error> for Error {
  fn from(error: reqwest::Error) -> Self {
    if error.is_timeout() {
      Error::Timeout
    } else {
      // The URL can carry a signed stream address.
      Error::Network(error.without_url())
    }
  }
}
