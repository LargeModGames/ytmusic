//! The client identities that the server accepts.

/// The body and header fields that name one official client.
#[derive(Debug)]
pub(crate) struct ClientInfo {
  pub name: &'static str,
  /// The number of the `X-YouTube-Client-Name` header.
  pub number: u32,
  pub version: &'static str,
  pub user_agent: &'static str,
}

/// The web client of music.youtube.com. All catalog and account calls use it.
pub(crate) const WEB_REMIX: ClientInfo = ClientInfo {
  name: "WEB_REMIX",
  number: 67,
  version: "1.20261206.14.00",
  user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0",
};

/// The Android app. It is the only client that gets lyrics with times.
pub(crate) const ANDROID_MUSIC: ClientInfo = ClientInfo {
  name: "ANDROID_MUSIC",
  number: 21,
  version: "8.25.52",
  user_agent: "com.google.android.apps.youtube.music/8.25.52 (Linux; U; Android 14) gzip",
};
