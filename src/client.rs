use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;

use crate::auth::Session;
use crate::json::Nav;
use crate::pace::Pace;
use crate::playback::Avoided;
use crate::transport::MUSIC_ORIGIN;
use crate::{Error, Result};

const PLAYER_ORIGIN: &str = "https://www.youtube.com";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(20);
/// A host can hold the first call and not poll it, so the others do not wait for it forever.
const VISITOR_WAIT: Duration = Duration::from_secs(5);

/// The client. A clone shares the connections, the session and the request pace.
#[derive(Clone)]
pub struct YtMusic {
  pub(crate) inner: Arc<Inner>,
}

pub(crate) struct Inner {
  pub(crate) http: reqwest::Client,
  pub(crate) base_url: String,
  /// The host of the stream lookups.
  pub(crate) player_url: String,
  pub(crate) region: Option<String>,
  /// The pace of the catalog and account calls.
  pub(crate) pace: Arc<Pace>,
  /// The pace of the stream lookups. They never send the session, so each one is a guest call.
  pub(crate) player_pace: Arc<Pace>,
  pub(crate) avoided: Avoided,
  visitor: Mutex<Option<String>>,
  /// The call that learns the visitor id holds it, see [`Inner::visitor_turn`].
  visitor_turn: tokio::sync::Mutex<()>,
  session: Mutex<SessionSlot>,
  changes: watch::Sender<u64>,
}

#[derive(Default)]
struct SessionSlot {
  session: Option<Session>,
  /// Rises on a sign-in, a sign-out and a switch, so a late answer of the old
  /// session cannot write into the new one.
  epoch: u64,
}

impl fmt::Debug for YtMusic {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("YtMusic")
      .field("signed_in", &self.is_signed_in())
      .finish_non_exhaustive()
  }
}

/// Options for [`YtMusic`].
#[derive(Debug, Default)]
pub struct Builder {
  session: Option<Session>,
  region: Option<String>,
  visitor_id: Option<String>,
  base_url: Option<String>,
}

impl Builder {
  /// Starts signed in.
  pub fn session(mut self, session: Option<Session>) -> Self {
    self.session = session;
    self
  }

  /// The two-letter country for charts and availability. The default is the
  /// country of the IP address.
  pub fn region(mut self, region: impl Into<String>) -> Self {
    self.region = Some(region.into().to_uppercase());
    self
  }

  /// Restores the anonymous visitor of an earlier run, see [`YtMusic::visitor_id`]. A stored
  /// [`Continuation`](crate::model::Continuation) works only with the visitor that it came from.
  pub fn visitor_id(mut self, id: Option<String>) -> Self {
    self.visitor_id = id;
    self
  }

  /// Sends the API calls to another host, for example a mock server in a test.
  pub fn base_url(mut self, url: impl Into<String>) -> Self {
    self.base_url = Some(url.into());
    self
  }

  /// Makes the client. It sends no request.
  pub fn build(self) -> Result<YtMusic> {
    let http = reqwest::Client::builder()
      .connect_timeout(CONNECT_TIMEOUT)
      .timeout(TIMEOUT)
      .redirect(reqwest::redirect::Policy::none())
      .build()
      .map_err(Error::network)?;
    Ok(YtMusic {
      inner: Arc::new(Inner {
        http,
        player_url: self
          .base_url
          .clone()
          .unwrap_or_else(|| PLAYER_ORIGIN.to_owned()),
        base_url: self.base_url.unwrap_or_else(|| MUSIC_ORIGIN.to_owned()),
        region: self.region,
        // One page can need several calls at once. The server accepted 210 searches at this rate.
        pace: Arc::new(Pace::new(12.0, 3.0)),
        // The server permits a guest approximately 300 lookups an hour: 30 at once and
        // 270 at this rate in the first hour.
        player_pace: Arc::new(Pace::new(30.0, 0.075)),
        avoided: Avoided::default(),
        visitor: Mutex::new(self.visitor_id),
        visitor_turn: tokio::sync::Mutex::default(),
        session: Mutex::new(SessionSlot {
          session: self.session,
          epoch: 0,
        }),
        changes: watch::Sender::new(0),
      }),
    })
  }
}

impl YtMusic {
  /// A client without an account.
  pub fn new() -> Result<Self> {
    Self::builder().build()
  }

  /// Starts with a session, a region or a stored visitor id.
  pub fn builder() -> Builder {
    Builder::default()
  }

  /// The same client without its account, for example for a search that must not go into the
  /// history of the account. It starts with the same visitor id and shares the request pace.
  /// A block is not shared: a refusal of the guest does not stop the calls of the account, and a
  /// refusal of the account does not stop the guest. Stream lookups never send the session, so
  /// both clients share the block of the lookups.
  pub fn guest(&self) -> Self {
    let inner = &self.inner;
    Self {
      inner: Arc::new(Inner {
        http: inner.http.clone(),
        base_url: inner.base_url.clone(),
        player_url: inner.player_url.clone(),
        region: inner.region.clone(),
        pace: Arc::clone(&inner.pace),
        player_pace: Arc::clone(&inner.player_pace),
        avoided: Avoided::default(),
        visitor: Mutex::new(inner.visitor_id()),
        visitor_turn: tokio::sync::Mutex::default(),
        session: Mutex::default(),
        changes: watch::Sender::new(0),
      }),
    }
  }

  /// True when there is a session. The server can still refuse it.
  pub fn is_signed_in(&self) -> bool {
    self.inner.slot().session.is_some()
  }

  /// The session with the newest cookies. Store it after each [`YtMusic::session_changes`].
  pub fn session(&self) -> Option<Session> {
    self.inner.slot().session.clone()
  }

  /// Signs in, switches the account, or signs out with `None`. A sign-out forgets the session
  /// here. It stays valid on the server until the user ends it there.
  pub fn set_session(&self, session: Option<Session>) {
    {
      let mut slot = self.inner.slot();
      slot.session = session;
      slot.epoch += 1;
    }
    self.inner.changes.send_modify(|revision| *revision += 1);
  }

  /// Wakes up when [`YtMusic::session`] or [`YtMusic::visitor_id`] must be stored again, for
  /// example after the server rotated a cookie or named a new guest.
  pub fn session_changes(&self) -> watch::Receiver<u64> {
    self.inner.changes.subscribe()
  }

  /// The id that the server gave to this client. It is `None` until the first answer.
  ///
  /// It keeps recommendations and playback stable without an account, and each
  /// [`Continuation`](crate::model::Continuation) belongs to it. Store it, and restore it with
  /// [`Builder::visitor_id`]. It is not a credential, but it identifies this client.
  pub fn visitor_id(&self) -> Option<String> {
    self.inner.visitor_id()
  }
}

impl Inner {
  fn slot(&self) -> MutexGuard<'_, SessionSlot> {
    self.session.lock().unwrap_or_else(PoisonError::into_inner)
  }

  pub(crate) fn session_snapshot(&self) -> (Option<Session>, u64) {
    let slot = self.slot();
    (slot.session.clone(), slot.epoch)
  }

  /// Changes the session that a request used, unless it was replaced since.
  pub(crate) fn update_session(&self, epoch: u64, change: impl FnOnce(&mut Session) -> bool) {
    let changed = {
      let mut slot = self.slot();
      let current = slot.epoch == epoch;
      slot
        .session
        .as_mut()
        .filter(|_| current)
        .is_some_and(change)
    };
    if changed {
      self.changes.send_modify(|revision| *revision += 1);
    }
  }

  pub(crate) fn visitor_id(&self) -> Option<String> {
    self
      .visitor
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .clone()
  }

  /// Lets one call after the other pass until a visitor id is known. A page token works
  /// only with the visitor id of its answer, and two first calls get two ids.
  pub(crate) async fn visitor_turn(&self) -> Option<tokio::sync::MutexGuard<'_, ()>> {
    if self.visitor_id().is_some() {
      return None;
    }
    let turn = tokio::time::timeout(VISITOR_WAIT, self.visitor_turn.lock())
      .await
      .ok()?;
    self.visitor_id().is_none().then_some(turn)
  }

  /// Keeps the visitor id of a player answer, unless a catalog call learns one now.
  pub(crate) fn offer_visitor_id(&self, answer: &Value) {
    if let Ok(_turn) = self.visitor_turn.try_lock() {
      self.learn_visitor_id(answer);
    }
  }

  pub(crate) fn learn_visitor_id(&self, answer: &Value) {
    let Some(id) = answer.str_at("responseContext.visitorData") else {
      return;
    };
    {
      let mut visitor = self.visitor.lock().unwrap_or_else(PoisonError::into_inner);
      if visitor.is_some() {
        return;
      }
      *visitor = Some(id.to_owned());
    }
    self.changes.send_modify(|revision| *revision += 1);
  }
}
