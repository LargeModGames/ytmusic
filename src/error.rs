use std::time::Duration;

/// A result with [`Error`] as its error.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What went wrong in a call. No variant holds a URL, a header or a cookie.
///
/// Most hosts need two questions only: [`Error::needs_sign_in`] and [`Error::is_transient`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
  /// The connection failed or broke.
  #[error("YouTube Music did not answer: {0}")]
  Network(#[source] NetworkError),
  /// The server was silent for too long.
  #[error("YouTube Music did not answer in time")]
  Timeout,
  /// The server blocks this client for a time. Until then, each call gives this error at
  /// once and sends nothing. Calls with an account, calls without one and stream lookups have
  /// a block of their own.
  #[error("YouTube Music rate limited this client (HTTP 429 Too Many Requests)")]
  RateLimited {
    /// The time until the next call can go out. `None` when the server did not tell it:
    /// the next call then gives the time that the client chose.
    retry_after: Option<Duration>,
  },
  /// The call reads or changes an account, and the client has no session.
  #[error("this needs a YouTube Music sign-in")]
  SignInRequired,
  /// The server no longer accepts the session that the client sent.
  #[error("the YouTube Music session ended, sign in again")]
  SessionExpired,
  /// The server answered with a status that has no variant of its own.
  #[error("YouTube Music answered HTTP {status}{}", reason.as_deref().map(|r| format!(": {r}")).unwrap_or_default())]
  Http {
    /// The HTTP status code.
    status: u16,
    /// The status word of the server, for example "FAILED_PRECONDITION".
    reason: Option<String>,
  },
  /// The answer had no part that the parser knows. The service changed, and only a new
  /// version of this crate can repair it.
  #[error("YouTube Music sent an unknown answer ({0})")]
  Shape(&'static str),
  /// The item does not exist, is private, or has no page.
  #[error("YouTube Music has no such item, or it is private")]
  NotFound,
  /// A text is not an id of this kind. No request was sent.
  #[error("not a valid {kind}")]
  InvalidId {
    /// The kind of the id, for example "video id".
    kind: &'static str,
  },
  /// The account has no permission, or the server did not apply the change.
  #[error("YouTube Music refused the change")]
  Rejected,
  /// The track has no stream for this client, for example because of its country.
  #[error("this track cannot be played: {reason}")]
  Unplayable {
    /// Why. Its text is English, for example "it is private".
    reason: UnplayableReason,
  },
  /// A session could not be made from the browser or the cookies.
  #[error("sign-in failed: {0}")]
  Login(String),
}

impl Error {
  pub(crate) fn network(error: reqwest::Error) -> Self {
    if error.is_timeout() {
      Error::Timeout
    } else {
      // The URL can carry a signed stream address.
      Error::Network(NetworkError(error.without_url()))
    }
  }

  /// True when a new try of the same read can succeed without a user action.
  ///
  /// The client already tried a read again before it gave the error, so wait first. For
  /// [`Error::RateLimited`], wait for its `retry_after`. Do not send a change again without
  /// a look at its result: the server can apply a change and lose the answer.
  pub fn is_transient(&self) -> bool {
    match self {
      Error::Network(_) | Error::Timeout | Error::RateLimited { .. } => true,
      Error::Http { status, .. } => *status == 429 || *status >= 500,
      _ => false,
    }
  }

  /// True when only a new sign-in can repair the failure.
  ///
  /// The client keeps the session. Remove it with
  /// [`YtMusic::set_session`](crate::YtMusic::set_session) to go on as a guest.
  pub fn needs_sign_in(&self) -> bool {
    matches!(self, Error::SignInRequired | Error::SessionExpired)
  }
}

/// A failure of the connection.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct NetworkError(reqwest::Error);

impl NetworkError {
  /// True when no connection was made, so the server did not get the call.
  pub fn is_connect(&self) -> bool {
    self.0.is_connect()
  }
}

/// Why a track has no stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum UnplayableReason {
  /// The track has an age limit.
  #[error("it has an age limit")]
  AgeLimit,
  /// The live stream did not start yet, or it ended.
  #[error("the live stream is not on air")]
  Offline,
  /// The track is private.
  #[error("it is private")]
  Private,
  /// Only paying members can play the track.
  #[error("it needs a paid membership")]
  Membership,
  /// The service does not offer the track in this country.
  #[error("it is not available in this country")]
  Country,
  /// The track is a live stream.
  #[error("live streams are not supported")]
  Live,
  /// The track has no audio file with an open address.
  #[error("there is no open audio file")]
  NoOpenFile,
  /// The audio file was replaced during the playback. A new call of
  /// [`YtMusic::playback`](crate::YtMusic::playback) can give the new one.
  #[error("its audio file changed")]
  FileChanged,
  /// The service gave no other reason.
  #[error("it is not available")]
  Unavailable,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_busy_host_is_transient_and_a_refusal_is_not() {
    let is_transient = |status| {
      let reason = None;
      Error::Http { status, reason }.is_transient()
    };
    assert!(is_transient(429) && is_transient(503));
    assert!(!is_transient(403) && !is_transient(404));
  }
}
