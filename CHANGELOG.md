# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [v0.1.1] 2026-12-22

### Fixed

- **Podcast episodes** now appear in listening history with their removal tokens. Episode browse links open as playable items, and unavailable episodes stay marked unavailable. Filtered searches skip unrelated kinds of tracks.
- **Track lookups** keep the order and duplicates you requested even when the server skips or reorders rows.

### Performance

- **Playlist pages download less data.** The first page and its continuations request the fields needed for tracks, availability, ratings and edits, skipping repeated menu artwork and tracking data.

## [v0.1.0] 2026-12-22

### Added

- **Search**: songs, videos, albums, artists, playlists, podcasts, episodes and profiles, all kinds together, or only the library of the account. Suggestions for a text are there too.
- **Catalog pages**: home with its filters, explore, new releases, charts, moods and genres, albums, artists, channels, playlists and podcast shows.
- **Radio and queues**: an endless radio from a song or a playlist with its variants, related music, and the full rows for a list of ids.
- **Lyrics**: the text of a song, with times when the service has them.
- **Audio streams without an account**: the open audio and video files of a track, and a reader for byte ranges that gets a new address when the old one stops.
- **Sign-in**: a session from the cookies of a web view, or a desktop sign-in through an installed browser with the feature `browser-login`.
- **The library of an account**: playlists, songs, albums, artists, podcasts, uploads and the listening history.
- **Changes to the library**: like songs, save playlists and albums, subscribe to artists, edit playlists, and remove history rows and uploads.
- **Accounts and channels**: the active account, its channels, and play reports for the listening history.
- **Links**: read and write addresses of music.youtube.com, youtube.com and youtu.be.
- **A request pace that keeps clients below the known limits**: each client sends its calls slowly and stops for a time after a block. The errors tell a host when to wait and when to ask for a new sign-in.
