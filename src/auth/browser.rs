//! Sign-in through an installed browser with a profile of its own. This module needs the
//! feature `browser-login`.
//!
//! The window is a normal browser window without remote control. When the history of
//! the profile shows YouTube Music, the window closes. The browser then opens one more
//! time without a window and lists the YouTube cookies of that profile. The normal
//! profile of the user is never touched.
//!
//! The profile can hold a live Google login, so end each sign-in with [`SignIn::finish`] or
//! [`SignIn::cancel`]. After a crash of the host, [`remove_leftover_profile`] removes it.
//!
//! The crate reads the cookies through a control port of the browser on 127.0.0.1. For some
//! seconds a program of another local account can use this port too, and it has no password.
//! Do not sign in on a computer that you share with people whom you do not trust.

use std::{
  io,
  path::{Path, PathBuf},
  process::Stdio,
  time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
  net::TcpStream,
  process::{Child, Command},
  time::{Instant, sleep, timeout, timeout_at},
};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, connect_async, tungstenite::Message};

use super::{Cookie, Session};
use crate::{Error, Result};

const SIGN_IN_URL: &str = "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fmusic.youtube.com%2F";
/// The pages after a sign-in. An account without Premium can land on the second one.
const LANDINGS: [&str; 2] = [
  "https://music.youtube.com/",
  "https://www.youtube.com/premium",
];
const PROFILE: &str = "ytmusic-sign-in";
const START_LIMIT: Duration = Duration::from_secs(20);
const CLOSE_LIMIT: Duration = Duration::from_secs(10);
/// A drop blocks its thread, so it waits less.
const DROP_LIMIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(100);
const HISTORY_POLL: Duration = Duration::from_secs(1);
/// The last cookie arrives with the page itself.
const LANDING_TIME: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
  Firefox,
  Chromium,
}

/// An installed browser that can show the sign-in page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
  name: &'static str,
  program: PathBuf,
  family: Family,
}

impl Browser {
  /// The installed browsers: Firefox, Chrome, Edge and Brave, and Chromium on macOS and Linux,
  /// when they are in their usual places. Firefox comes first, because Chrome on Windows can bind a
  /// session to the browser, and a copy of a bound session ends after a few hours.
  pub fn installed() -> Vec<Self> {
    candidates()
      .into_iter()
      .filter(|browser| browser.program.is_file())
      .collect()
  }

  /// The name to show to the user, for example "Firefox".
  pub fn name(&self) -> &str {
    self.name
  }

  /// Opens the sign-in page. `folder` is a private folder of the host. The profile lives
  /// there until the sign-in ends, but the profile of a snap browser lives in
  /// `~/snap/<browser>/common`. After a crash, call [`remove_leftover_profile`]: it is not
  /// enough to delete `folder`.
  pub async fn sign_in(&self, folder: &Path) -> Result<SignIn> {
    // A browser can read a relative path from a folder of its own.
    let profile = std::path::absolute(self.profile_folder(folder)).map_err(profile_error)?;
    remove_profile(&profile).await?;
    self.create_profile(&profile).await.map_err(profile_error)?;
    let mut command = self.command(&profile);
    match self.family {
      Family::Firefox => command.args(["--new-window", SIGN_IN_URL]),
      Family::Chromium => command.args(["--disable-sync", "--new-window", SIGN_IN_URL]),
    };
    let window = command.spawn().map_err(|_| cannot_start())?;
    Ok(SignIn {
      browser: self.clone(),
      profile,
      window,
    })
  }

  /// A snap can write only below its own folder.
  fn profile_folder(&self, folder: &Path) -> PathBuf {
    if self.program.starts_with("/snap/bin")
      && let (Some(home), Some(snap)) = (std::env::var_os("HOME"), self.program.file_name())
    {
      let snap = Path::new(&home).join("snap").join(snap);
      return snap.join("common").join(PROFILE);
    }
    folder.join(PROFILE)
  }

  async fn create_profile(&self, profile: &Path) -> io::Result<()> {
    let mut builder = tokio::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(profile).await?;
    if self.family == Family::Firefox {
      let settings = "user_pref(\"browser.shell.checkDefaultBrowser\", false);\n\
                      user_pref(\"browser.aboutwelcome.enabled\", false);\n";
      tokio::fs::write(profile.join("user.js"), settings).await?;
    }
    Ok(())
  }

  fn command(&self, profile: &Path) -> Command {
    let mut command = Command::new(&self.program);
    match self.family {
      Family::Firefox => {
        command.args(["--new-instance", "--profile"]).arg(profile);
        // The first process on Windows is a launcher that does not wait by default.
        #[cfg(windows)]
        command.arg("--wait-for-browser");
      }
      Family::Chromium => {
        let mut folder = std::ffi::OsString::from("--user-data-dir=");
        folder.push(profile);
        command.arg(folder);
        command.args(["--no-first-run", "--no-default-browser-check"]);
      }
    }
    command
      .stdin(Stdio::null())
      .stdout(Stdio::null())
      .stderr(Stdio::null())
      .kill_on_drop(true);
    command
  }

  /// Opens the closed profile without a window and lists its cookies.
  async fn read(&self, profile: &Path, window: &mut Child) -> Result<Session> {
    let mut control = self.control(profile, window).await?;
    let answer = timeout(START_LIMIT, self.cookies(&mut control)).await;
    let close = match self.family {
      Family::Firefox => "browser.close",
      Family::Chromium => "Browser.close",
    };
    let _ = timeout(POLL * 20, control.call(close, json!({}))).await;
    let (cookies, user_agent) = answer.map_err(|_| no_answer())??;
    let session = Session::from_cookies(cookies)?;
    Ok(match user_agent {
      Some(agent) => session.with_user_agent(agent),
      None => session,
    })
  }

  /// The new browser takes the place of the closed `window`.
  async fn control(&self, profile: &Path, window: &mut Child) -> Result<Control> {
    let mut command = self.command(profile);
    command.arg("--remote-debugging-port=0");
    let port_file = match self.family {
      Family::Firefox => {
        command.arg("--headless");
        profile.join("WebDriverBiDiServer.json")
      }
      Family::Chromium => {
        command.args(["--headless=new", "about:blank"]);
        profile.join("DevToolsActivePort")
      }
    };
    let _ = tokio::fs::remove_file(&port_file).await;
    *window = command.spawn().map_err(|_| cannot_start())?;
    let end = Instant::now() + START_LIMIT;
    while Instant::now() < end {
      let text = tokio::fs::read_to_string(&port_file)
        .await
        .unwrap_or_default();
      if let Some(address) = self.control_address(&text)
        && let Ok(Ok((socket, _))) = timeout_at(end, connect_async(address)).await
      {
        return Ok(Control { socket, last_id: 0 });
      }
      sleep(POLL).await;
    }
    Err(no_answer())
  }

  fn control_address(&self, port_file: &str) -> Option<String> {
    match self.family {
      Family::Firefox => {
        let server: Value = serde_json::from_str(port_file).ok()?;
        let port = u16::try_from(server["ws_port"].as_u64()?).ok()?;
        Some(format!("ws://127.0.0.1:{port}/session"))
      }
      Family::Chromium => {
        let (port, path) = port_file.trim().split_once('\n')?;
        let port: u16 = port.trim().parse().ok()?;
        Some(format!("ws://127.0.0.1:{port}{}", path.trim()))
      }
    }
  }

  async fn cookies(&self, control: &mut Control) -> Result<(Vec<Cookie>, Option<String>)> {
    let (agent, list) = match self.family {
      Family::Firefox => {
        let session = control
          .call("session.new", json!({ "capabilities": {} }))
          .await?;
        let agent = session["capabilities"]["userAgent"].clone();
        (agent, control.call("storage.getCookies", json!({})).await?)
      }
      Family::Chromium => {
        let version = control.call("Browser.getVersion", json!({})).await?;
        let agent = version["userAgent"].clone();
        (agent, control.call("Storage.getCookies", json!({})).await?)
      }
    };
    let cookies = list["cookies"].as_array().ok_or_else(no_answer)?;
    // The window that signed in did not have the "Headless" mark.
    let agent = agent
      .as_str()
      .map(|agent| agent.replace("HeadlessChrome", "Chrome"));
    Ok((cookies.iter().filter_map(read_cookie).collect(), agent))
  }
}

/// An open sign-in window. A drop closes the browser by force and tries to remove the profile.
/// It can block the thread for some seconds.
pub struct SignIn {
  browser: Browser,
  profile: PathBuf,
  window: Child,
}

impl SignIn {
  /// Waits until the sign-in is complete or the user closes the browser.
  /// The host sets the time limit.
  pub async fn wait(&mut self) {
    let files: &[&str] = match self.browser.family {
      Family::Firefox => &["places.sqlite-wal", "places.sqlite"],
      Family::Chromium => &["Default/History", "Default/History-journal"],
    };
    while timeout(HISTORY_POLL, self.window.wait()).await.is_err() {
      for file in files {
        let history = tokio::fs::read(self.profile.join(file)).await;
        if history.is_ok_and(|history| has_landed(&history)) {
          sleep(LANDING_TIME).await;
          return;
        }
      }
    }
  }

  /// Closes the browser when it is still open and takes the session. The profile is
  /// removed, also after an error.
  pub async fn finish(mut self) -> Result<Session> {
    stop(&mut self.window, false).await;
    let session = self.browser.read(&self.profile, &mut self.window).await;
    stop(&mut self.window, false).await;
    let removed = remove_profile(&self.profile).await;
    let session = session?;
    removed?;
    Ok(session)
  }

  /// Closes the browser by force and removes the profile.
  pub async fn cancel(mut self) -> Result<()> {
    stop(&mut self.window, true).await;
    remove_profile(&self.profile).await
  }
}

impl Drop for SignIn {
  fn drop(&mut self) {
    if let (Ok(None), Some(id)) = (self.window.try_wait(), self.window.id()) {
      let _ = close_request(id, true).status();
    }
    let end = std::time::Instant::now() + DROP_LIMIT;
    while std::fs::remove_dir_all(&self.profile).is_err()
      && self.profile.exists()
      && std::time::Instant::now() < end
    {
      std::thread::sleep(POLL);
    }
  }
}

/// Removes the profile of a sign-in that did not end, for example after a crash of the host.
/// `folder` is the one of [`Browser::sign_in`]. Call it only when no sign-in is open there,
/// because it removes that profile too.
pub async fn remove_leftover_profile(folder: &Path) -> Result<()> {
  for browser in candidates() {
    remove_profile(&browser.profile_folder(folder)).await?;
  }
  Ok(())
}

/// One control connection to the browser on the loopback address.
struct Control {
  socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
  last_id: u64,
}

impl Control {
  async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
    self.last_id += 1;
    let request = json!({ "id": self.last_id, "method": method, "params": params });
    let request = Message::text(request.to_string());
    self.socket.send(request).await.map_err(|_| no_answer())?;
    while let Some(Ok(message)) = self.socket.next().await {
      let Message::Text(text) = message else {
        continue;
      };
      let mut answer: Value = serde_json::from_str(text.as_str()).map_err(|_| no_answer())?;
      if answer["id"].as_u64() == Some(self.last_id) {
        return match answer.get_mut("result") {
          Some(result) => Ok(result.take()),
          None => Err(no_answer()),
        };
      }
    }
    Err(no_answer())
  }
}

/// Looks for a visit to a landing page in the bytes of a history file.
fn has_landed(history: &[u8]) -> bool {
  LANDINGS.iter().any(|page| {
    history
      .windows(page.len() + 1)
      // After `=` the address is only a part of the address of another page.
      .any(|part| part[0] != b'=' && &part[1..] == page.as_bytes())
  })
}

/// Reads the cookie form of both protocols.
fn read_cookie(cookie: &Value) -> Option<Cookie> {
  let value = &cookie["value"];
  let value = value.as_str().or_else(|| value["value"].as_str())?;
  let expiry = ["expires", "expiry"]
    .into_iter()
    .find_map(|key| cookie[key].as_f64())
    .filter(|seconds| *seconds > 0.0);
  Some(
    Cookie::new(cookie["name"].as_str()?, value, cookie["domain"].as_str()?)
      .with_path(cookie["path"].as_str().unwrap_or("/"))
      .with_expiry(expiry.map(|seconds| seconds as i64)),
  )
}

/// Asks the browser to close, so that it saves its cookies, and stops it after a limit.
/// Nothing is saved `by_force`.
async fn stop(process: &mut Child, by_force: bool) {
  if let (Ok(None), Some(id)) = (process.try_wait(), process.id()) {
    let _ = Command::from(close_request(id, by_force)).status().await;
  }
  if timeout(CLOSE_LIMIT, process.wait()).await.is_err() {
    let _ = process.kill().await;
  }
}

/// The command that closes a browser, on Windows with its child processes.
fn close_request(id: u32, by_force: bool) -> std::process::Command {
  let id = id.to_string();
  let mut request = if cfg!(windows) {
    let mut request = std::process::Command::new("taskkill");
    request.args(["/T", "/PID", &id]);
    request.args(by_force.then_some("/F"));
    request
  } else {
    let mut request = std::process::Command::new("kill");
    request.args([if by_force { "-KILL" } else { "-TERM" }, &id]);
    request
  };
  request
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
  request
}

/// Removes the profile. A late child process can hold a file for a short time.
async fn remove_profile(profile: &Path) -> Result<()> {
  let end = Instant::now() + CLOSE_LIMIT;
  loop {
    match tokio::fs::remove_dir_all(profile).await {
      Ok(()) => return Ok(()),
      Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
      Err(error) if Instant::now() >= end => return Err(profile_error(error)),
      Err(_) => sleep(POLL).await,
    }
  }
}

fn candidates() -> Vec<Browser> {
  let mut list = Vec::new();
  let mut add = |name, family, program| {
    list.push(Browser {
      name,
      program,
      family,
    });
  };
  if cfg!(windows) {
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LocalAppData"]
      .into_iter()
      .filter_map(std::env::var_os)
      .map(PathBuf::from)
      .collect();
    for (name, family, path) in [
      ("Firefox", Family::Firefox, "Mozilla Firefox/firefox.exe"),
      (
        "Chrome",
        Family::Chromium,
        "Google/Chrome/Application/chrome.exe",
      ),
      (
        "Edge",
        Family::Chromium,
        "Microsoft/Edge/Application/msedge.exe",
      ),
      (
        "Brave",
        Family::Chromium,
        "BraveSoftware/Brave-Browser/Application/brave.exe",
      ),
    ] {
      for root in &roots {
        add(name, family, root.join(path));
      }
    }
  } else if cfg!(target_os = "macos") {
    for (name, family, path) in [
      (
        "Firefox",
        Family::Firefox,
        "Firefox.app/Contents/MacOS/firefox",
      ),
      (
        "Chrome",
        Family::Chromium,
        "Google Chrome.app/Contents/MacOS/Google Chrome",
      ),
      (
        "Edge",
        Family::Chromium,
        "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
      ),
      (
        "Brave",
        Family::Chromium,
        "Brave Browser.app/Contents/MacOS/Brave Browser",
      ),
      (
        "Chromium",
        Family::Chromium,
        "Chromium.app/Contents/MacOS/Chromium",
      ),
    ] {
      add(name, family, Path::new("/Applications").join(path));
    }
  } else {
    // `/usr/bin/firefox` of Ubuntu only starts the snap, so the snap comes first.
    let mut folders = vec![PathBuf::from("/snap/bin")];
    folders.extend(
      std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| folder.is_absolute()),
    );
    for (name, family, program) in [
      ("Firefox", Family::Firefox, "firefox"),
      ("Chrome", Family::Chromium, "google-chrome-stable"),
      ("Chrome", Family::Chromium, "google-chrome"),
      ("Chromium", Family::Chromium, "chromium"),
      ("Chromium", Family::Chromium, "chromium-browser"),
      ("Brave", Family::Chromium, "brave-browser"),
      ("Brave", Family::Chromium, "brave"),
      ("Edge", Family::Chromium, "microsoft-edge-stable"),
    ] {
      for folder in &folders {
        add(name, family, folder.join(program));
      }
    }
  }
  list
}

fn cannot_start() -> Error {
  Error::Login("the browser did not start".to_owned())
}

fn no_answer() -> Error {
  Error::Login("the browser did not give the sign-in back".to_owned())
}

fn profile_error(error: io::Error) -> Error {
  Error::Login(format!(
    "the sign-in folder is not usable: {}",
    error.kind()
  ))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn browser(family: Family) -> Browser {
    Browser {
      name: "Test",
      program: PathBuf::from("/opt/browser"),
      family,
    }
  }

  #[test]
  fn the_control_address_stays_on_the_loopback_host() {
    let chromium = browser(Family::Chromium);
    let address = chromium.control_address("4321\n/devtools/browser/abc\n");
    assert_eq!(
      address.as_deref(),
      Some("ws://127.0.0.1:4321/devtools/browser/abc")
    );
    let firefox = browser(Family::Firefox);
    let address = firefox.control_address(r#"{"ws_host":"example.test","ws_port":4321}"#);
    assert_eq!(address.as_deref(), Some("ws://127.0.0.1:4321/session"));
    for half_written in ["", "4321", "{\"ws_port\":", "{\"ws_port\":99999}"] {
      assert_eq!(chromium.control_address(half_written), None);
      assert_eq!(firefox.control_address(half_written), None);
    }
  }

  #[test]
  fn the_sign_in_window_has_no_remote_control() {
    for family in [Family::Firefox, Family::Chromium] {
      let command = browser(family).command(Path::new("/tmp/profile"));
      let arguments = format!("{:?}", command.as_std());
      assert!(!arguments.contains("remote-debugging"), "{arguments}");
      assert!(!arguments.contains("headless"), "{arguments}");
    }
  }

  #[test]
  fn only_a_visit_to_the_landing_page_ends_the_sign_in() {
    assert!(has_landed(
      b"\x05\x11https://music.youtube.com/YouTube Music"
    ));
    assert!(has_landed(b"\x01https://www.youtube.com/premium?x=1"));
    for other in [
      "",
      SIGN_IN_URL,
      "https://accounts.google.com/x?continue=https://music.youtube.com/",
      "\x01https://www.youtube.com/",
    ] {
      assert!(!has_landed(other.as_bytes()), "{other}");
    }
  }

  #[test]
  fn both_cookie_forms_are_read() {
    let chromium =
      json!({ "name": "A", "value": "b", "domain": ".youtube.com", "path": "/", "expires": -1 });
    let firefox = json!({
      "name": "A", "value": { "type": "string", "value": "b" },
      "domain": ".youtube.com", "path": "/", "expiry": 1_900_000_000,
    });
    let plain = Cookie::new("A", "b", ".youtube.com");
    assert_eq!(read_cookie(&chromium), Some(plain.clone()));
    assert_eq!(
      read_cookie(&firefox),
      Some(plain.with_expiry(Some(1_900_000_000)))
    );
    assert_eq!(read_cookie(&json!({ "name": "A" })), None);
  }

  #[tokio::test]
  async fn a_profile_of_an_earlier_sign_in_is_removed() {
    let folder = tempfile::tempdir().unwrap();
    let profile = folder.path().join(PROFILE);
    std::fs::create_dir_all(profile.join("Default")).unwrap();
    std::fs::write(profile.join("Default/Cookies"), "old").unwrap();
    remove_profile(&profile).await.unwrap();
    remove_profile(&profile).await.unwrap();
    assert!(!profile.exists() && folder.path().exists());
  }

  /// Chrome on Windows reads a relative path below its own program folder.
  #[tokio::test]
  async fn a_relative_folder_gives_the_browser_an_absolute_profile() {
    let mut browser = browser(Family::Chromium);
    browser.program = PathBuf::from(if cfg!(windows) { "whoami" } else { "true" });
    let folder = Path::new("target/relative-sign-in");
    let sign_in = browser.sign_in(folder).await.unwrap();
    let profile = sign_in.profile.clone();
    sign_in.cancel().await.unwrap();
    std::fs::remove_dir(folder).unwrap();
    assert!(profile.is_absolute() && profile.ends_with(folder.join(PROFILE)));
  }

  #[tokio::test]
  async fn a_leftover_profile_is_removed_from_the_folder_of_the_host() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join(PROFILE)).unwrap();
    std::fs::write(folder.path().join("other"), "").unwrap();
    remove_leftover_profile(folder.path()).await.unwrap();
    assert!(!folder.path().join(PROFILE).exists());
    assert!(folder.path().join("other").exists());
  }

  #[tokio::test]
  #[ignore = "starts the installed browsers without a window"]
  async fn a_dropped_sign_in_leaves_no_browser_and_no_profile() {
    for browser in Browser::installed() {
      let folder = tempfile::tempdir().unwrap();
      let profile = browser.profile_folder(folder.path());
      browser.create_profile(&profile).await.unwrap();
      let sign_in = SignIn {
        browser: browser.clone(),
        profile: profile.clone(),
        window: closed_window(),
      };
      // The hidden browser runs when the host stops to wait.
      let port_file = profile.join(match browser.family {
        Family::Firefox => "WebDriverBiDiServer.json",
        Family::Chromium => "DevToolsActivePort",
      });
      let started = async {
        while !port_file.exists() {
          sleep(Duration::from_millis(5)).await;
        }
      };
      tokio::select! {
        biased;
        () = started => {}
        _ = sign_in.finish() => panic!("{} was too fast", browser.name()),
      }
      // A browser that still lives makes its folder again.
      sleep(DROP_LIMIT).await;
      assert!(!profile.exists(), "{}", browser.name());
    }
  }

  fn closed_window() -> Child {
    Command::new(if cfg!(windows) { "whoami" } else { "true" })
      .stdout(Stdio::null())
      .spawn()
      .unwrap()
  }

  /// Puts invented cookies into a new profile, closes the browser and reads them back.
  #[tokio::test]
  #[ignore = "starts the installed browsers without a window"]
  async fn the_cookies_of_a_closed_profile_are_read() {
    let expiry = 2_000_000_000;
    for browser in Browser::installed() {
      let folder = tempfile::tempdir().unwrap();
      let profile = browser.profile_folder(folder.path());
      browser.create_profile(&profile).await.unwrap();
      let mut window = closed_window();
      let mut control = browser.control(&profile, &mut window).await.unwrap();
      if browser.family == Family::Firefox {
        let start = json!({ "capabilities": {} });
        control.call("session.new", start).await.unwrap();
      }
      for name in ["SAPISID", "LOGIN_INFO"] {
        let (method, cookie) = match browser.family {
          Family::Firefox => (
            "storage.setCookie",
            json!({ "cookie": {
              "name": name, "value": { "type": "string", "value": "invented" },
              "domain": ".youtube.com", "path": "/", "secure": true, "expiry": expiry,
            } }),
          ),
          Family::Chromium => (
            "Storage.setCookies",
            json!({ "cookies": [{
              "name": name, "value": "invented", "domain": ".youtube.com",
              "path": "/", "secure": true, "expires": expiry,
            }] }),
          ),
        };
        control.call(method, cookie).await.unwrap();
      }
      let close = match browser.family {
        Family::Firefox => "browser.close",
        Family::Chromium => "Browser.close",
      };
      let _ = control.call(close, json!({})).await;
      stop(&mut window, false).await;

      let session = browser.read(&profile, &mut window).await.unwrap();
      stop(&mut window, false).await;
      assert!(session.is_signed_in(), "{}", browser.name());
      let agent = session.user_agent().unwrap();
      assert!(agent.starts_with("Mozilla/5.0") && !agent.contains("Headless"));
      remove_profile(&profile).await.unwrap();
    }
  }
}
