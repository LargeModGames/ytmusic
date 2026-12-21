//! The client identities that the server accepts.

/// The body and header fields that name one official client.
#[derive(Debug)]
pub(crate) struct ClientInfo {
  pub name: &'static str,
  /// The number of the `X-YouTube-Client-Name` header.
  pub number: u32,
  pub version: &'static str,
  pub user_agent: &'static str,
  /// Only the player call of an app names its device.
  pub device: Option<Device>,
}

#[derive(Debug)]
pub(crate) struct Device {
  pub make: &'static str,
  pub model: &'static str,
  pub os_name: &'static str,
  pub os_version: &'static str,
}

/// The web client of music.youtube.com. All catalog and account calls use it.
pub(crate) const WEB_REMIX: ClientInfo = ClientInfo {
  name: "WEB_REMIX",
  number: 67,
  version: "1.20261206.14.00",
  user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0",
  device: None,
};

/// The Android app. It is the only client that gets lyrics with times.
pub(crate) const ANDROID_MUSIC: ClientInfo = ClientInfo {
  name: "ANDROID_MUSIC",
  number: 21,
  version: "8.25.52",
  user_agent: "com.google.android.apps.youtube.music/8.25.52 (Linux; U; Android 14) gzip",
  device: None,
};

/// The iPhone app for video makers. It gets plain AAC files and works without a visitor id.
pub(crate) const IOS_PRODUCER: ClientInfo = ClientInfo {
  name: "IOS_PRODUCER",
  number: 92,
  version: "0.147.945",
  user_agent:
    "com.google.ios.youtubeproducer/0.147.945 (iPhone16,2; U; CPU iOS 18_3_2 like Mac OS X;)",
  device: Some(Device {
    make: "Apple",
    model: "iPhone16,2",
    os_name: "iPhone",
    os_version: "18.3.2.22D82",
  }),
};

/// The headset app. It gets plain AAC and Opus files, but the server stops some visitors
/// after about one minute of audio.
pub(crate) const VISIONOS: ClientInfo = ClientInfo {
  name: "VISIONOS",
  number: 101,
  version: "1.02",
  user_agent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15",
  device: Some(Device {
    make: "Apple",
    model: "RealityDevice17,1",
    os_name: "visionOS",
    os_version: "26.5.23O471",
  }),
};
