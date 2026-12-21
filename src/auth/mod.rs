//! The signed-in state: the cookies of a YouTube Music web session.

mod cookies;
mod sign;

#[cfg(feature = "browser-login")]
pub mod browser;

use std::fmt;

use serde::{Deserialize, Serialize};

pub use cookies::Cookie;

use crate::{Error, Result};

const FORMAT: u32 = 1;

/// The Google login and channel that a session acts for.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
  /// The position of the Google login in a browser with more than one login.
  #[serde(default)]
  pub auth_user: u32,
  /// The brand account (channel) of that login. `None` is the login itself.
  #[serde(default)]
  pub page_id: Option<String>,
}

impl fmt::Debug for Identity {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Identity")
      .field("auth_user", &self.auth_user)
      .field("page_id", &self.page_id.as_ref().map(|_| "***"))
      .finish()
  }
}

/// A signed-in web session.
///
/// The serialized form holds live credentials. Store it in a file that only the
/// user can read, and never log it. `Debug` shows no value.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
  format: u32,
  cookies: Vec<Cookie>,
  #[serde(default)]
  identity: Identity,
  /// The browser that signed in. The server sees the same one on each call.
  #[serde(default)]
  user_agent: Option<String>,
  /// The id of the Google login inside the web session. It is a part of the signature.
  #[serde(default)]
  user_session_id: Option<String>,
}

impl fmt::Debug for Session {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("Session")
      .field("cookies", &self.cookies.len())
      .field("identity", &self.identity)
      .finish_non_exhaustive()
  }
}

impl Session {
  /// Makes a session from the cookies of a browser or web view that is signed in.
  /// Cookies of other sites are dropped.
  pub fn from_cookies(cookies: impl IntoIterator<Item = Cookie>) -> Result<Self> {
    let mut session = Self {
      format: FORMAT,
      cookies: Vec::new(),
      identity: Identity::default(),
      user_agent: None,
      user_session_id: None,
    };
    for cookie in cookies {
      if cookie.is_for_youtube() {
        session.put(cookie);
      }
    }
    if session.is_signed_in() {
      Ok(session)
    } else {
      Err(Error::Login(
        "the browser holds no YouTube Music sign-in".to_owned(),
      ))
    }
  }

  /// Makes a session from the text of a `Cookie` request header.
  pub fn from_cookie_header(header: &str) -> Result<Self> {
    Self::from_cookies(header.split(';').filter_map(Cookie::from_pair))
  }

  /// True when the cookies that sign a request are present.
  pub fn is_signed_in(&self) -> bool {
    self.api_secret().is_some() && self.value("LOGIN_INFO").is_some()
  }

  /// True when this build can read the stored form.
  pub fn is_supported(&self) -> bool {
    self.format <= FORMAT
  }

  pub fn identity(&self) -> &Identity {
    &self.identity
  }

  /// Selects another login or channel of the same web session.
  pub fn with_identity(mut self, identity: Identity) -> Self {
    if identity.auth_user != self.identity.auth_user {
      self.user_session_id = None;
    }
    self.identity = identity;
    self
  }

  pub fn with_user_agent(mut self, user_agent: impl Into<String>) -> Self {
    self.user_agent = Some(user_agent.into());
    self
  }

  pub(crate) fn user_agent(&self) -> Option<&str> {
    self.user_agent.as_deref()
  }

  fn value(&self, name: &str) -> Option<&str> {
    self
      .cookies
      .iter()
      .find(|cookie| cookie.name() == name)
      .map(Cookie::value)
  }

  fn api_secret(&self) -> Option<&str> {
    self
      .value("SAPISID")
      .or_else(|| self.value("__Secure-3PAPISID"))
  }

  /// Adds or replaces one cookie. Returns true when the stored value changed.
  fn put(&mut self, cookie: Cookie) -> bool {
    match self.cookies.iter_mut().find(|old| old.same_slot(&cookie)) {
      Some(old) if *old == cookie => false,
      Some(old) => {
        let changed = old.value() != cookie.value();
        *old = cookie;
        changed
      }
      None => {
        self.cookies.push(cookie);
        true
      }
    }
  }

  /// Takes over the cookies that the server rotates. A removal is ignored: one bad
  /// answer must not destroy a login, and a dead session shows itself on the next call.
  pub(crate) fn merge_set_cookies<'a>(&mut self, headers: impl Iterator<Item = &'a str>) -> bool {
    let mut changed = false;
    for cookie in headers.filter_map(Cookie::from_set_cookie) {
      if cookie.is_for_youtube() && !cookie.is_removal() {
        changed |= self.put(cookie);
      }
    }
    changed
  }

  /// Learns the login id from the `datasyncId` of an answer: `<page>||<login>` or `<login>||`.
  pub(crate) fn learn_data_sync_id(&mut self, id: &str) -> bool {
    let Some((first, second)) = id.split_once("||") else {
      return false;
    };
    let login = if second.is_empty() { first } else { second };
    if login.is_empty() || self.user_session_id.as_deref() == Some(login) {
      return false;
    }
    self.user_session_id = Some(login.to_owned());
    true
  }

  /// The `Cookie` header for a YouTube host.
  pub(crate) fn cookie_header(&self) -> String {
    let mut header = String::new();
    for cookie in &self.cookies {
      if !header.is_empty() {
        header.push_str("; ");
      }
      header.push_str(cookie.name());
      header.push('=');
      header.push_str(cookie.value());
    }
    if self.value("SOCS").is_none() {
      header.push_str("; SOCS=CAI");
    }
    header
  }

  /// The `Authorization` header that proves the cookies for one origin.
  pub(crate) fn authorization(&self, origin: &str, unix_seconds: u64) -> Option<String> {
    let main = self.api_secret()?;
    let secrets = [
      ("SAPISIDHASH", Some(main)),
      ("SAPISID1PHASH", self.value("__Secure-1PAPISID")),
      ("SAPISID3PHASH", self.value("__Secure-3PAPISID")),
    ];
    let parts: Vec<String> = secrets
      .into_iter()
      .filter_map(|(scheme, secret)| {
        let hash = sign::api_hash(
          secret?,
          origin,
          unix_seconds,
          self.user_session_id.as_deref(),
        );
        Some(format!("{scheme} {hash}"))
      })
      .collect();
    Some(parts.join(" "))
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use super::*;

  pub(crate) fn session() -> Session {
    Session::from_cookie_header("SAPISID=api-secret; LOGIN_INFO=login-secret; SID=sid-secret")
      .unwrap()
  }

  #[test]
  fn debug_output_holds_no_secret() {
    let session = session().with_identity(Identity {
      auth_user: 1,
      page_id: Some("112233".to_owned()),
    });
    let text = format!("{session:?} {:?}", session.cookies);
    for secret in ["api-secret", "login-secret", "sid-secret", "112233"] {
      assert!(!text.contains(secret), "{text}");
    }
  }

  #[test]
  fn cookies_without_a_sign_in_are_refused() {
    let error = Session::from_cookie_header("SID=x; SOCS=CAI").unwrap_err();
    assert!(!error.to_string().contains('x') || matches!(error, Error::Login(_)));
  }

  #[test]
  fn a_session_survives_its_stored_form() {
    let session = session().with_user_agent("Agent/1");
    let stored = serde_json::to_string(&session).unwrap();
    let back: Session = serde_json::from_str(&stored).unwrap();
    assert_eq!(back, session);
    assert!(back.is_signed_in() && back.is_supported());
  }

  #[test]
  fn a_rotated_cookie_replaces_the_old_value_and_a_removal_does_not() {
    let mut session = session();
    let rotated = "SID=new; Domain=.youtube.com; Path=/; Secure";
    assert!(session.merge_set_cookies([rotated].into_iter()));
    assert!(!session.merge_set_cookies([rotated].into_iter()));
    let removal = "SAPISID=EXPIRED; Domain=.youtube.com; Path=/; Max-Age=0";
    let foreign = "SID=other; Domain=.google.com; Path=/";
    assert!(!session.merge_set_cookies([removal, foreign].into_iter()));
    assert_eq!(session.value("SID"), Some("new"));
    assert_eq!(session.value("SAPISID"), Some("api-secret"));
  }

  #[test]
  fn the_login_id_is_read_from_both_forms() {
    let mut session = session();
    assert!(session.learn_data_sync_id("123||"));
    assert!(!session.learn_data_sync_id("999||123"));
    assert!(!session.learn_data_sync_id("||"));
    let header = session
      .authorization("https://music.youtube.com", 1)
      .unwrap();
    assert!(header.starts_with("SAPISIDHASH 1_"));
    assert!(header.ends_with("_u"));
  }
}
