//! An async client for YouTube Music.
//!
//! The client uses the same private web API as music.youtube.com. Search, pages,
//! radio, lyrics and audio streams work without an account. A [`auth::Session`]
//! adds the library, playlists, likes, history and uploads of one account.
//!
//! This project is unofficial and not affiliated with Google or YouTube. The API has no
//! contract and can change at any time: a method then returns [`Error::Shape`].
//!
//! # Quick start
//!
//! The crate needs a tokio runtime with the time and I/O drivers.
//!
//! ```no_run
//! use ytmusic::model::Item;
//! use ytmusic::{SearchFilter, YtMusic};
//!
//! #[tokio::main]
//! async fn main() -> ytmusic::Result<()> {
//!   let client = YtMusic::new()?;
//!   let page = client.search("feeling good", SearchFilter::Songs).await?;
//!   for item in page.items {
//!     if let Item::Track(track) = item {
//!       println!("{}", track.title);
//!     }
//!   }
//!   Ok(())
//! }
//! ```
//!
//! Make one [`YtMusic`] and clone it. The clones share the connections, the session and the
//! request pace. A long list comes in pages: a method such as [`YtMusic::playlist`] gives the
//! first one, and [`YtMusic::playlist_next`] loads the page after a
//! [`Continuation`](model::Continuation).
//!
//! # Sign-in
//!
//! A session is the set of cookies of a YouTube Music web page that is signed in. There are
//! two ways to get one:
//!
//! - On a desktop, turn on the feature `browser-login` and use `auth::browser`. It opens an
//!   installed browser with an empty profile of its own, and the user signs in there. The
//!   normal profile of the user is not read.
//! - In an app with a web view, open music.youtube.com there. When the user is signed in, give
//!   the cookies of the web view to [`Session::from_cookies`](auth::Session::from_cookies).
//!
//! ```no_run
//! # #[cfg(feature = "browser-login")]
//! # async fn sign_in(client: ytmusic::YtMusic, folder: &std::path::Path) -> ytmusic::Result<()> {
//! use ytmusic::auth::browser::Browser;
//!
//! if let Some(browser) = Browser::installed().first() {
//!   let mut window = browser.sign_in(folder).await?;
//!   window.wait().await;
//!   client.set_session(Some(window.finish().await?));
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Store the session
//!
//! The crate does not store a session. The host does this, because the serialized form holds
//! live credentials: put it in the key store of the system, or in a file that only the user
//! can read. Never write it to a log.
//!
//! The server replaces some cookies from time to time, and an old copy then stops. Store the
//! session again after each change:
//!
//! ```no_run
//! # fn store(text: Vec<u8>) {}
//! # async fn keep(client: ytmusic::YtMusic) -> serde_json::Result<()> {
//! let mut changes = client.session_changes();
//! while changes.changed().await.is_ok() {
//!   match client.session() {
//!     Some(session) => store(serde_json::to_vec(&session)?),
//!     None => store(Vec::new()),
//!   }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! At the next start, read the session, check [`Session::is_supported`](auth::Session::is_supported)
//! and give it to [`Builder::session`]. For a guest, store [`YtMusic::visitor_id`] in the same way:
//! a new id also wakes `session_changes`.
//!
//! # Errors
//!
//! | Check | What to do |
//! |---|---|
//! | [`Error::needs_sign_in`] | Ask the user to sign in. A new try does not help. |
//! | [`Error::is_transient`] | Wait and read again. [`Error::RateLimited`] can name the time. |
//! | [`Error::NotFound`], [`Error::Unplayable`] | Skip the item and tell the user. For [`UnplayableReason::FileChanged`], call [`YtMusic::playback`] again. |
//! | [`Error::Rejected`] | The server did not apply the change. Read the state again. |
//! | [`Error::Login`] | The sign-in did not end, or a stored value is damaged. Show the text. |
//! | [`Error::Shape`] | The service changed. Look for a new version of this crate. |
//!
//! The client tries a failed read two more times, and a stream lookup one more time for each
//! app that it speaks for. It sends a change only once, because a second one can apply it
//! twice. No error text holds an address, a cookie or a token.
//!
//! # Rate limits
//!
//! The server blocks a client that is too fast, so each [`YtMusic`] has a request pace. A call
//! above the pace waits. Catalog and account calls can start 12 at once, and then three each
//! second. Stream lookups can start 30 at once, and then one each 13.3 seconds. After a block,
//! the calls give [`Error::RateLimited`] at once until the block ends. Calls with an account,
//! calls without one and stream lookups have a block of their own.
//!
//! # Playback
//!
//! [`YtMusic::playback`] asks for the files of a track, and [`YtMusic::stream`] reads one of
//! them by byte ranges. The crate does not decode audio. Playback never sends the session.
//!
//! ```no_run
//! # async fn play(client: ytmusic::YtMusic) -> Result<(), Box<dyn std::error::Error>> {
//! let id = "lYBUbBu4W08".parse()?;
//! let playback = client.playback(&id).await?;
//! let format = playback.best_aac(None).ok_or("the track has no AAC file")?;
//! let reader = client.stream(&id, format);
//! let start = reader.read_all(0..64 * 1024).await?;
//! # Ok(())
//! # }
//! ```
//!
//! Only files with an open address work. There is no support for DRM, for ciphered addresses,
//! for the formats of Premium, or for the audio of private uploads.
//!
//! # Feature flags
//!
//! | Feature | Default | Effect |
//! |---|---|---|
//! | `rustls-tls` | yes | TLS with rustls and the certificates of the system |
//! | `rustls-tls-webpki-roots` | no | TLS with rustls and built-in certificates |
//! | `native-tls` | no | TLS with the library of the system |
//! | `browser-login` | no | The desktop sign-in in `auth::browser` |
//!
//! One TLS feature is necessary. On Android and iOS turn on `rustls-tls-webpki-roots`, because
//! `rustls-tls` finds no certificates there.

#![warn(missing_docs)]

mod api;
pub mod auth;
mod client;
mod clients;
mod error;
mod ids;
mod json;
mod link;
pub mod model;
mod pace;
mod parse;
pub mod playback;
#[cfg(test)]
mod testing;
mod transport;

/// Compiles the example of the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;

pub use api::*;
pub use client::{Builder, YtMusic};
pub use error::{Error, NetworkError, Result, UnplayableReason};
pub use ids::{AlbumId, ChannelId, PlaylistId, SetVideoId, VideoId};
pub use link::Link;
