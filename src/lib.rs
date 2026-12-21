//! An async client for YouTube Music.
//!
//! The client uses the same private web API as music.youtube.com. Search, pages,
//! radio, lyrics and audio streams work without an account. A [`auth::Session`]
//! adds the library, playlists, likes, history and uploads of one account.
//!
//! This project is not affiliated with Google. The API has no contract and can
//! change at any time: a method then returns [`Error::Shape`].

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

pub use api::*;
pub use client::{Builder, YtMusic};
pub use error::{Error, Result};
pub use ids::{AlbumId, ChannelId, PlaylistId, SetVideoId, VideoId};
pub use link::Link;
