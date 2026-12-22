use std::future::Future;
use std::ops::Range;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use futures_core::Stream;
use reqwest::header::{self, ACCEPT_ENCODING, CONTENT_RANGE, LOCATION, USER_AGENT};
use reqwest::{Response, StatusCode};
use tokio::sync::Mutex;
use tokio::time::{Instant, timeout};

use super::AudioFormat;
use super::resolve::Address;
use crate::{Error, Result, UnplayableReason, VideoId, YtMusic};

/// The largest range of one request. The server slows down a request without a range.
const CHUNK: u64 = 1024 * 1024;
/// A server that sends nothing for this time is asked again.
const STALL: Duration = Duration::from_secs(15);
/// The longest life of one request. A paused player can hold one open.
const CHUNK_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const TRIES: u32 = 3;
const FIRST_BACKOFF: Duration = Duration::from_millis(300);
const REDIRECTS: usize = 3;
/// The address of one client can die when the other client is capped. The second lookup
/// goes back to the first client.
const REFUSAL_LOOKUPS: u32 = 2;
const ENDED_EARLY: &str = "the audio file ended too early";

/// The bytes of one read, in order.
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>;

/// Reads one audio file by byte ranges. It asks for a new address when the old one stops.
#[derive(Clone)]
pub struct StreamReader {
  file: Arc<File>,
}

struct File {
  client: YtMusic,
  video: VideoId,
  itag: u32,
  length: u64,
  /// All readers share it. The lock is held during a new lookup, so one lookup serves them all.
  address: Mutex<Arc<Address>>,
}

impl StreamReader {
  /// The size of the file.
  pub fn len(&self) -> u64 {
    self.file.length
  }

  /// True for a file without bytes.
  pub fn is_empty(&self) -> bool {
    self.len() == 0
  }

  /// Streams a range. The end is exclusive.
  pub fn read(&self, range: Range<u64>) -> ByteStream {
    Box::pin(Pieces {
      next: Some(Box::pin(self.cursor(range).next())),
    })
  }

  /// Reads a small range into memory.
  pub async fn read_all(&self, range: Range<u64>) -> Result<Bytes> {
    let mut cursor = self.cursor(range);
    let mut data = Vec::new();
    while cursor.at < cursor.end {
      data.extend_from_slice(&cursor.receive().await?);
    }
    Ok(data.into())
  }

  fn cursor(&self, range: Range<u64>) -> Cursor {
    Cursor {
      file: self.file.clone(),
      at: range.start,
      end: range.end.min(self.file.length),
      chunk: None,
    }
  }
}

impl YtMusic {
  /// A reader for one format of [`YtMusic::playback`].
  pub fn stream(&self, video: &crate::VideoId, format: &AudioFormat) -> StreamReader {
    StreamReader {
      file: Arc::new(File {
        client: self.clone(),
        video: video.clone(),
        itag: format.itag,
        length: format.content_length,
        address: Mutex::new(format.address.clone()),
      }),
    }
  }
}

impl File {
  /// Opens a range. It replaces an expired address, and then a refused one a few times.
  async fn open(&self, range: Range<u64>) -> Result<Response> {
    let mut address = self.address.lock().await.clone();
    if address.expires_at <= Instant::now() {
      address = self.renew(&address).await?;
    }
    let mut lookups = 0;
    loop {
      match self.fetch(&address, &range).await {
        Err(Error::Http { status, .. })
          if lookups < REFUSAL_LOOKUPS && matches!(status, 403 | 404 | 410) =>
        {
          log::debug!(
            "{} address refused at byte {}",
            address.client.name,
            range.start
          );
          self.client.inner.avoided.add(&self.video, address.client);
          address = self.renew(&address).await?;
          lookups += 1;
        }
        result => return result,
      }
    }
  }

  /// Replaces an address, unless another reader already did.
  async fn renew(&self, old: &Arc<Address>) -> Result<Arc<Address>> {
    let mut current = self.address.lock().await;
    if Arc::ptr_eq(&current, old) {
      let (itag, length) = (self.itag, self.length);
      let same_file = move |f: &AudioFormat| f.itag == itag && f.content_length == length;
      let playback = self.client.resolve(&self.video, same_file).await?;
      let format = playback.audio.into_iter().find(same_file);
      *current = format
        .ok_or_else(|| Error::Unplayable {
          reason: UnplayableReason::FileChanged,
        })?
        .address;
    }
    Ok(current.clone())
  }

  async fn fetch(&self, address: &Address, range: &Range<u64>) -> Result<Response> {
    let mut url = address.url.clone();
    for _ in 0..=REDIRECTS {
      let request = self
        .client
        .inner
        .http
        .get(url.clone())
        .timeout(CHUNK_TIMEOUT)
        .header(USER_AGENT, address.client.user_agent)
        .header(ACCEPT_ENCODING, "identity")
        .header(
          header::RANGE,
          format!("bytes={}-{}", range.start, range.end - 1),
        );
      let response = timeout(STALL, request.send())
        .await
        .map_err(|_| Error::Timeout)?
        .map_err(Error::network)?;
      let status = response.status();
      let text = |name| response.headers().get(name)?.to_str().ok();
      if status.is_redirection() {
        // The file moved to another cache of the same service.
        let target = text(LOCATION).and_then(|target| url.join(target).ok());
        if let Some(target) = target.filter(|target| target.scheme() == url.scheme()) {
          url = target;
          continue;
        }
      }
      if !status.is_success() {
        return Err(Error::Http {
          status: status.as_u16(),
          reason: None,
        });
      }
      let start = format!("bytes {}-", range.start);
      let is_exact = text(CONTENT_RANGE).is_some_and(|sent| sent.starts_with(&start));
      if status != StatusCode::PARTIAL_CONTENT || !is_exact {
        return Err(Error::Shape("another part of the audio file"));
      }
      return Ok(response);
    }
    Err(Error::Shape("too many redirects of the audio file"))
  }
}

/// The position of one read.
struct Cursor {
  file: Arc<File>,
  at: u64,
  end: u64,
  /// The answer that arrives now, and the end of its range.
  chunk: Option<(Response, u64)>,
}

impl Cursor {
  async fn next(mut self) -> Option<(Result<Bytes>, Self)> {
    if self.at >= self.end {
      return None;
    }
    let result = self.receive().await;
    if result.is_err() {
      self.end = self.at;
    }
    Some((result, self))
  }

  /// Returns the next bytes. A failure is repaired at the current byte, a few times
  /// without progress.
  async fn receive(&mut self) -> Result<Bytes> {
    let mut wait = FIRST_BACKOFF;
    let mut tries = 1;
    loop {
      let error = match self.receive_once().await {
        Ok(bytes) => return Ok(bytes),
        Err(error) => error,
      };
      self.chunk = None;
      let can_retry = match &error {
        Error::Network(_) | Error::Timeout | Error::Shape(ENDED_EARLY) => true,
        Error::Http { status, .. } => *status == 429 || *status >= 500,
        _ => false,
      };
      if !can_retry || tries >= TRIES {
        return Err(error);
      }
      log::debug!("the audio stopped at byte {} ({error})", self.at);
      tokio::time::sleep(wait).await;
      wait *= 3;
      tries += 1;
    }
  }

  async fn receive_once(&mut self) -> Result<Bytes> {
    let (response, end) = match &mut self.chunk {
      Some(chunk) => chunk,
      None => {
        let end = self.end.min(self.at.saturating_add(CHUNK));
        let response = self.file.open(self.at..end).await?;
        self.chunk.insert((response, end))
      }
    };
    let mut bytes = timeout(STALL, response.chunk())
      .await
      .map_err(|_| Error::Timeout)?
      .map_err(Error::network)?
      .ok_or(Error::Shape(ENDED_EARLY))?;
    bytes.truncate((*end - self.at) as usize);
    self.at += bytes.len() as u64;
    if self.at >= *end {
      self.chunk = None;
    }
    Ok(bytes)
  }
}

type Step = Pin<Box<dyn Future<Output = Option<(Result<Bytes>, Cursor)>> + Send>>;

/// Polls one step of a [`Cursor`] after the other.
struct Pieces {
  next: Option<Step>,
}

impl Stream for Pieces {
  type Item = Result<Bytes>;

  fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
    let Some(step) = self.next.as_mut() else {
      return Poll::Ready(None);
    };
    match step.as_mut().poll(cx) {
      Poll::Pending => Poll::Pending,
      Poll::Ready(Some((bytes, cursor))) => {
        self.next = Some(Box::pin(cursor.next()));
        Poll::Ready(Some(bytes))
      }
      Poll::Ready(None) => {
        self.next = None;
        Poll::Ready(None)
      }
    }
  }
}

#[cfg(test)]
mod tests {
  use std::sync::atomic::{AtomicBool, Ordering};

  use serde_json::json;
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::TcpListener;

  use super::super::resolve::tests::{files, formats, id};
  use super::*;
  use crate::clients::{IOS_PRODUCER, VISIONOS};
  use crate::testing::{Mock, Reply, Request};

  const IOS_FILE: &str = "/player_ios_producer/140?sig=secret-address";
  const VISIONOS_FILE: &str = "/player_visionos/140?sig=secret-address";
  const LENGTH: usize = 2 * 1024 * 1024 + 5000;

  fn audio() -> Vec<u8> {
    (0..LENGTH)
      .map(|i| (i ^ (i >> 8) ^ (i >> 16)) as u8)
      .collect()
  }

  fn player(request: &Request, length: usize) -> serde_json::Value {
    let mut answer = files(request);
    for format in formats(&mut answer) {
      format["contentLength"] = json!(length.to_string());
    }
    answer
  }

  fn asked(request: &Request) -> Range<usize> {
    let range = request.header("range").unwrap();
    let (start, last) = range
      .strip_prefix("bytes=")
      .unwrap()
      .split_once('-')
      .unwrap();
    start.parse().unwrap()..last.parse::<usize>().unwrap() + 1
  }

  fn part(range: Range<usize>) -> Reply {
    let sent = format!("bytes {}-{}/{LENGTH}", range.start, range.end - 1);
    Reply::new(206, &audio()[range]).header("Content-Range", &sent)
  }

  /// A server for player calls and files. `media` answers a file request.
  async fn server(media: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Mock {
    Mock::with(move |request| match request.method.as_str() {
      "POST" => Reply::json(&player(request, LENGTH)),
      _ => media(request),
    })
    .await
  }

  async fn reader(client: &YtMusic) -> StreamReader {
    let playback = client.playback(&id()).await.unwrap();
    client.stream(&id(), playback.best_aac(None).unwrap())
  }

  async fn collect(mut stream: ByteStream) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    while let Some(bytes) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
      data.extend_from_slice(&bytes?);
    }
    Ok(data)
  }

  /// The path and the range of each file request, and `player` for a lookup.
  fn log(mock: &Mock) -> Vec<(String, Range<usize>)> {
    let entry = |r: &Request| match r.method.as_str() {
      "POST" => ("player".to_owned(), 0..0),
      _ => (r.path.clone(), asked(r)),
    };
    mock.requests().iter().map(entry).collect()
  }

  fn lookup() -> (String, Range<usize>) {
    ("player".to_owned(), 0..0)
  }

  fn file(path: &str, range: Range<usize>) -> (String, Range<usize>) {
    (path.to_owned(), range)
  }

  #[test]
  fn a_reader_can_move_between_threads() {
    fn is_shared<T: Clone + Send + Sync + 'static>() {}
    is_shared::<StreamReader>();
  }

  #[tokio::test]
  async fn a_read_crosses_the_chunk_border_without_credentials() {
    let mock = server(|request| part(asked(request))).await;
    let client = mock.signed_in();
    let reader = reader(&client).await;
    assert_eq!(reader.len(), LENGTH as u64);
    assert!(!reader.is_empty());
    let data = collect(reader.read(100..LENGTH as u64 + 9)).await.unwrap();
    assert!(data == audio()[100..]);

    let chunk = CHUNK as usize;
    assert_eq!(
      log(&mock),
      [
        lookup(),
        file(IOS_FILE, 100..100 + chunk),
        file(IOS_FILE, 100 + chunk..100 + 2 * chunk),
        file(IOS_FILE, 100 + 2 * chunk..LENGTH),
      ]
    );
    for request in mock.requests() {
      assert_eq!(request.header("authorization"), None);
      assert!(request.header("cookie").is_none_or(|c| c == "SOCS=CAI"));
      let agent = request.header("user-agent").unwrap();
      assert!(agent.starts_with("com.google.ios.youtubeproducer/"));
      if request.method == "GET" {
        assert_eq!(request.header("cookie"), None);
        assert_eq!(request.header("x-goog-visitor-id"), None);
        assert_eq!(request.header("accept-encoding"), Some("identity"));
      }
    }
  }

  #[tokio::test]
  async fn an_empty_range_asks_for_nothing() {
    let mock = server(|request| part(asked(request))).await;
    let reader = reader(&mock.guest()).await;
    let end = reader.len();
    assert!(collect(reader.read(end..end + 5)).await.unwrap().is_empty());
    assert!(reader.read_all(7..7).await.unwrap().is_empty());
    assert_eq!(mock.requests().len(), 1);
  }

  #[tokio::test]
  async fn a_refused_address_is_replaced_at_the_current_byte() {
    let chunk = CHUNK as usize;
    let mock = server(move |request| {
      let range = asked(request);
      if request.path == IOS_FILE && range.start >= chunk {
        return Reply::new(403, "");
      }
      part(range)
    })
    .await;
    let client = mock.guest();
    let reader = reader(&client).await;
    let data = reader.read_all(0..reader.len()).await.unwrap();
    assert!(data == audio());
    assert_eq!(
      log(&mock),
      [
        lookup(),
        file(IOS_FILE, 0..chunk),
        file(IOS_FILE, chunk..2 * chunk),
        lookup(),
        file(VISIONOS_FILE, chunk..2 * chunk),
        file(VISIONOS_FILE, 2 * chunk..LENGTH),
      ]
    );
    // The refused client stays the last choice for this video, and only for this one.
    client.playback(&id()).await.unwrap();
    let other = VideoId::new("video-00002").unwrap();
    let _ = client.playback(&other).await;
    let name = |r: &Request| r.header("x-youtube-client-name").unwrap().to_owned();
    let names: Vec<_> = mock.requests()[6..].iter().map(name).collect();
    assert_eq!(names[..2], ["101", "92"]);
  }

  #[tokio::test]
  async fn a_file_that_every_client_refuses_ends_the_read() {
    let mock = server(|_| Reply::new(403, "")).await;
    let reader = reader(&mock.guest()).await;
    let mut stream = reader.read(0..10);
    let mut next = async || std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await;
    let error = next().await.unwrap().unwrap_err();
    assert!(matches!(error, Error::Http { status: 403, .. }));
    assert!(!format!("{error} {error:?}").contains("secret"));
    assert!(next().await.is_none());
    assert_eq!(mock.requests().len(), 6);
  }

  #[tokio::test]
  async fn a_read_survives_a_dead_address_and_a_capped_client() {
    let chunk = CHUNK as usize;
    let first_address_is_dead = AtomicBool::new(false);
    let mock = server(move |request| {
      let range = asked(request);
      let is_dead = match request.path.as_str() {
        IOS_FILE => range.start >= chunk && !first_address_is_dead.swap(true, Ordering::SeqCst),
        _ => true,
      };
      if is_dead {
        return Reply::new(403, "");
      }
      part(range)
    })
    .await;
    let reader = reader(&mock.guest()).await;
    let data = reader.read_all(0..2 * CHUNK).await.unwrap();
    assert!(data == audio()[..2 * chunk]);
    assert_eq!(
      log(&mock),
      [
        lookup(),
        file(IOS_FILE, 0..chunk),
        file(IOS_FILE, chunk..2 * chunk),
        lookup(),
        file(VISIONOS_FILE, chunk..2 * chunk),
        lookup(),
        file(IOS_FILE, chunk..2 * chunk),
      ]
    );
  }

  #[tokio::test]
  async fn a_new_address_of_another_file_is_refused() {
    let has_changed = AtomicBool::new(false);
    let mock = Mock::with(move |request| match request.method.as_str() {
      "POST" => {
        let length = LENGTH + usize::from(has_changed.load(Ordering::SeqCst));
        Reply::json(&player(request, length))
      }
      _ => {
        has_changed.store(true, Ordering::SeqCst);
        Reply::new(403, "")
      }
    })
    .await;
    let result = reader(&mock.guest()).await.read_all(0..10).await;
    assert!(matches!(result, Err(Error::Unplayable { .. })));
    // The first lookup, the refusal, and a lookup with each client.
    assert_eq!(mock.requests().len(), 4);
  }

  #[tokio::test]
  async fn an_expired_address_is_replaced_before_it_is_used() {
    let is_first = AtomicBool::new(true);
    let mock = Mock::with(move |request| match request.method.as_str() {
      "POST" => {
        let mut answer = player(request, LENGTH);
        if is_first.swap(false, Ordering::SeqCst) {
          answer["streamingData"]["expiresInSeconds"] = json!("200");
        }
        Reply::json(&answer)
      }
      _ => part(asked(request)),
    })
    .await;
    let reader = reader(&mock.guest()).await;
    assert!(reader.read_all(5..10).await.unwrap() == audio()[5..10]);
    reader.read_all(0..10).await.unwrap();
    // The client did nothing wrong, so it stays the first choice.
    assert_eq!(
      log(&mock),
      [
        lookup(),
        lookup(),
        file(IOS_FILE, 5..10),
        file(IOS_FILE, 0..10)
      ]
    );
  }

  #[tokio::test]
  async fn two_readers_share_one_new_address() {
    let mock = server(|request| match request.path.as_str() {
      IOS_FILE => Reply::new(410, ""),
      _ => part(asked(request)),
    })
    .await;
    let reader = reader(&mock.guest()).await;
    let (first, second) = (reader.clone(), reader);
    let (a, b) = tokio::join!(first.read_all(0..50), collect(second.read(1000..1050)));
    assert!(a.unwrap() == audio()[..50] && b.unwrap() == audio()[1000..1050]);
    // Both readers were refused, and one lookup served them.
    let entries = log(&mock);
    let count = |path: &str| entries.iter().filter(|(p, _)| p == path).count();
    assert_eq!((count(IOS_FILE), count("player")), (2, 2));
  }

  #[tokio::test]
  async fn a_short_answer_continues_at_the_current_byte() {
    let mock = server(|request| {
      let range = asked(request);
      part(range.start..range.end.min(range.start + 600))
    })
    .await;
    let reader = reader(&mock.guest()).await;
    let data = reader.read_all(0..1000).await.unwrap();
    assert!(data == audio()[..1000]);
    assert_eq!(
      log(&mock)[1..],
      [file(IOS_FILE, 0..1000), file(IOS_FILE, 600..1000)]
    );
  }

  #[tokio::test]
  async fn a_broken_server_is_asked_three_times() {
    let mock = server(|_| Reply::new(503, "")).await;
    let result = reader(&mock.guest()).await.read_all(0..10).await;
    assert!(matches!(result, Err(Error::Http { status: 503, .. })));
    assert_eq!(mock.requests().len(), 1 + 3);
  }

  #[tokio::test]
  async fn an_answer_with_other_bytes_is_refused() {
    let replies = [
      Reply::new(200, "0123456789"),
      Reply::new(206, "0123456789"),
      Reply::new(206, "0123456789").header("Content-Range", "bytes 50-59/100"),
    ];
    for reply in replies {
      let mock = server(move |_| reply.clone()).await;
      let result = reader(&mock.guest()).await.read_all(5..15).await;
      assert!(matches!(result, Err(Error::Shape(_))));
      assert_eq!(mock.requests().len(), 2);
    }
  }

  #[tokio::test]
  async fn a_redirect_to_another_cache_is_followed() {
    let mock = server(|request| match request.path.as_str() {
      IOS_FILE => Reply::new(302, "").header("Location", "/cache/140"),
      _ => part(asked(request)),
    })
    .await;
    let reader = reader(&mock.guest()).await;
    assert!(reader.read_all(5..15).await.unwrap() == audio()[5..15]);
    let expected = [file(IOS_FILE, 5..15), file("/cache/140", 5..15)];
    assert_eq!(log(&mock)[1..], expected);
  }

  /// A file server that sends half of the first answer. Then it closes the connection
  /// or stays silent.
  async fn unreliable_server(is_silent: bool) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/140", listener.local_addr().unwrap());
    tokio::spawn(async move {
      let mut open = Vec::new();
      for start in [0, 50] {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
          stream.read_buf(&mut head).await.unwrap();
        }
        let range = format!("bytes={start}-99");
        assert!(String::from_utf8_lossy(&head).contains(&range));
        let answer = format!(
          "HTTP/1.1 206 X\r\nContent-Length: {}\r\nContent-Range: bytes {start}-99/{LENGTH}\r\n\r\n",
          100 - start
        );
        stream.write_all(answer.as_bytes()).await.unwrap();
        stream.write_all(&audio()[start..start + 50]).await.unwrap();
        if is_silent {
          open.push(stream);
        }
      }
      std::future::pending::<()>().await;
    });
    url
  }

  async fn unreliable_reader(is_silent: bool) -> StreamReader {
    let url = unreliable_server(is_silent).await;
    let mock = Mock::with(move |request| {
      let mut answer = player(request, LENGTH);
      for format in formats(&mut answer) {
        format["url"] = json!(url);
      }
      Reply::json(&answer)
    })
    .await;
    reader(&mock.guest()).await
  }

  #[tokio::test]
  async fn a_closed_connection_continues_at_the_current_byte() {
    let reader = unreliable_reader(false).await;
    let data = collect(reader.read(0..100)).await.unwrap();
    assert!(data == audio()[..100]);
  }

  #[tokio::test]
  async fn a_silent_server_is_left_after_the_stall_time() {
    let reader = unreliable_reader(true).await;
    let mut stream = reader.read(0..100);
    let first = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await;
    let mut data = first.unwrap().unwrap().to_vec();
    assert!(data == audio()[..50]);
    let start = std::time::Instant::now();
    let skip_time = async {
      tokio::time::pause();
      tokio::time::advance(STALL).await;
      tokio::time::resume();
    };
    let (rest, ()) = tokio::join!(collect(stream), skip_time);
    data.extend(rest.unwrap());
    assert!(data == audio()[..100]);
    assert!(start.elapsed() < STALL);
  }

  #[test]
  fn a_stream_can_be_made_outside_a_runtime() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let mock = runtime.block_on(server(|request| part(asked(request))));
    let reader = runtime.block_on(reader(&mock.guest()));
    let stream = reader.read(0..10);
    let data = runtime.block_on(collect(stream)).unwrap();
    assert!(data == audio()[..10]);
  }

  /// The time between two calls of the live service.
  const PAUSE: Duration = Duration::from_millis(500);

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_a_public_track_is_read_at_the_start_and_in_the_middle() {
    let start = Instant::now();
    let client = YtMusic::new().unwrap();
    let id = VideoId::new("9RfVp-GhKfs").unwrap();
    let playback = client.playback(&id).await.unwrap();
    let reader = client.stream(&id, playback.best_aac(None).unwrap());
    tokio::time::sleep(PAUSE).await;
    let head = reader.read_all(0..64 * 1024).await.unwrap();
    assert!(head.len() == 64 * 1024 && &head[4..8] == b"ftyp");
    tokio::time::sleep(PAUSE).await;
    let middle = reader.len() / 2;
    let part = collect(reader.read(middle..middle + 64 * 1024))
      .await
      .unwrap();
    assert_eq!(part.len(), 64 * 1024);
    println!("{} ms", (start.elapsed() - 2 * PAUSE).as_millis());
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn live_the_second_client_reads_the_same_file() {
    let start = Instant::now();
    let client = YtMusic::new().unwrap();
    let id = VideoId::new("9RfVp-GhKfs").unwrap();
    client.inner.avoided.add(&id, &IOS_PRODUCER);
    let playback = client.playback(&id).await.unwrap();
    let format = playback.best_aac(None).unwrap();
    assert_eq!(format.address.client.name, VISIONOS.name);
    tokio::time::sleep(PAUSE).await;
    let head = client.stream(&id, format).read_all(0..1024).await.unwrap();
    assert_eq!(&head[4..8], b"ftyp");
    println!("{} ms", (start.elapsed() - PAUSE).as_millis());
  }
}
