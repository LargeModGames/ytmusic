//! The API calls, one file for each area of the service.

mod account;
mod album;
mod artist;
mod explore;
mod history;
mod library;
mod lyrics;
mod playlist;
mod rating;
mod search;
mod uploads;
mod watch;

pub use account::{Account, AccountChoice};
pub use album::AlbumPage;
pub use artist::{ArtistPage, ArtistSection, ArtistShelf};
pub use explore::{BrowsePage, Charts, Country, Home, MoodGroup};
pub use history::HistoryGroup;
pub use library::SortOrder;
pub use lyrics::{LyricLine, Lyrics};
pub use playlist::{AddedEntry, Duplicates, PlaylistEdit, PlaylistPage};
pub use search::{SearchFilter, SearchOverview, Suggestion};
pub use watch::{RadioChip, WatchQueue, WatchTarget};
