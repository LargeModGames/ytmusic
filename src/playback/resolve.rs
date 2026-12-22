use std::cmp::Reverse;
use std::fmt;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::Url;
use reqwest::header::{CONTENT_TYPE, COOKIE, RETRY_AFTER, USER_AGENT};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::clients::{ClientInfo, IOS_PRODUCER, VISIONOS};
use crate::ids::VideoId;
use crate::json::Nav;
use crate::pace::Side;
use crate::{Error, Result, UnplayableReason, YtMusic};

/// The clients that get plain addresses, best one first.
const LADDER: [&ClientInfo; 2] = [&IOS_PRODUCER, &VISIONOS];
/// AAC-LC with about 130 kbit/s.
const MAIN_ITAG: u32 = 140;
const AVOID_TIME: Duration = Duration::from_secs(2 * 60);
const EXPIRY_MARGIN: Duration = Duration::from_secs(5 * 60);
const DEFAULT_LIFETIME: u64 = 60 * 60;
const LONGEST_LIFETIME: u64 = 24 * 60 * 60;
const PLAYER_TIMEOUT: Duration = Duration::from_secs(10);
const RETRY_WAIT: Duration = Duration::from_millis(500);

/// The codec of an audio file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum AudioCodec {
  /// AAC-LC in fragmented MP4.
  Aac,
  /// HE-AAC in fragmented MP4.
  HeAac,
  /// Opus in WebM.
  Opus,
}

/// Where one file can be read, and until when.
pub(super) struct Address {
  pub url: Url,
  pub client: &'static ClientInfo,
  pub expires_at: Instant,
}

/// One audio file of a track. `Debug` does not show the address.
#[derive(Clone)]
pub struct AudioFormat {
  /// The number of the format on YouTube. 140 is AAC-LC with about 130 kbit/s.
  pub itag: u32,
  /// The container and the codec, for example `audio/mp4; codecs="mp4a.40.2"`.
  pub mime_type: String,
  /// The codec to choose a decoder.
  pub codec: AudioCodec,
  /// Bits per second.
  pub bitrate: u32,
  /// Samples per second.
  pub sample_rate: u32,
  /// The number of channels.
  pub channels: u32,
  /// The size of the file in bytes.
  pub content_length: u64,
  /// The length of the file.
  pub duration: Duration,
  /// How much louder the track is than the target level, in decibels.
  pub loudness_db: Option<f32>,
  /// The bytes with the decoder setup.
  pub init_range: Option<Range<u64>>,
  /// The bytes with the seek table.
  pub index_range: Option<Range<u64>>,
  pub(super) address: Arc<Address>,
}

/// One video-only file of a track. `Debug` does not show the address.
#[derive(Clone)]
pub struct VideoFormat {
  /// The number of the format on YouTube.
  pub itag: u32,
  /// The container and the codec.
  pub mime_type: String,
  /// The width in pixels.
  pub width: u32,
  /// The height in pixels.
  pub height: u32,
  /// Pictures per second.
  pub fps: u32,
  /// Bits per second.
  pub bitrate: u32,
  /// The size of the file in bytes, when the server tells it.
  pub content_length: Option<u64>,
  pub(crate) url: String,
}

impl VideoFormat {
  /// The address for a video decoder. It holds the IP address of the user: do not log it.
  pub fn url(&self) -> &str {
    &self.url
  }
}

/// The streams of one track. The addresses work only for this IP address and until `expires_at`.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Playback {
  /// The track of these files.
  pub video_id: VideoId,
  /// Best quality first.
  pub audio: Vec<AudioFormat>,
  /// Largest picture first.
  pub video: Vec<VideoFormat>,
  /// The length of the track.
  pub duration: Duration,
  /// The addresses can stop after this time. A [`StreamReader`](super::StreamReader) gets new
  /// ones on its own.
  pub expires_at: Instant,
}

impl Playback {
  /// The AAC file with the highest bit rate that is not above `max_bitrate`, or the lowest one.
  ///
  /// It is `None` when the track has no open AAC file. `audio` can still hold a file with
  /// another codec, for example Opus.
  pub fn best_aac(&self, max_bitrate: Option<u32>) -> Option<&AudioFormat> {
    let limit = max_bitrate.unwrap_or(u32::MAX);
    let aac = || self.audio.iter().filter(|f| f.codec == AudioCodec::Aac);
    aac()
      .filter(|format| format.bitrate <= limit)
      .max_by_key(|format| format.bitrate)
      .or_else(|| aac().min_by_key(|format| format.bitrate))
  }
}

/// Why one client gave no streams.
enum Refusal {
  /// Another client cannot help.
  Final(Error),
  /// Another client can still have the track.
  Client(Error),
}

/// The clients whose addresses stopped working, for each video.
#[derive(Default)]
pub(crate) struct Avoided(Mutex<Vec<(VideoId, &'static str, Instant)>>);

impl Avoided {
  pub(super) fn add(&self, video: &VideoId, client: &'static ClientInfo) {
    let now = Instant::now();
    let mut list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
    list.retain(|(v, name, until)| *until > now && (v, *name) != (video, client.name));
    list.push((video.clone(), client.name, now + AVOID_TIME));
  }

  /// The clients in the order to ask them. An avoided one is the last resort.
  fn order(&self, video: &VideoId) -> [&'static ClientInfo; 2] {
    let now = Instant::now();
    let list = self.0.lock().unwrap_or_else(PoisonError::into_inner);
    let mut order = LADDER;
    order.sort_by_key(|client| {
      list
        .iter()
        .find(|(v, name, until)| *until > now && (v, *name) == (video, client.name))
        .map(|(_, _, until)| *until)
    });
    order
  }
}

impl YtMusic {
  /// Asks for the streams of a track. The call never sends the session.
  ///
  /// The server permits a guest approximately 300 lookups an hour. The client therefore
  /// starts 30 lookups at once at most, and then one each 13.3 seconds. Do not look up the
  /// tracks of a whole list in advance.
  pub async fn playback(&self, id: &VideoId) -> Result<Playback> {
    self.resolve(id, |format| format.itag == MAIN_ITAG).await
  }

  /// Asks one client after the other for a wanted file. When none has it, the first
  /// answer with any audio is the result.
  pub(super) async fn resolve(
    &self,
    id: &VideoId,
    wanted: impl Fn(&AudioFormat) -> bool,
  ) -> Result<Playback> {
    let mut second_best = None;
    let mut errors = Vec::new();
    for client in self.inner.avoided.order(id) {
      match self.ask(client, id).await {
        Ok(playback) if playback.audio.iter().any(&wanted) => return Ok(playback),
        Ok(playback) => {
          second_best.get_or_insert(playback);
        }
        Err(Refusal::Final(error)) => return second_best.ok_or(error),
        Err(Refusal::Client(error)) => {
          log::debug!("{} gave no stream ({error})", client.name);
          errors.push(error);
        }
      }
    }
    if let Some(playback) = second_best {
      return Ok(playback);
    }
    if errors
      .iter()
      .all(|error| matches!(error, Error::RateLimited { .. }))
    {
      self.inner.player_pace.cool_down(Side::Guest, None);
    }
    // An error about the track or a limit tells the user more than a failed call.
    let error = errors
      .into_iter()
      .min_by_key(|e| !matches!(e, Error::Unplayable { .. } | Error::RateLimited { .. }));
    Err(error.unwrap_or(Error::Shape("no client has an answer")))
  }

  async fn ask(&self, client: &'static ClientInfo, id: &VideoId) -> Result<Playback, Refusal> {
    let had_visitor = self.inner.visitor_id().is_some();
    let mut answer = self.player(client, id).await?;
    // The refusal of a client without a visitor id holds one.
    if !had_visitor && is_blocked(&refusal_text(&answer)) {
      let turn = self.inner.visitor_turn().await;
      self.inner.learn_visitor_id(&answer);
      drop(turn);
      if self.inner.visitor_id().is_some() {
        answer = self.player(client, id).await?;
      }
    }
    parse(&answer, id, client)
  }

  /// One player call. A network error or a broken server gets a second try.
  async fn player(&self, client: &'static ClientInfo, id: &VideoId) -> Result<Value, Refusal> {
    let first = self.player_once(client, id).await;
    let again = matches!(
      &first,
      Err(Refusal::Final(e) | Refusal::Client(e))
        if e.is_transient() && !matches!(e, Error::RateLimited { .. })
    );
    if !again {
      return first;
    }
    tokio::time::sleep(RETRY_WAIT).await;
    self.player_once(client, id).await
  }

  async fn player_once(&self, client: &'static ClientInfo, id: &VideoId) -> Result<Value, Refusal> {
    let inner = &self.inner;
    inner
      .player_pace
      .wait_turn(Side::Guest)
      .await
      .map_err(Refusal::Final)?;

    let mut identity = json!({
      "clientName": client.name,
      "clientVersion": client.version,
      "userAgent": client.user_agent,
      "hl": "en",
    });
    if let Some(device) = &client.device {
      identity["deviceMake"] = json!(device.make);
      identity["deviceModel"] = json!(device.model);
      identity["osName"] = json!(device.os_name);
      identity["osVersion"] = json!(device.os_version);
    }
    if let Some(region) = &inner.region {
      identity["gl"] = json!(region);
    }
    let mut request = inner
      .http
      .post(format!(
        "{}/youtubei/v1/player?prettyPrint=false",
        inner.player_url
      ))
      .timeout(PLAYER_TIMEOUT)
      .header(CONTENT_TYPE, "application/json")
      .header(USER_AGENT, client.user_agent)
      .header("X-YouTube-Client-Name", client.number)
      .header("X-YouTube-Client-Version", client.version)
      // The consent choice "reject all", not a credential.
      .header(COOKIE, "SOCS=CAI");
    if let Some(visitor) = inner.visitor_id() {
      request = request.header("X-Goog-Visitor-Id", &visitor);
      identity["visitorData"] = json!(visitor);
    }
    let body = json!({
      "context": { "client": identity },
      "videoId": id.as_str(),
      "contentCheckOk": true,
      "racyCheckOk": true,
    });

    let failed = |error: reqwest::Error| Refusal::Final(Error::network(error));
    let response = request
      .body(body.to_string())
      .send()
      .await
      .map_err(failed)?;
    let status = response.status();
    if !status.is_success() {
      log::debug!("the lookup of {} got HTTP {status}", client.name);
    }
    if status.as_u16() == 429 {
      let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|value| value.to_str().ok()?.trim().parse().ok())
        .map(Duration::from_secs);
      inner.player_pace.cool_down(Side::Guest, retry_after);
      return Err(Refusal::Final(Error::RateLimited { retry_after }));
    }
    if status.is_redirection() || status.as_u16() == 403 {
      return Err(blocked());
    }
    if !status.is_success() {
      return Err(Refusal::Client(Error::Http {
        status: status.as_u16(),
        reason: None,
      }));
    }
    let bytes = response.bytes().await.map_err(failed)?;
    let answer = serde_json::from_slice(&bytes)
      .map_err(|_| Refusal::Client(Error::Shape("the player answer is not JSON")))?;
    inner.offer_visitor_id(&answer);
    Ok(answer)
  }
}

/// The server refuses the client itself, not the track.
fn blocked() -> Refusal {
  Refusal::Client(Error::RateLimited { retry_after: None })
}

fn unplayable(reason: UnplayableReason) -> Error {
  Error::Unplayable { reason }
}

/// The texts of a refusal in lower case. They are English because the call asks for it.
fn refusal_text(answer: &Value) -> String {
  let Some(status) = answer.get("playabilityStatus") else {
    return String::new();
  };
  let mut text = status.str_at("reason").unwrap_or_default().to_owned();
  for message in status.list_at("messages").iter().filter_map(Value::as_str) {
    text.push('\n');
    text.push_str(message);
  }
  if let Some(detail) = status.text_at("errorScreen.playerErrorMessageRenderer.subreason") {
    text.push('\n');
    text.push_str(&detail);
  }
  text.to_lowercase()
}

fn is_blocked(text: &str) -> bool {
  text.contains("not a bot") || text.contains("try again later")
}

fn refusal(answer: &Value, code: &str) -> Refusal {
  let text = refusal_text(answer);
  let says = |words: &[&str]| words.iter().any(|word| text.contains(word));
  if is_blocked(&text) {
    return blocked();
  }
  let has_age_gate = answer
    .at("playabilityStatus.desktopLegacyAgeGateReason")
    .is_some();
  let reason = if has_age_gate || code.starts_with("AGE_") || says(&["inappropriate"]) {
    UnplayableReason::AgeLimit
  } else if code == "LIVE_STREAM_OFFLINE" {
    UnplayableReason::Offline
  } else if says(&["private"]) {
    UnplayableReason::Private
  } else if says(&["premium", "payment", "members"]) {
    UnplayableReason::Membership
  } else if says(&["country"]) {
    UnplayableReason::Country
  } else {
    return Refusal::Client(unplayable(UnplayableReason::Unavailable));
  };
  Refusal::Final(unplayable(reason))
}

fn parse(answer: &Value, id: &VideoId, client: &'static ClientInfo) -> Result<Playback, Refusal> {
  let code = answer
    .str_at("playabilityStatus.status")
    .ok_or(Refusal::Client(Error::Shape("no playability status")))?;
  if code != "OK" {
    return Err(refusal(answer, code));
  }
  let is_other = |other| other != id.as_str();
  if answer.str_at("videoDetails.videoId").is_some_and(is_other) {
    return Err(Refusal::Client(Error::Shape(
      "the streams of another video",
    )));
  }

  let lifetime = number(answer, "streamingData.expiresInSeconds")
    .unwrap_or(DEFAULT_LIFETIME)
    .min(LONGEST_LIFETIME);
  let expires_at = Instant::now() + Duration::from_secs(lifetime).saturating_sub(EXPIRY_MARGIN);
  let loudness = answer
    .at("playerConfig.audioConfig.loudnessDb")
    .and_then(Value::as_f64);
  let formats = answer.list_at("streamingData.adaptiveFormats");
  let mut audio: Vec<_> = formats
    .iter()
    .filter_map(|format| audio_format(format, loudness, client, expires_at))
    .collect();
  let mut video: Vec<_> = formats.iter().filter_map(video_format).collect();
  audio.sort_by_key(|format| Reverse(format.bitrate));
  video.sort_by_key(|format| Reverse((format.height, format.width, format.fps, format.bitrate)));

  let Some(best) = audio.first() else {
    let is_live = answer.at("videoDetails.isLive").and_then(Value::as_bool);
    return Err(if is_live == Some(true) {
      Refusal::Final(unplayable(UnplayableReason::Live))
    } else {
      Refusal::Client(unplayable(UnplayableReason::NoOpenFile))
    });
  };
  Ok(Playback {
    video_id: id.clone(),
    duration: best.duration,
    audio,
    video,
    expires_at,
  })
}

/// Reads a number that the server sends as a number or as text.
fn number<T: TryFrom<u64>>(value: &Value, path: &str) -> Option<T> {
  let value = value.at(path)?;
  let number: u64 = value.as_u64().or_else(|| value.as_str()?.parse().ok())?;
  number.try_into().ok()
}

/// A byte range with an exclusive end. The server names the last byte.
fn byte_range(format: &Value, key: &str) -> Option<Range<u64>> {
  let range = format.get(key)?;
  let start = number(range, "start")?;
  let end = number::<u64>(range, "end")?.checked_add(1)?;
  (start < end).then_some(start..end)
}

/// The address of a file that needs no cipher and no key.
fn plain_url(format: &Value) -> Option<&str> {
  let is_locked = ["signatureCipher", "cipher", "drmFamilies"]
    .iter()
    .any(|key| format.get(key).is_some());
  format.str_at("url").filter(|_| !is_locked)
}

fn codec(mime_type: &str) -> Option<AudioCodec> {
  let (_, codecs) = mime_type.split_once("codecs=")?;
  match codecs.trim_matches('"') {
    "mp4a.40.2" => Some(AudioCodec::Aac),
    "mp4a.40.5" | "mp4a.40.29" => Some(AudioCodec::HeAac),
    "opus" => Some(AudioCodec::Opus),
    _ => None,
  }
}

fn audio_format(
  format: &Value,
  track_loudness: Option<f64>,
  client: &'static ClientInfo,
  expires_at: Instant,
) -> Option<AudioFormat> {
  // A dubbed track, or a copy with a compressed volume.
  let is_other_mix = format.at("audioTrack.audioIsDefault") == Some(&Value::Bool(false))
    || format.get("isDrc") == Some(&Value::Bool(true));
  if is_other_mix {
    return None;
  }
  let mime_type = format.str_at("mimeType")?;
  Some(AudioFormat {
    itag: number(format, "itag")?,
    mime_type: mime_type.to_owned(),
    codec: codec(mime_type)?,
    bitrate: number(format, "bitrate")?,
    sample_rate: number(format, "audioSampleRate")?,
    channels: number(format, "audioChannels")?,
    content_length: number(format, "contentLength")?,
    duration: Duration::from_millis(number(format, "approxDurationMs")?),
    loudness_db: format
      .get("loudnessDb")
      .and_then(Value::as_f64)
      .or(track_loudness)
      .map(|db| db as f32),
    init_range: byte_range(format, "initRange"),
    index_range: byte_range(format, "indexRange"),
    address: Arc::new(Address {
      url: Url::parse(plain_url(format)?).ok()?,
      client,
      expires_at,
    }),
  })
}

fn video_format(format: &Value) -> Option<VideoFormat> {
  let mime_type = format
    .str_at("mimeType")
    .filter(|mime| mime.starts_with("video/"))?;
  Some(VideoFormat {
    itag: number(format, "itag")?,
    mime_type: mime_type.to_owned(),
    width: number(format, "width")?,
    height: number(format, "height")?,
    fps: number(format, "fps")?,
    bitrate: number(format, "bitrate")?,
    content_length: number(format, "contentLength"),
    url: plain_url(format)?.to_owned(),
  })
}

impl fmt::Debug for AudioFormat {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("AudioFormat")
      .field("itag", &self.itag)
      .field("codec", &self.codec)
      .field("bitrate", &self.bitrate)
      .field("content_length", &self.content_length)
      .finish_non_exhaustive()
  }
}

impl fmt::Debug for VideoFormat {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("VideoFormat")
      .field("itag", &self.itag)
      .field("width", &self.width)
      .field("height", &self.height)
      .finish_non_exhaustive()
  }
}

#[cfg(test)]
pub(super) mod tests {
  use super::*;
  use crate::testing::{Mock, Reply, Request, fixture};

  pub(in crate::playback) fn id() -> VideoId {
    VideoId::new("video-00001").unwrap()
  }

  /// The fixture of the client that sent the request, with files on the same server.
  pub(in crate::playback) fn files(request: &Request) -> Value {
    let name = match request.header("x-youtube-client-name") {
      Some("92") => "player_ios_producer",
      _ => "player_visionos",
    };
    let host = request.header("host").unwrap();
    let mut answer = fixture(name);
    for format in formats(&mut answer) {
      let url = format!("http://{host}/{name}/{}?sig=secret-address", format["itag"]);
      format["url"] = json!(url);
    }
    answer
  }

  pub(in crate::playback) fn formats(answer: &mut Value) -> &mut Vec<Value> {
    answer["streamingData"]["adaptiveFormats"]
      .as_array_mut()
      .unwrap()
  }

  fn clients(mock: &Mock) -> Vec<String> {
    let name = |r: &Request| r.header("x-youtube-client-name").unwrap().to_owned();
    mock.requests().iter().map(name).collect()
  }

  fn refused(status: Value) -> Reply {
    Reply::json(&json!({
      "responseContext": { "visitorData": "visitor-of-the-refusal" },
      "playabilityStatus": status,
    }))
  }

  fn generic() -> Reply {
    refused(json!({ "status": "UNPLAYABLE", "reason": "Video unavailable" }))
  }

  fn not_a_bot() -> Reply {
    let reason = "Sign in to confirm you\u{2019}re not a bot";
    refused(json!({ "status": "LOGIN_REQUIRED", "reason": reason }))
  }

  fn reason(result: Result<Playback>) -> String {
    match result {
      Err(Error::Unplayable { reason }) => reason.to_string(),
      other => panic!("{other:?}"),
    }
  }

  #[tokio::test]
  async fn the_first_client_gives_the_files_and_gets_no_session() {
    let mock = Mock::with(|request| Reply::json(&files(request))).await;
    let client = mock.signed_in();
    let start = Instant::now();
    let playback = client.playback(&id()).await.unwrap();

    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    let (request, body) = (&requests[0], requests[0].json());
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/youtubei/v1/player?prettyPrint=false");
    assert_eq!(request.header("authorization"), None);
    assert_eq!(request.header("cookie"), Some("SOCS=CAI"));
    assert_eq!(request.header("x-youtube-client-name"), Some("92"));
    assert_eq!(request.header("user-agent"), Some(IOS_PRODUCER.user_agent));
    assert_eq!(request.header("x-goog-visitor-id"), None);
    assert_eq!(body["videoId"], "video-00001");
    assert_eq!(body["contentCheckOk"], true);
    assert_eq!(body["racyCheckOk"], true);
    let identity = &body["context"]["client"];
    assert_eq!(identity["clientName"], "IOS_PRODUCER");
    assert_eq!(identity["deviceModel"], "iPhone16,2");
    assert_eq!(identity["hl"], "en");
    assert_eq!(client.visitor_id().as_deref(), Some("visitor-data"));

    let itags: Vec<_> = playback.audio.iter().map(|f| f.itag).collect();
    assert_eq!(itags, [140, 139]);
    let main = &playback.audio[0];
    assert_eq!(main.mime_type, "audio/mp4; codecs=\"mp4a.40.2\"");
    assert_eq!(main.codec, AudioCodec::Aac);
    assert_eq!((main.bitrate, main.sample_rate), (131_086, 44_100));
    assert_eq!((main.channels, main.content_length), (2, 3_864_998));
    assert_eq!(main.duration, Duration::from_millis(238_639));
    assert!(main.loudness_db.is_some_and(|db| (db - 3.89).abs() < 0.01));
    assert_eq!(main.init_range, Some(0..668));
    assert_eq!(main.index_range, Some(668..988));
    assert_eq!(playback.audio[1].codec, AudioCodec::HeAac);
    assert_eq!(playback.duration, main.duration);
    let heights: Vec<_> = playback.video.iter().map(|f| f.height).collect();
    assert_eq!(heights, [1080, 720, 360]);
    let life = playback.expires_at - start;
    assert!(life >= Duration::from_secs(21_240) && life < Duration::from_secs(21_300));
  }

  #[tokio::test]
  async fn a_generic_refusal_asks_the_next_client_with_the_learned_visitor() {
    let mock = Mock::with(|request| match request.header("x-youtube-client-name") {
      Some("92") => generic(),
      _ => Reply::json(&files(request)),
    })
    .await;
    let client = mock.guest();
    let playback = client.playback(&id()).await.unwrap();
    assert_eq!(clients(&mock), ["92", "101"]);
    let second = &mock.requests()[1];
    let visitor = Some("visitor-of-the-refusal");
    assert_eq!(second.header("x-goog-visitor-id"), visitor);
    assert_eq!(second.json().str_at("context.client.visitorData"), visitor);
    assert_eq!(playback.audio[0].codec, AudioCodec::Opus);
    assert_eq!(playback.best_aac(None).unwrap().itag, 140);
    // This client sends the loudness with each file.
    assert!(playback.audio[0].loudness_db.is_some());
  }

  #[tokio::test]
  async fn a_client_without_the_main_file_is_the_second_choice() {
    let without_main = |request: &Request| {
      let mut answer = files(request);
      formats(&mut answer).retain(|format| format["itag"] != 140);
      answer
    };
    let mock = Mock::with(
      move |request| match request.header("x-youtube-client-name") {
        Some("92") => Reply::json(&without_main(request)),
        _ => Reply::json(&files(request)),
      },
    )
    .await;
    let playback = mock.guest().playback(&id()).await.unwrap();
    assert_eq!(clients(&mock), ["92", "101"]);
    assert!(playback.best_aac(None).is_some());

    let mock = Mock::with(
      move |request| match request.header("x-youtube-client-name") {
        Some("92") => Reply::json(&without_main(request)),
        _ => generic(),
      },
    )
    .await;
    let playback = mock.guest().playback(&id()).await.unwrap();
    assert_eq!(playback.audio[0].itag, 139);
  }

  #[tokio::test]
  async fn a_client_without_a_visitor_uses_the_one_of_its_refusal_one_time() {
    let mock = Mock::with(|request| match request.header("x-youtube-client-name") {
      Some("92") => Reply::new(400, "{}"),
      _ if request.header("x-goog-visitor-id").is_none() => not_a_bot(),
      _ => Reply::json(&files(request)),
    })
    .await;
    let client = mock.guest();
    client.playback(&id()).await.unwrap();
    assert_eq!(clients(&mock), ["92", "101", "101"]);
    let visitor = client.visitor_id();
    assert_eq!(visitor.as_deref(), Some("visitor-of-the-refusal"));
  }

  #[tokio::test]
  async fn a_lookup_does_not_wait_for_the_first_catalog_call_and_leaves_it_the_visitor() {
    let mock = Mock::with(|request| Reply::json(&files(request))).await;
    let (client, video) = (mock.guest(), id());
    let turn = client.inner.visitor_turn().await;
    let playback = tokio::time::timeout(Duration::from_secs(5), client.playback(&video));
    playback.await.unwrap().unwrap();
    assert_eq!(client.visitor_id(), None);
    drop(turn);
    client.playback(&video).await.unwrap();
    assert_eq!(client.visitor_id().as_deref(), Some("visitor-data"));
  }

  #[tokio::test]
  async fn a_refused_lookup_uses_the_visitor_of_the_first_catalog_call() {
    let mock = Mock::with(|request| match request.header("x-youtube-client-name") {
      Some("92") => Reply::new(400, "{}"),
      _ if request.header("x-goog-visitor-id") == Some("catalog") => Reply::json(&files(request)),
      _ => not_a_bot(),
    })
    .await;
    let client = mock.guest();
    let turn = client.inner.visitor_turn().await;
    let catalog_call = async {
      while mock.requests().len() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
      }
      let answer = json!({ "responseContext": { "visitorData": "catalog" } });
      client.inner.learn_visitor_id(&answer);
      drop(turn);
    };
    let id = id();
    let (playback, ()) = tokio::join!(client.playback(&id), catalog_call);
    playback.unwrap();
    assert_eq!(clients(&mock), ["92", "101", "101"]);
    assert_eq!(client.visitor_id().as_deref(), Some("catalog"));
  }

  #[tokio::test]
  async fn a_blocked_visitor_is_kept_and_the_lookups_pause() {
    let mock = Mock::with(|_| not_a_bot()).await;
    let client = YtMusic::builder()
      .base_url(&mock.url)
      .visitor_id(Some("mine".to_owned()))
      .build()
      .unwrap();
    for _ in 0..2 {
      let result = client.playback(&id()).await;
      assert!(matches!(result, Err(Error::RateLimited { .. })));
    }
    assert_eq!(clients(&mock), ["92", "101"]);
    assert_eq!(client.visitor_id().as_deref(), Some("mine"));
  }

  #[tokio::test]
  async fn a_final_refusal_asks_no_other_client() {
    let cases = [
      (
        json!({ "status": "LOGIN_REQUIRED", "reason": "Sign in to confirm your age", "desktopLegacyAgeGateReason": 1 }),
        "it has an age limit",
      ),
      (
        json!({ "status": "LOGIN_REQUIRED", "reason": "Please sign in", "messages": ["This is a private video. Please sign in to verify that you may see it."] }),
        "it is private",
      ),
      (
        json!({ "status": "UNPLAYABLE", "reason": "This video is only available to Music Premium members" }),
        "it needs a paid membership",
      ),
      (
        json!({ "status": "UNPLAYABLE", "reason": "Video unavailable", "errorScreen": { "playerErrorMessageRenderer": { "subreason": { "runs": [{ "text": "The uploader has not made this video available in your country" }] } } } }),
        "it is not available in this country",
      ),
      (
        json!({ "status": "LIVE_STREAM_OFFLINE", "reason": "Premieres in 3 hours" }),
        "the live stream is not on air",
      ),
    ];
    for (status, expected) in cases {
      let mock = Mock::start([refused(status)]).await;
      assert_eq!(reason(mock.guest().playback(&id()).await), expected);
      assert_eq!(mock.requests().len(), 1);
    }
  }

  #[tokio::test]
  async fn the_error_about_the_track_wins_over_a_failed_call() {
    let mock = Mock::start([Reply::new(400, "{}"), generic()]).await;
    let client = mock.guest();
    let error = reason(client.playback(&id()).await);
    assert_eq!(error, "it is not available");
    // One refused track does not pause the next lookup.
    client
      .inner
      .player_pace
      .wait_turn(Side::Guest)
      .await
      .unwrap();
  }

  #[tokio::test]
  async fn a_file_behind_a_cipher_is_never_used() {
    let answer = fixture("player_cipher");
    let mock = Mock::start([Reply::json(&answer), Reply::json(&answer)]).await;
    let error = reason(mock.guest().playback(&id()).await);
    assert_eq!(error, "there is no open audio file");
    assert_eq!(mock.requests().len(), 2);
  }

  #[tokio::test]
  async fn a_live_stream_is_refused_with_its_reason() {
    let mock = Mock::start([Reply::json(&fixture("player_live"))]).await;
    let error = reason(mock.guest().playback(&id()).await);
    assert_eq!(error, "live streams are not supported");
  }

  #[tokio::test]
  async fn a_bad_row_or_another_mix_is_skipped() {
    let mock = Mock::with(|request| {
      let mut answer = files(request);
      let rows = formats(&mut answer);
      let main = rows.last().unwrap().clone();
      let variant = |key: &str, value: Value| {
        let mut row = main.clone();
        row[key] = value;
        row
      };
      rows.splice(
        1..1,
        [
          json!(null),
          json!({ "itag": 140 }),
          variant("contentLength", json!("many")),
          variant("url", json!("not an address")),
          variant("signatureCipher", json!("s=invented")),
          variant("cipher", json!("s=invented")),
          variant("drmFamilies", json!(["FAIRPLAY"])),
          variant("mimeType", json!("audio/mp4; codecs=\"ec-3\"")),
          variant("audioTrack", json!({ "audioIsDefault": false })),
          variant("isDrc", json!(true)),
        ],
      );
      let count = rows.len();
      rows[count - 1]["audioTrack"] = json!({ "audioIsDefault": true });
      Reply::json(&answer)
    })
    .await;
    let playback = mock.guest().playback(&id()).await.unwrap();
    let itags: Vec<_> = playback.audio.iter().map(|f| f.itag).collect();
    assert_eq!(itags, [140, 139]);
    assert_eq!(playback.video.len(), 3);
  }

  #[tokio::test]
  async fn a_broken_server_gets_one_more_try() {
    let good = fixture("player_ios_producer");
    let mock = Mock::start([Reply::new(503, ""), Reply::json(&good)]).await;
    mock.guest().playback(&id()).await.unwrap();
    assert_eq!(clients(&mock), ["92", "92"]);
  }

  #[tokio::test]
  async fn a_network_error_ends_the_lookup_without_an_address() {
    let client = YtMusic::builder()
      .base_url("http://127.0.0.1:1/secret-path")
      .build()
      .unwrap();
    let error = client.playback(&id()).await.unwrap_err();
    assert!(matches!(error, Error::Network(_)));
    assert!(!format!("{error} {error:?}").contains("secret-path"));
  }

  #[tokio::test]
  async fn a_rate_limit_asks_no_other_client() {
    let mock = Mock::start([Reply::new(429, "").header("Retry-After", "30")]).await;
    let client = mock.guest();
    let first = client.playback(&id()).await;
    assert!(matches!(
      first,
      Err(Error::RateLimited { retry_after: Some(t) }) if t == Duration::from_secs(30)
    ));
    assert!(client.playback(&id()).await.is_err());
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn an_unknown_answer_or_another_video_is_not_a_success() {
    let mut other = fixture("player_ios_producer");
    other["videoDetails"]["videoId"] = json!("video-00002");
    let mock = Mock::start([Reply::json(&other), Reply::json(&json!({}))]).await;
    let result = mock.guest().playback(&id()).await;
    assert!(matches!(result, Err(Error::Shape(_))));
    assert_eq!(mock.requests().len(), 2);
  }

  #[tokio::test(start_paused = true)]
  async fn thirty_quick_skips_do_not_wait_and_the_next_ones_do() {
    let client = YtMusic::new().unwrap();
    let start = Instant::now();
    for _ in 0..30 {
      client
        .inner
        .player_pace
        .wait_turn(Side::Guest)
        .await
        .unwrap();
    }
    assert_eq!(start.elapsed(), Duration::ZERO);
    client
      .inner
      .player_pace
      .wait_turn(Side::Guest)
      .await
      .unwrap();
    assert!(start.elapsed() >= Duration::from_secs(12));
  }

  #[tokio::test]
  async fn the_best_aac_file_follows_the_limit() {
    let mock = Mock::with(|request| {
      let mut answer = files(request);
      let mut small = formats(&mut answer).last().unwrap().clone();
      small["itag"] = json!(1);
      small["bitrate"] = json!(64_000);
      formats(&mut answer).push(small);
      Reply::json(&answer)
    })
    .await;
    let mut playback = mock.guest().playback(&id()).await.unwrap();
    let best = |playback: &Playback, limit| playback.best_aac(limit).map(|f| f.itag);
    assert_eq!(best(&playback, None), Some(140));
    assert_eq!(best(&playback, Some(131_086)), Some(140));
    assert_eq!(best(&playback, Some(131_085)), Some(1));
    // No file is small enough: the smallest one, and never the HE-AAC file.
    assert_eq!(best(&playback, Some(10_000)), Some(1));
    playback.audio.retain(|f| f.codec != AudioCodec::Aac);
    assert_eq!(best(&playback, None), None);
  }

  #[tokio::test]
  async fn debug_output_shows_no_address() {
    let mock = Mock::with(|request| Reply::json(&files(request))).await;
    let playback = mock.guest().playback(&id()).await.unwrap();
    assert!(playback.video[0].url().contains("secret-address"));
    let text = format!("{playback:?}");
    assert!(!text.contains("secret") && !text.contains("http"), "{text}");
  }
}
