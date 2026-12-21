# Changelog

All notable changes of this crate are in this file. The versions follow [Semantic Versioning](https://semver.org/).

## Unreleased

The first version.

### Added

- Search: songs, videos, albums, artists, playlists, podcasts, episodes and profiles, a search over all kinds, a search in the library, and suggestions.
- Pages: home with its filters, explore, new releases, charts, moods and genres, albums, artists and channels, playlists, and podcast shows.
- Queues: radios from a song or a playlist, their variants, related music, and full rows for a list of ids.
- Lyrics, with times when the service has them.
- Playback: the open audio and video files of a track, and a reader that gets a new address when the old one stops.
- Sign-in: sessions from cookies, and a desktop sign-in through an installed browser (`browser-login`).
- Library: playlists, songs, albums, artists, podcasts, uploads and the listening history.
- Changes: ratings, saved playlists and albums, subscriptions, playlist edits, and the removal of history rows and uploads.
- Accounts: the active account, its channels, and play reports.
- Links: read and write music.youtube.com, youtube.com and youtu.be addresses.
- A request pace for each client, and errors that tell a host when to wait and when to ask for a new sign-in.
