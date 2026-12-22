//! One HTTP path for every API call: identity, pace, retries and error mapping.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::{
  AUTHORIZATION, CONTENT_TYPE, COOKIE, HeaderMap, HeaderValue, LOCATION, ORIGIN, RETRY_AFTER,
  SET_COOKIE, USER_AGENT,
};
use serde_json::{Value, json};

use crate::client::YtMusic;
use crate::clients::{ClientInfo, WEB_REMIX};
use crate::json::Nav;
use crate::pace::Side;
use crate::{Error, Result};

pub(crate) const MUSIC_ORIGIN: &str = "https://music.youtube.com";
const TRIES: u32 = 3;
const FIRST_BACKOFF: Duration = Duration::from_millis(300);

/// What a call does with the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Access {
  /// Never sends the session.
  Anonymous,
  /// Sends the session when there is one.
  Optional,
  /// Fails without a session.
  Account,
}

/// One API call.
pub(crate) struct Call<'a> {
  endpoint: &'a str,
  body: Value,
  access: Access,
  client: &'static ClientInfo,
  fields: Option<String>,
  /// A write is sent once: a second try can apply the change twice.
  write: bool,
}

impl<'a> Call<'a> {
  /// A read that works without an account. A session makes the answer personal.
  pub(crate) fn read(endpoint: &'a str, body: Value) -> Self {
    Self {
      endpoint,
      body,
      access: Access::Optional,
      client: &WEB_REMIX,
      fields: None,
      write: false,
    }
  }

  /// A read of account data.
  pub(crate) fn account(endpoint: &'a str, body: Value) -> Self {
    Self {
      access: Access::Account,
      ..Self::read(endpoint, body)
    }
  }

  /// A change of account data. It has no automatic second try.
  pub(crate) fn write(endpoint: &'a str, body: Value) -> Self {
    Self {
      write: true,
      ..Self::account(endpoint, body)
    }
  }

  /// Ask the server for only the parts of a large response the parser uses.
  pub(crate) fn fields(mut self, fields: String) -> Self {
    self.fields = Some(fields);
    self
  }

  /// Sends the call as another client and without the session.
  pub(crate) fn by_client(mut self, client: &'static ClientInfo) -> Self {
    self.client = client;
    self.access = Access::Anonymous;
    self
  }
}

fn unix_now() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |elapsed| elapsed.as_secs())
}

fn header(text: &str) -> Result<HeaderValue> {
  let mut value = HeaderValue::from_str(text)
    .map_err(|_| Error::Login("the stored session is damaged".to_owned()))?;
  value.set_sensitive(true);
  Ok(value)
}

impl YtMusic {
  /// Sends a call and returns the JSON of a good answer.
  pub(crate) async fn send(&self, call: Call<'_>) -> Result<Value> {
    if call.access == Access::Account && !self.is_signed_in() {
      return Err(Error::SignInRequired);
    }
    let mut wait = FIRST_BACKOFF;
    for attempt in 1.. {
      let turn = self.inner.visitor_turn().await;
      let side = if call.access != Access::Anonymous && self.is_signed_in() {
        Side::Account
      } else {
        Side::Guest
      };
      self.inner.pace.wait_turn(side).await?;
      let result = self.send_once(&call).await;
      let error = match result {
        Ok(answer) => return Ok(answer),
        Err(error) => error,
      };
      let unsent = matches!(&error, Error::Network(e) if e.is_connect());
      let again = match &error {
        Error::RateLimited { retry_after } => {
          self.inner.pace.cool_down(side, *retry_after);
          false
        }
        _ if call.write => unsent,
        other => other.is_transient(),
      };
      if !again || attempt >= TRIES {
        return Err(error);
      }
      drop(turn);
      log::debug!(
        "{} failed ({error}), try {} follows",
        call.endpoint,
        attempt + 1
      );
      tokio::time::sleep(wait).await;
      wait *= 3;
    }
    unreachable!("the loop returns on its last try")
  }

  /// Follows a page token on the endpoint that issued it.
  pub(crate) async fn send_continuation(
    &self,
    endpoint: &str,
    token: &str,
    access: Access,
  ) -> Result<Value> {
    let call = Call::read(endpoint, json!({ "continuation": token }));
    self.send(Call { access, ..call }).await
  }

  async fn send_once(&self, call: &Call<'_>) -> Result<Value> {
    let inner = &self.inner;
    let (session, epoch) = match call.access {
      Access::Anonymous => (None, 0),
      _ => inner.session_snapshot(),
    };
    let visitor = inner.visitor_id();

    let mut client = json!({
      "clientName": call.client.name,
      "clientVersion": call.client.version,
      "hl": "en",
    });
    if let Some(region) = &inner.region {
      client["gl"] = json!(region);
    }
    if let Some(visitor) = &visitor {
      client["visitorData"] = json!(visitor);
    }
    let mut user = json!({});
    if let Some(page) = session.as_ref().and_then(|s| s.identity().page_id.as_ref()) {
      user["onBehalfOfUser"] = json!(page);
    }
    let mut body = call.body.clone();
    body["context"] = json!({ "client": client, "user": user });

    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers.insert(ORIGIN, HeaderValue::from_static(MUSIC_ORIGIN));
    headers.insert(
      "X-YouTube-Client-Name",
      HeaderValue::from(call.client.number),
    );
    headers.insert(
      "X-YouTube-Client-Version",
      HeaderValue::from_static(call.client.version),
    );
    if let Some(visitor) = &visitor {
      headers.insert("X-Goog-Visitor-Id", header(visitor)?);
    }
    let mut user_agent = call.client.user_agent;
    match &session {
      Some(session) => {
        user_agent = session.user_agent().unwrap_or(user_agent);
        headers.insert(COOKIE, header(&session.cookie_header())?);
        let proof = session
          .authorization(MUSIC_ORIGIN, unix_now())
          .ok_or(Error::SessionExpired)?;
        headers.insert(AUTHORIZATION, header(&proof)?);
        headers.insert("X-Origin", HeaderValue::from_static(MUSIC_ORIGIN));
        headers.insert(
          "X-Goog-AuthUser",
          HeaderValue::from(session.identity().auth_user),
        );
        if let Some(page) = &session.identity().page_id {
          headers.insert("X-Goog-PageId", header(page)?);
        }
      }
      // The consent choice "reject all". Without it the EU gets a consent page.
      None => {
        headers.insert(COOKIE, HeaderValue::from_static("SOCS=CAI"));
      }
    }
    headers.insert(USER_AGENT, header(user_agent)?);

    let url = format!(
      "{}/youtubei/v1/{}?prettyPrint=false",
      inner.base_url, call.endpoint
    );
    let mut request = inner.http.post(url);
    if let Some(fields) = &call.fields {
      request = request.query(&[("fields", fields)]);
    }
    let response = request
      .headers(headers)
      .body(body.to_string())
      .send()
      .await
      .map_err(Error::network)?;

    let status = response.status();
    if session.is_some() {
      let rotated: Vec<String> = response
        .headers()
        .get_all(SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok().map(str::to_owned))
        .collect();
      inner.update_session(epoch, |s| {
        s.merge_set_cookies(rotated.iter().map(String::as_str))
      });
    }
    if !status.is_success() {
      log::debug!("{} got HTTP {status}", call.endpoint);
    }
    if status.is_redirection() {
      let target = response
        .headers()
        .get(LOCATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
      return Err(if target.contains("/sorry") {
        Error::RateLimited { retry_after: None }
      } else {
        Error::Http {
          status: status.as_u16(),
          reason: None,
        }
      });
    }
    let retry_after = response
      .headers()
      .get(RETRY_AFTER)
      .and_then(|value| value.to_str().ok()?.trim().parse().ok())
      .map(Duration::from_secs);
    let bytes = response.bytes().await.map_err(Error::network)?;
    let answer: Option<Value> = serde_json::from_slice(&bytes).ok();
    if !status.is_success() {
      let signed_in = session.is_some();
      return Err(http_error(
        call.client,
        status.as_u16(),
        answer.as_ref(),
        retry_after,
        signed_in,
      ));
    }
    let answer = answer.ok_or(Error::Shape("the answer is not JSON"))?;
    inner.learn_visitor_id(&answer);
    if session.is_some() && call.access == Access::Account && asks_for_sign_in(&answer) {
      return Err(Error::SessionExpired);
    }
    Ok(answer)
  }
}

/// Maps a bad status. The reason is the status word of the API, never its message:
/// the message can hold account data.
fn http_error(
  client: &ClientInfo,
  status: u16,
  answer: Option<&Value>,
  retry_after: Option<Duration>,
  signed_in: bool,
) -> Error {
  let reason = answer
    .and_then(|a| a.str_at("error.status"))
    .map(str::to_owned);
  match status {
    429 => Error::RateLimited { retry_after },
    401 if signed_in => Error::SessionExpired,
    401 => Error::SignInRequired,
    // Without an account, the web client gets 403 only when the server blocks this guest.
    // An app can get it for a page that it does not serve.
    403 if !signed_in && client.name == WEB_REMIX.name => Error::RateLimited { retry_after },
    404 => Error::NotFound,
    _ => Error::Http { status, reason },
  }
}

/// A signed-out account page is a normal answer that holds a sign-in button.
fn asks_for_sign_in(answer: &Value) -> bool {
  answer
    .find("messageRenderer")
    .is_some_and(|message| message.find("signInEndpoint").is_some())
}

#[cfg(test)]
mod tests {
  use std::sync::atomic::{AtomicUsize, Ordering};

  use super::*;
  use crate::auth::{Identity, Session};
  use crate::testing::{Mock, Reply};

  fn read() -> Call<'static> {
    Call::read("browse", json!({ "browseId": "X" }))
  }

  #[tokio::test]
  async fn a_guest_call_sends_no_credentials_and_keeps_the_visitor() {
    let answer = json!({ "responseContext": { "visitorData": "visitor-1" } });
    let mock = Mock::start([Reply::json(&answer), Reply::json(&answer)]).await;
    let client = mock.guest();
    client.send(read()).await.unwrap();
    client.send(read()).await.unwrap();
    let requests = mock.requests();
    assert_eq!(requests[0].header("cookie"), Some("SOCS=CAI"));
    assert_eq!(requests[0].header("authorization"), None);
    assert_eq!(requests[0].header("x-goog-visitor-id"), None);
    assert_eq!(requests[1].header("x-goog-visitor-id"), Some("visitor-1"));
    assert_eq!(
      requests[1].json().str_at("context.client.visitorData"),
      Some("visitor-1")
    );
    assert_eq!(requests[1].json().str_at("browseId"), Some("X"));
  }

  #[tokio::test]
  async fn the_first_visitor_id_wakes_the_host() {
    let answer = json!({ "responseContext": { "visitorData": "visitor-1" } });
    let mock = Mock::with(move |_| Reply::json(&answer)).await;
    let client = mock.guest();
    let mut changes = client.session_changes();
    client.send(read()).await.unwrap();
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    client.send(read()).await.unwrap();
    assert!(!changes.has_changed().unwrap());
  }

  /// A server that gives each request without a visitor id a new one.
  async fn visitors() -> Mock {
    let count = AtomicUsize::new(0);
    Mock::with(move |request| {
      let visitor = match request.header("x-goog-visitor-id") {
        Some(known) => known.to_owned(),
        None => format!("visitor-{}", count.fetch_add(1, Ordering::SeqCst)),
      };
      Reply::json(&json!({ "responseContext": { "visitorData": visitor } }))
    })
    .await
  }

  #[tokio::test]
  async fn calls_that_start_together_get_one_visitor() {
    let mock = visitors().await;
    let client = mock.guest();
    let (a, b, c) = tokio::join!(
      client.send(read()),
      client.send(read()),
      client.send(read())
    );
    for answer in [a, b, c] {
      let visitor = answer.unwrap()["responseContext"]["visitorData"].clone();
      assert_eq!(visitor, "visitor-0");
    }
    assert_eq!(client.visitor_id().as_deref(), Some("visitor-0"));
  }

  #[tokio::test(start_paused = true)]
  async fn a_first_call_that_is_not_polled_does_not_stop_the_others() {
    let client = YtMusic::new().unwrap();
    let first = client.inner.visitor_turn().await;
    assert!(first.is_some());
    let next = tokio::time::timeout(Duration::from_secs(60), client.inner.visitor_turn());
    assert!(next.await.is_ok());
  }

  #[tokio::test]
  async fn a_failed_first_call_lets_the_next_one_learn_the_visitor() {
    let answer = json!({ "responseContext": { "visitorData": "visitor-1" } });
    let mock = Mock::start([
      Reply::new(400, "{}"),
      Reply::json(&answer),
      Reply::json(&answer),
    ])
    .await;
    let client = mock.guest();
    let (a, b, c) = tokio::join!(
      client.send(read()),
      client.send(read()),
      client.send(read())
    );
    assert!(a.is_err() && b.is_ok() && c.is_ok());
    let requests = mock.requests();
    let sent: Vec<_> = requests
      .iter()
      .map(|r| r.header("x-goog-visitor-id"))
      .collect();
    assert_eq!(sent, [None, None, Some("visitor-1")]);
  }

  #[tokio::test]
  async fn a_rate_limit_of_the_first_call_stops_the_calls_that_wait_for_it() {
    let mock = Mock::with(|_| Reply::new(429, "")).await;
    let client = mock.guest();
    let (a, b) = tokio::join!(client.send(read()), client.send(read()));
    for result in [a, b] {
      assert!(matches!(result, Err(Error::RateLimited { .. })));
    }
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn a_brand_account_is_named_in_the_header_and_the_body() {
    let mock = Mock::start([Reply::json(&json!({}))]).await;
    let session = crate::auth::tests::session().with_identity(Identity {
      auth_user: 1,
      page_id: Some("42".to_owned()),
    });
    mock.with_session(session).send(read()).await.unwrap();
    let request = &mock.requests()[0];
    assert_eq!(request.header("x-goog-authuser"), Some("1"));
    assert_eq!(request.header("x-goog-pageid"), Some("42"));
    assert_eq!(
      request.json().str_at("context.user.onBehalfOfUser"),
      Some("42")
    );
    assert!(
      request
        .header("authorization")
        .unwrap()
        .starts_with("SAPISIDHASH ")
    );
    assert!(request.header("cookie").unwrap().contains("SID=sid-secret"));
  }

  #[tokio::test]
  async fn another_client_never_gets_the_session() {
    let mock = Mock::start([Reply::json(&json!({}))]).await;
    let call = read().by_client(&crate::clients::ANDROID_MUSIC);
    mock.signed_in().send(call).await.unwrap();
    let request = &mock.requests()[0];
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("cookie"), Some("SOCS=CAI"));
  }

  #[tokio::test]
  async fn an_account_call_without_a_session_sends_nothing() {
    let mock = Mock::start([]).await;
    let result = mock.guest().send(Call::account("browse", json!({}))).await;
    assert!(matches!(result, Err(Error::SignInRequired)));
    assert!(mock.requests().is_empty());
  }

  #[tokio::test]
  async fn a_read_is_tried_again_and_a_write_is_not() {
    let failing = || [Reply::new(503, "{}"), Reply::json(&json!({ "ok": true }))];
    let mock = Mock::start(failing()).await;
    mock.signed_in().send(read()).await.unwrap();
    assert_eq!(mock.requests().len(), 2);

    let mock = Mock::start(failing()).await;
    let result = mock
      .signed_in()
      .send(Call::write("like/like", json!({})))
      .await;
    assert!(matches!(result, Err(Error::Http { status: 503, .. })));
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn a_rate_limit_stops_the_next_call_before_it_is_sent() {
    let mock = Mock::start([Reply::new(429, "").header("Retry-After", "30")]).await;
    let client = mock.guest();
    let first = client.send(read()).await;
    assert!(matches!(
      first,
      Err(Error::RateLimited { retry_after: Some(t) }) if t == Duration::from_secs(30)
    ));
    assert!(matches!(
      client.send(read()).await,
      Err(Error::RateLimited { .. })
    ));
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn parallel_refusals_start_one_short_block() {
    let mock = Mock::with(|_| Reply::new(429, "")).await;
    let client = YtMusic::builder()
      .base_url(&mock.url)
      .visitor_id(Some("visitor-1".to_owned()))
      .build()
      .unwrap();
    let send = || client.send(read());
    let (a, b, c, d, e) = tokio::join!(send(), send(), send(), send(), send());
    for result in [a, b, c, d, e] {
      assert!(matches!(
        result,
        Err(Error::RateLimited { retry_after: None })
      ));
    }
    assert_eq!(mock.requests().len(), 5);
    assert!(matches!(
      client.send(read()).await,
      Err(Error::RateLimited { retry_after: Some(t) }) if t <= Duration::from_secs(60)
    ));
  }

  #[tokio::test]
  async fn only_a_refused_web_client_pauses_the_catalog() {
    let ok = Reply::json(&json!({}));
    let mock = Mock::start([Reply::new(403, "{}"), ok, Reply::new(403, "{}")]).await;
    let client = mock.guest();
    let app = read().by_client(&crate::clients::ANDROID_MUSIC);
    let refused = client.send(app).await;
    assert!(matches!(refused, Err(Error::Http { status: 403, .. })));
    client.send(read()).await.unwrap();
    for _ in 0..2 {
      let blocked = client.send(read()).await;
      assert!(matches!(blocked, Err(Error::RateLimited { .. })));
    }
    assert_eq!(mock.requests().len(), 3);
  }

  #[tokio::test]
  async fn a_refused_guest_does_not_stop_the_account() {
    let mock = Mock::with(|request| match request.header("authorization") {
      Some(_) => Reply::json(&json!({})),
      None => Reply::new(403, "{}"),
    })
    .await;
    let account = mock.signed_in();
    let refused = account.guest().send(read()).await;
    assert!(matches!(refused, Err(Error::RateLimited { .. })));
    account.send(read()).await.unwrap();
    // The next guest side and a call of the account client without the session are the same guest.
    let app = read().by_client(&crate::clients::ANDROID_MUSIC);
    for blocked in [account.guest().send(read()).await, account.send(app).await] {
      assert!(matches!(blocked, Err(Error::RateLimited { .. })));
    }
    assert_eq!(mock.requests().len(), 2);
  }

  #[tokio::test]
  async fn a_refused_account_does_not_stop_the_guest() {
    let mock = Mock::with(|request| match request.header("authorization") {
      Some(_) => Reply::new(429, ""),
      None => Reply::json(&json!({})),
    })
    .await;
    let account = mock.signed_in();
    for _ in 0..2 {
      let refused = account.send(read()).await;
      assert!(matches!(refused, Err(Error::RateLimited { .. })));
    }
    account.guest().send(read()).await.unwrap();
    assert_eq!(mock.requests().len(), 2);
  }

  #[tokio::test]
  async fn a_sign_in_page_in_an_account_answer_ends_the_session() {
    let page = json!({ "contents": { "messageRenderer": { "button": { "signInEndpoint": {} } } } });
    let mock = Mock::start([Reply::json(&page), Reply::json(&page)]).await;
    let client = mock.signed_in();
    let result = client.send(Call::account("browse", json!({}))).await;
    assert!(matches!(result, Err(Error::SessionExpired)));
    // A public page can hold the same button and stays readable.
    client.send(read()).await.unwrap();
  }

  #[tokio::test]
  async fn a_rotated_cookie_is_kept_and_reported() {
    let rotated = "SID=rotated; Domain=.youtube.com; Path=/; Secure; HttpOnly";
    let mock = Mock::start([
      Reply::json(&json!({})).header("Set-Cookie", rotated),
      Reply::json(&json!({})),
    ])
    .await;
    let client = mock.signed_in();
    let mut changes = client.session_changes();
    client.send(read()).await.unwrap();
    assert!(changes.has_changed().unwrap());
    changes.mark_unchanged();
    client.send(read()).await.unwrap();
    assert!(!changes.has_changed().unwrap());
    assert!(
      mock.requests()[1]
        .header("cookie")
        .unwrap()
        .contains("SID=rotated")
    );
  }

  #[tokio::test]
  async fn a_late_answer_does_not_write_into_the_next_session() {
    let mock = Mock::start([]).await;
    let client = mock.signed_in();
    let (_, epoch) = client.inner.session_snapshot();
    let next = Session::from_cookie_header("SAPISID=b; LOGIN_INFO=b; SID=b").unwrap();
    client.set_session(Some(next.clone()));
    client.inner.update_session(epoch, |s| {
      s.merge_set_cookies(["SID=old; Domain=.youtube.com; Path=/"].into_iter())
    });
    assert_eq!(client.session(), Some(next));
  }

  #[tokio::test]
  async fn an_error_text_never_holds_the_message_of_the_server() {
    let body =
      json!({ "error": { "status": "FAILED_PRECONDITION", "message": "for ann@example.com" } });
    let mock = Mock::start([Reply::new(400, body.to_string())]).await;
    let error = mock.guest().send(read()).await.unwrap_err();
    assert_eq!(
      error.to_string(),
      "YouTube Music answered HTTP 400: FAILED_PRECONDITION"
    );
  }

  #[tokio::test]
  async fn a_network_error_holds_no_address() {
    let client = YtMusic::builder()
      .base_url("http://127.0.0.1:1/secret-path")
      .build()
      .unwrap();
    let error = client.send(Call::write("x", json!({}))).await.unwrap_err();
    assert!(matches!(error, Error::SignInRequired));
    let error = client.send_once(&read()).await.unwrap_err();
    assert!(
      !format!("{error} {error:?}").contains("secret-path"),
      "{error:?}"
    );
  }
}
