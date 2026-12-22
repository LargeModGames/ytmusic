use std::hash::{BuildHasher, RandomState};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::Url;
use reqwest::header::{AUTHORIZATION, COOKIE, HeaderMap, HeaderValue, ORIGIN, USER_AGENT};
use serde_json::{Value, json};

use crate::auth::Session;
use crate::clients::WEB_REMIX;
use crate::ids::VideoId;
use crate::json::Nav;
use crate::transport::{Call, MUSIC_ORIGIN};
use crate::{Error, Result, YtMusic};

const DAY: u64 = 24 * 60 * 60;
/// The only hosts that get the session with a report.
const REPORT_HOSTS: [&str; 3] = ["s.youtube.com", "www.youtube.com", "music.youtube.com"];

impl YtMusic {
  /// Adds a play to the listening history of the signed-in account.
  ///
  /// Report only a real play, one time, when the track ends or stops. Do not call it again
  /// after an error: the first report can be complete, and a second one counts the play twice.
  /// The server also accepts a report that it does not record.
  pub async fn report_play(&self, id: &VideoId, listened: Duration) -> Result<()> {
    let (_, epoch) = self.inner.session_snapshot();
    let body = json!({
      "videoId": id.as_str(),
      "contentCheckOk": true,
      "racyCheckOk": true,
      "playbackContext": {
        "contentPlaybackContext": { "signatureTimestamp": (unix_now() / DAY).saturating_sub(1) },
      },
    });
    let answer = self.send(Call::write("player", body)).await?;
    // The server takes a report from a signed-out answer and records nothing.
    if is_signed_out(&answer) {
      return Err(Error::SessionExpired);
    }

    let nonce = nonce();
    let seconds = format!("{:.3}", listened.as_secs_f64());
    let play = self.report_url(&answer, "videostatsPlaybackUrl", &nonce, &[])?;
    let progress = [
      ("st", "0"),
      ("et", &seconds),
      ("cmt", &seconds),
      ("final", "1"),
    ];
    let watched = self.report_url(&answer, "videostatsWatchtimeUrl", &nonce, &progress)?;

    let (session, current) = self.inner.session_snapshot();
    let session = session
      .filter(|_| current == epoch)
      .ok_or(Error::SignInRequired)?;
    let headers = session_headers(&session)?;
    for url in [play, watched] {
      let request = self.inner.http.get(url).headers(headers.clone());
      let status = request.send().await.map_err(Error::network)?.status();
      match status.as_u16() {
        200..=299 => {}
        401 => return Err(Error::SessionExpired),
        status => {
          return Err(Error::Http {
            status,
            reason: None,
          });
        }
      }
    }
    Ok(())
  }

  fn report_url(
    &self,
    answer: &Value,
    kind: &str,
    nonce: &str,
    progress: &[(&str, &str)],
  ) -> Result<Url> {
    let mut url = answer
      .str_at(&format!("playbackTracking.{kind}.baseUrl"))
      .and_then(|url| Url::parse(url).ok())
      .filter(|url| self.may_get_the_session(url))
      .ok_or(Error::Shape("no address for the play report"))?;
    url
      .query_pairs_mut()
      .append_pair("ver", "2")
      .append_pair("c", WEB_REMIX.name)
      .append_pair("cpn", nonce)
      .extend_pairs(progress);
    Ok(url)
  }

  fn may_get_the_session(&self, url: &Url) -> bool {
    let is_mock = cfg!(test) && url.as_str().starts_with(&self.inner.base_url);
    let is_known = url
      .host_str()
      .is_some_and(|host| REPORT_HOSTS.contains(&host));
    is_mock || (url.scheme() == "https" && url.port().is_none() && is_known)
  }
}

fn unix_now() -> u64 {
  SystemTime::now()
    .duration_since(UNIX_EPOCH)
    .map_or(0, |elapsed| elapsed.as_secs())
}

/// The 16 characters that join the reports of one play.
fn nonce() -> String {
  const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
  (0..16)
    .map(|_| char::from(ALPHABET[(RandomState::new().hash_one(0) % 64) as usize]))
    .collect()
}

fn is_signed_out(answer: &Value) -> bool {
  answer
    .list_at("responseContext.serviceTrackingParams")
    .iter()
    .flat_map(|service| service.list_at("params"))
    .any(|p| p.str_at("key") == Some("logged_in") && p.str_at("value") == Some("0"))
}

fn session_headers(session: &Session) -> Result<HeaderMap> {
  let secret = |text: &str| {
    let mut value = HeaderValue::from_str(text)
      .map_err(|_| Error::Login("the stored session is damaged".to_owned()))?;
    value.set_sensitive(true);
    Ok::<_, Error>(value)
  };
  let proof = session
    .authorization(MUSIC_ORIGIN, unix_now())
    .ok_or(Error::SessionExpired)?;
  let mut headers = HeaderMap::new();
  headers.insert(COOKIE, secret(&session.cookie_header())?);
  headers.insert(AUTHORIZATION, secret(&proof)?);
  headers.insert(ORIGIN, HeaderValue::from_static(MUSIC_ORIGIN));
  headers.insert("X-Origin", HeaderValue::from_static(MUSIC_ORIGIN));
  headers.insert(
    "X-Goog-AuthUser",
    HeaderValue::from(session.identity().auth_user),
  );
  if let Some(page) = &session.identity().page_id {
    headers.insert("X-Goog-PageId", secret(page)?);
  }
  let user_agent = session.user_agent().unwrap_or(WEB_REMIX.user_agent);
  headers.insert(USER_AGENT, secret(user_agent)?);
  Ok(headers)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::auth::Identity;
  use crate::testing::{Mock, Reply, Request, fixture};

  fn id() -> VideoId {
    VideoId::new("video-00001").unwrap()
  }

  /// The signed-in player answer with its report addresses on the mock server.
  fn answer(request: &Request) -> Value {
    let mut answer = fixture("doc_player_signed_in");
    let host = request.header("host").unwrap();
    for (_, report) in answer["playbackTracking"].as_object_mut().unwrap() {
      let url = report["baseUrl"].as_str().unwrap();
      report["baseUrl"] = json!(url.replace("https://s.youtube.com", &format!("http://{host}")));
    }
    answer
  }

  async fn server(report_status: u16) -> Mock {
    Mock::with(move |request| {
      if request.path.starts_with("/youtubei") {
        Reply::json(&answer(request))
      } else {
        Reply::new(report_status, "")
      }
    })
    .await
  }

  fn query(request: &Request, key: &str) -> Option<String> {
    let url = Url::parse(&format!("http://host{}", request.path)).unwrap();
    let pair = url.query_pairs().find(|(name, _)| name == key);
    pair.map(|(_, value)| value.into_owned())
  }

  #[tokio::test]
  async fn a_play_is_reported_with_the_session_and_one_nonce() {
    let mock = server(204).await;
    let session = crate::auth::tests::session().with_identity(Identity {
      auth_user: 1,
      page_id: Some("42".to_owned()),
    });
    let client = mock.with_session(session);
    let listened = Duration::from_millis(61_500);
    client.report_play(&id(), listened).await.unwrap();

    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    let body = requests[0].json();
    assert_eq!(requests[0].path, "/youtubei/v1/player?prettyPrint=false");
    assert_eq!(body["videoId"], "video-00001");
    assert_eq!(body["context"]["client"]["clientName"], "WEB_REMIX");
    assert!(requests[0].header("authorization").is_some());

    let (play, watched) = (&requests[1], &requests[2]);
    assert!(play.path.starts_with("/api/stats/playback?"));
    assert!(watched.path.starts_with("/api/stats/watchtime?"));
    for report in [play, watched] {
      assert_eq!(report.method, "GET");
      let cookie = report.header("cookie").unwrap();
      assert!(cookie.contains("SID=sid-secret"));
      let proof = report.header("authorization").unwrap();
      assert!(proof.starts_with("SAPISIDHASH "));
      assert_eq!(report.header("x-goog-authuser"), Some("1"));
      assert_eq!(report.header("x-goog-pageid"), Some("42"));
      assert_eq!(query(report, "docid").as_deref(), Some("video-00001"));
      assert_eq!(query(report, "ver").as_deref(), Some("2"));
      assert_eq!(query(report, "c").as_deref(), Some("WEB_REMIX"));
      assert_eq!(query(report, "cpn"), query(play, "cpn"));
    }
    assert_eq!(query(play, "cpn").unwrap().len(), 16);
    assert_eq!(query(play, "et"), None);
    assert_eq!(query(watched, "st").as_deref(), Some("0"));
    assert_eq!(query(watched, "et").as_deref(), Some("61.500"));
    assert_eq!(query(watched, "cmt").as_deref(), Some("61.500"));
    assert_eq!(query(watched, "final").as_deref(), Some("1"));
  }

  #[tokio::test]
  async fn a_guest_reports_nothing() {
    let mock = server(204).await;
    let result = mock.guest().report_play(&id(), Duration::ZERO).await;
    assert!(matches!(result, Err(Error::SignInRequired)));
    assert!(mock.requests().is_empty());
  }

  #[tokio::test]
  async fn a_failed_report_is_not_sent_again() {
    let mock = server(503).await;
    let result = mock.signed_in().report_play(&id(), Duration::ZERO).await;
    assert!(matches!(result, Err(Error::Http { status: 503, .. })));
    assert_eq!(mock.requests().len(), 2);

    let mock = server(401).await;
    let result = mock.signed_in().report_play(&id(), Duration::ZERO).await;
    assert!(matches!(result, Err(Error::SessionExpired)));
    assert_eq!(mock.requests().len(), 2);

    let mock = Mock::start([Reply::new(503, "")]).await;
    let result = mock.signed_in().report_play(&id(), Duration::ZERO).await;
    assert!(matches!(result, Err(Error::Http { status: 503, .. })));
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn a_refused_report_does_not_end_the_session() {
    let mock = server(403).await;
    let result = mock.signed_in().report_play(&id(), Duration::ZERO).await;
    assert!(matches!(result, Err(Error::Http { status: 403, .. })));
  }

  #[tokio::test]
  async fn a_signed_out_answer_is_an_ended_session() {
    let mock = Mock::with(|request| {
      let mut answer = answer(request);
      answer["responseContext"]["serviceTrackingParams"][0]["params"][0]["value"] = json!("0");
      Reply::json(&answer)
    })
    .await;
    let result = mock.signed_in().report_play(&id(), Duration::ZERO).await;
    assert!(matches!(result, Err(Error::SessionExpired)));
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn the_session_goes_only_to_known_hosts() {
    let client = Mock::start([]).await.signed_in();
    let allowed = |url: &str| client.may_get_the_session(&Url::parse(url).unwrap());
    assert!(allowed("https://s.youtube.com/api/stats/playback?a=1"));
    assert!(allowed("https://www.youtube.com/x"));
    for bad in [
      "http://s.youtube.com/x",
      "https://s.youtube.com:8443/x",
      "https://s.youtube.com.example.com/x",
      "https://example.com/s.youtube.com",
      "https://example@example.com/x",
    ] {
      assert!(!allowed(bad), "{bad}");
    }

    let foreign = fixture("doc_player_signed_in")
      .to_string()
      .replace("https://s.youtube.com", "https://example.com");
    let mock = Mock::start([Reply::new(200, foreign)]).await;
    let result = mock.signed_in().report_play(&id(), Duration::ZERO).await;
    assert!(matches!(result, Err(Error::Shape(_))));
  }

  #[test]
  fn each_play_gets_its_own_nonce() {
    let (first, second) = (nonce(), nonce());
    assert_ne!(first, second);
    let is_known = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '_';
    assert!(first.len() == 16 && first.chars().all(is_known));
  }
}
