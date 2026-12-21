//! A loopback server that plays back prepared answers and records the requests.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::auth::Session;
use crate::YtMusic;

#[derive(Clone, Debug)]
pub(crate) struct Reply {
  pub status: u16,
  pub headers: Vec<(String, String)>,
  pub body: Vec<u8>,
}

impl Reply {
  pub(crate) fn new(status: u16, body: impl Into<Vec<u8>>) -> Self {
    Self {
      status,
      headers: Vec::new(),
      body: body.into(),
    }
  }

  pub(crate) fn json(body: &Value) -> Self {
    Self::new(200, body.to_string())
  }

  pub(crate) fn header(mut self, name: &str, value: &str) -> Self {
    self.headers.push((name.to_owned(), value.to_owned()));
    self
  }
}

#[derive(Clone, Debug)]
pub(crate) struct Request {
  pub method: String,
  pub path: String,
  pub headers: Vec<(String, String)>,
  pub body: Vec<u8>,
}

impl Request {
  pub(crate) fn header(&self, name: &str) -> Option<&str> {
    self
      .headers
      .iter()
      .find(|(key, _)| key.eq_ignore_ascii_case(name))
      .map(|(_, value)| value.as_str())
  }

  pub(crate) fn json(&self) -> Value {
    serde_json::from_slice(&self.body).unwrap_or(Value::Null)
  }
}

pub(crate) struct Mock {
  pub url: String,
  requests: Arc<Mutex<Vec<Request>>>,
}

impl Mock {
  /// Answers each request with the next reply. After the last one it answers 500.
  pub(crate) async fn start(replies: impl IntoIterator<Item = Reply>) -> Self {
    let queue = Mutex::new(replies.into_iter().collect::<VecDeque<_>>());
    Self::with(move |_| {
      let next = queue.lock().unwrap().pop_front();
      next.unwrap_or_else(|| Reply::new(500, "no reply left"))
    })
    .await
  }

  /// Answers each request with the result of a function.
  pub(crate) async fn with(answer: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> Self {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let answer = Arc::new(answer);
    tokio::spawn(async move {
      while let Ok((stream, _)) = listener.accept().await {
        let (log, answer) = (log.clone(), answer.clone());
        tokio::spawn(async move {
          let _ = serve(stream, &log, &*answer).await;
        });
      }
    });
    Self { url, requests }
  }

  pub(crate) fn requests(&self) -> Vec<Request> {
    self.requests.lock().unwrap().clone()
  }

  pub(crate) fn guest(&self) -> YtMusic {
    YtMusic::builder().base_url(&self.url).build().unwrap()
  }

  pub(crate) fn signed_in(&self) -> YtMusic {
    self.with_session(crate::auth::tests::session())
  }

  pub(crate) fn with_session(&self, session: Session) -> YtMusic {
    YtMusic::builder()
      .base_url(&self.url)
      .session(Some(session))
      .build()
      .unwrap()
  }
}

async fn serve(
  mut stream: TcpStream,
  log: &Mutex<Vec<Request>>,
  answer: &(impl Fn(&Request) -> Reply + ?Sized),
) -> std::io::Result<()> {
  let mut data = Vec::new();
  let head_end = loop {
    if let Some(at) = data.windows(4).position(|w| w == b"\r\n\r\n") {
      break at;
    }
    if stream.read_buf(&mut data).await? == 0 {
      return Ok(());
    }
  };
  let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
  let mut lines = head.split("\r\n");
  let mut start = lines.next().unwrap_or_default().split(' ');
  let method = start.next().unwrap_or_default().to_owned();
  let path = start.next().unwrap_or_default().to_owned();
  let headers: Vec<(String, String)> = lines
    .filter_map(|line| line.split_once(": "))
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .collect();
  let length = headers
    .iter()
    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
    .and_then(|(_, value)| value.parse::<usize>().ok())
    .unwrap_or(0);
  let mut body = data.split_off(head_end + 4);
  while body.len() < length {
    if stream.read_buf(&mut body).await? == 0 {
      return Ok(());
    }
  }
  let request = Request {
    method,
    path,
    headers,
    body,
  };
  let reply = answer(&request);
  log.lock().unwrap().push(request);
  let mut head = format!(
    "HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n",
    reply.status,
    reply.body.len()
  );
  for (name, value) in &reply.headers {
    head.push_str(&format!("{name}: {value}\r\n"));
  }
  head.push_str("\r\n");
  stream.write_all(head.as_bytes()).await?;
  stream.write_all(&reply.body).await?;
  stream.shutdown().await
}

/// Loads `tests/fixtures/<name>.json`.
pub(crate) fn fixture(name: &str) -> Value {
  let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
  let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
  serde_json::from_str(&text).unwrap()
}
