use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// One browser cookie. `Debug` shows the name only.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Cookie {
  name: String,
  value: String,
  domain: String,
  #[serde(default = "root_path")]
  path: String,
  /// Unix seconds. `None` is a cookie of the browser session.
  #[serde(default)]
  expires: Option<i64>,
}

fn root_path() -> String {
  "/".to_owned()
}

impl fmt::Debug for Cookie {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "Cookie({})", self.name)
  }
}

impl Cookie {
  /// A cookie for all paths of a domain, for example `.youtube.com`.
  pub fn new(name: impl Into<String>, value: impl Into<String>, domain: impl Into<String>) -> Self {
    Self {
      name: name.into(),
      value: value.into(),
      domain: domain.into(),
      path: root_path(),
      expires: None,
    }
  }

  /// Sets the path. The default is `/`.
  pub fn with_path(mut self, path: impl Into<String>) -> Self {
    self.path = path.into();
    self
  }

  /// Sets the expiry in Unix seconds. `None` is a cookie that ends with the browser.
  pub fn with_expiry(mut self, unix_seconds: Option<i64>) -> Self {
    self.expires = unix_seconds;
    self
  }

  /// The name. The value has no public reader, because it is a credential.
  pub fn name(&self) -> &str {
    &self.name
  }

  pub(crate) fn value(&self) -> &str {
    &self.value
  }

  /// Reads `name=value`, the form of a `Cookie` header.
  pub(super) fn from_pair(pair: &str) -> Option<Self> {
    let (name, value) = pair.trim().split_once('=')?;
    let usable = !name.is_empty() && is_header_safe(name) && is_header_safe(value);
    usable.then(|| Self::new(name, value, ".youtube.com"))
  }

  /// Reads one `Set-Cookie` header of a YouTube answer.
  pub(super) fn from_set_cookie(header: &str) -> Option<Self> {
    let mut parts = header.split(';');
    let mut cookie = Self::from_pair(parts.next()?)?;
    for part in parts {
      let (key, value) = part.trim().split_once('=').unwrap_or((part.trim(), ""));
      match key.to_ascii_lowercase().as_str() {
        "domain" => cookie.domain = format!(".{}", value.trim_start_matches('.')),
        "path" => cookie.path = value.to_owned(),
        // Only a removal is of interest here, and its date is many years ago. The exact
        // expiry stays with the server.
        "max-age" if value.trim().parse::<i64>().is_ok_and(|age| age <= 0) => {
          cookie.expires = Some(0);
        }
        "expires" if year_of(value).is_some_and(|year| year < this_year()) => {
          cookie.expires = Some(0);
        }
        _ => {}
      }
    }
    Some(cookie)
  }

  pub(super) fn is_removal(&self) -> bool {
    self.expires == Some(0) || self.value.is_empty() || self.value == "EXPIRED"
  }

  /// True for a cookie that a browser sends to music.youtube.com.
  pub(super) fn is_for_youtube(&self) -> bool {
    let domain = self.domain.trim_start_matches('.');
    matches!(domain, "youtube.com" | "music.youtube.com")
      && self.path == "/"
      && is_header_safe(&self.name)
      && is_header_safe(&self.value)
  }

  pub(super) fn same_slot(&self, other: &Self) -> bool {
    self.name == other.name
  }
}

/// The year of "Mon, 01-Jan-1990 00:00:00 GMT", also with spaces in the date.
fn year_of(date: &str) -> Option<u64> {
  let mut parts = date.split([' ', '-']);
  parts.find_map(|part| part.parse().ok().filter(|_| part.len() == 4))
}

fn this_year() -> u64 {
  let now = SystemTime::now().duration_since(UNIX_EPOCH);
  // One day back: a cookie that ends today must not look like one of an earlier year.
  1970 + now.unwrap_or_default().as_secs().saturating_sub(86_400) / 31_556_952
}

fn is_header_safe(text: &str) -> bool {
  text
    .bytes()
    .all(|b| (0x21..0x7f).contains(&b) && !matches!(b, b';' | b','))
    || text.is_empty()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_header_break_in_a_value_is_refused() {
    assert!(Cookie::from_pair("SID=a\r\nX: b").is_none());
    assert!(!Cookie::new("SID", "a\nb", ".youtube.com").is_for_youtube());
  }

  #[test]
  fn only_youtube_cookies_are_for_youtube() {
    for (domain, expected) in [
      (".youtube.com", true),
      ("music.youtube.com", true),
      (".google.com", false),
      ("notyoutube.com", false),
      ("accounts.youtube.com", false),
    ] {
      assert_eq!(
        Cookie::new("A", "b", domain).is_for_youtube(),
        expected,
        "{domain}"
      );
    }
  }
}
