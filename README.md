# ytmusic

An async Rust client for YouTube Music. It is unofficial and not affiliated with Google or YouTube.

The client uses the same private web API as music.youtube.com:

- Without an account: search, suggestions, home, explore, charts, moods, albums, artists, playlists, podcasts, radio queues, lyrics with times, and audio streams.
- With a sign-in: the library, playlist edits, likes, subscriptions, the listening history, uploads, and the channels of the account.

The answers are typed structs. The crate does not decode or play audio.

## Install

```sh
cargo add ytmusic
cargo add tokio --features macros,rt-multi-thread
```

The crate needs Rust 1.95 or later and a tokio runtime.

## Example

```rust,no_run
use ytmusic::model::Item;
use ytmusic::{SearchFilter, YtMusic};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
  let client = YtMusic::new()?;
  let page = client.search("feeling good", SearchFilter::Songs).await?;
  let Some(Item::Track(track)) = page.items.first() else {
    return Err("no song was found".into());
  };
  println!("{}", track.title);

  let id = track.video_id.as_ref().ok_or("the song has no id")?;
  let playback = client.playback(id).await?;
  let format = playback.best_aac(None).ok_or("the song has no AAC file")?;
  let bytes = client.stream(id, format).read_all(0..64 * 1024).await?;
  println!("{} bytes of {}", bytes.len(), format.mime_type);
  Ok(())
}
```

More programs are in [`examples`](examples):

| Example | What it shows |
|---|---|
| `search` | Songs for a text |
| `radio` | An endless queue from one song |
| `stream_info` | The audio files of a track and the time to the first bytes |
| `sign_in` | The desktop sign-in. It writes a session file. |
| `library` | The account, playlists and songs of that session file |

## Features

| Feature | Default | Effect |
|---|---|---|
| `rustls-tls` | yes | TLS with rustls and the certificates of the system |
| `rustls-tls-webpki-roots` | no | TLS with rustls and built-in certificates |
| `native-tls` | no | TLS with the library of the system |
| `browser-login` | no | The desktop sign-in through an installed browser |

One TLS feature is necessary. On Android and iOS turn on `rustls-tls-webpki-roots`, because `rustls-tls` finds no certificates there.

## Sign-in

A session is the set of cookies of a YouTube Music web page that is signed in.

- Desktop: the feature `browser-login` opens Firefox or a Chromium browser with an empty profile of its own. The user signs in there. The crate takes the cookies of that profile and removes the profile. It does not read the normal profile of the user.
  End each sign-in with `finish` or `cancel`, because the profile can hold a live Google login. After a crash, `remove_leftover_profile` removes it.
- Mobile: open music.youtube.com in a web view and give its cookies to `Session::from_cookies`. Turn on the feature `rustls-tls-webpki-roots`.

Do not use the desktop sign-in on a computer that you share with people whom you do not trust. For some seconds the crate reads the cookies through a control port on 127.0.0.1. The port has no password, so a program of another local account can read them too.

A stored session gives access to the account. Keep it in the key store of the system or in a file that only the user can read. The server replaces some cookies from time to time, so store the session again when `YtMusic::session_changes` tells you to.

## Limits

- There is no support for DRM content, for the formats of YouTube Premium, for the audio of private uploads, for live streams, or for the download of videos.
- Playback never uses the sign-in. Tracks with an age limit and tracks for paying members do not play, also with an account.
- The crate does not solve ciphers, tokens or captchas. A track without an open address gives an error.
- The API has no contract. A change of the service can break a method, and the method then returns `Error::Shape`.
- The server limits the number of calls. The client therefore sends them at a slow pace, and it stops for a time after a block. It permits approximately 300 stream lookups an hour, with or without an account.
- All texts are requested in English.

## Terms of service

The terms of service of YouTube restrict automated access and the download of content. Read them before you use this crate. You are responsible for your use of it, and the service can restrict an account that uses an unofficial client.

## Licence

You can use this crate under the [MIT licence](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option.
