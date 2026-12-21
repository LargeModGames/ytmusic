use std::time::Duration;

use serde_json::Value;

use super::page_type;
use crate::ids::{AlbumId, ChannelId};
use crate::json::Nav;
use crate::model::{AlbumRef, ArtistRef};

/// Reads "2 hr 42 min", the form of a podcast episode.
fn spoken_length(text: &str) -> Option<Duration> {
  let mut seconds = 0u64;
  for pair in text.split_whitespace().collect::<Vec<_>>().chunks(2) {
    let [number, unit] = pair else {
      return None;
    };
    let unit = match *unit {
      "hr" => 3600,
      "min" => 60,
      "sec" => 1,
      _ => return None,
    };
    seconds += u64::from(number.parse::<u32>().ok()?) * unit;
  }
  (seconds > 0).then_some(Duration::from_secs(seconds))
}

/// Reads `m:ss`, `h:mm:ss` or "2 hr 42 min".
pub(crate) fn clock(text: &str) -> Option<Duration> {
  let parts: Vec<&str> = text.trim().split(':').collect();
  if !(2..=3).contains(&parts.len()) {
    return spoken_length(text);
  }
  let mut seconds = 0u64;
  for part in parts {
    if part.is_empty() || part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
      return None;
    }
    seconds = seconds * 60 + part.parse::<u64>().ok()?;
  }
  Some(Duration::from_secs(seconds))
}

/// Reads the first whole number of a text, for example "1,234 songs".
pub(crate) fn count(text: &str) -> Option<u32> {
  let digits: String = text
    .trim_start()
    .chars()
    .take_while(|c| c.is_ascii_digit() || matches!(c, ',' | '.' | '\u{a0}'))
    .filter(char::is_ascii_digit)
    .collect();
  digits.parse().ok()
}

fn is_year(text: &str) -> bool {
  text.len() == 4 && text.bytes().all(|b| b.is_ascii_digit())
}

/// The first group of a mixed row names its type. The client always asks for English texts.
fn is_type_label(text: &str) -> bool {
  matches!(
    text,
    "Song"
      | "Video"
      | "Album"
      | "Single"
      | "EP"
      | "Audiobook"
      | "Artist"
      | "Playlist"
      | "Auto playlist"
      | "Chart"
      | "Podcast"
      | "Episode"
      | "Profile"
      | "Station"
      | "Mix"
  )
}

fn is_statistic(text: &str) -> bool {
  let starts_with_digit = text.starts_with(|c: char| c.is_ascii_digit()) || text.starts_with("No ");
  if text.ends_with(" like") || text.ends_with(" likes") {
    return starts_with_digit;
  }
  starts_with_digit
    && [
      "view",
      "watching",
      "play",
      "song",
      "track",
      "episode",
      "subscriber",
      "audience",
      "listener",
      "minute",
      "hour",
      "second",
      "item",
    ]
    .iter()
    .any(|word| text.contains(word))
}

/// The facts of a subtitle such as "Song • Eagles • Hotel California • 6:31".
#[derive(Debug, Default)]
pub(crate) struct Details {
  pub label: Option<String>,
  pub artists: Vec<ArtistRef>,
  pub album: Option<AlbumRef>,
  pub duration: Option<Duration>,
  pub year: Option<String>,
  /// Counts such as "1.2B plays" or "57 songs", in the order of the server.
  pub statistics: Vec<String>,
}

impl Details {
  /// The number of entries in a list, for example "57 songs".
  pub(crate) fn track_count(&self) -> Option<u32> {
    let is_track_count = |s: &&String| {
      ["song", "track", "episode", "item"]
        .iter()
        .any(|word| s.contains(word))
    };
    count(self.statistics.iter().find(is_track_count)?)
  }
}

fn artist_refs(group: &[&Value]) -> Vec<ArtistRef> {
  group
    .iter()
    .filter_map(|run| {
      let name = run.str_at("text")?.trim();
      let endpoint = run.at("navigationEndpoint");
      let separator = endpoint.is_none() && matches!(name, "" | "," | "&" | "and");
      (!separator).then(|| ArtistRef {
        name: name.to_owned(),
        id: endpoint
          .and_then(|e| e.str_at("browseEndpoint.browseId"))
          .and_then(|id| ChannelId::new(id).ok()),
      })
    })
    .collect()
}

/// Sorts the runs of a subtitle into facts by their links, and by their form when a run has no link.
pub(crate) fn details(runs: &[Value]) -> Details {
  let mut facts = Details::default();
  let groups = runs.split(|run| {
    run
      .str_at("text")
      .is_some_and(|text| matches!(text.trim(), "•" | "·"))
  });
  for (index, group) in groups.enumerate() {
    let group: Vec<&Value> = group.iter().collect();
    let text: String = group.iter().filter_map(|run| run.str_at("text")).collect();
    let text = text.trim();
    let release = text.strip_prefix("Upcoming ").unwrap_or(text);
    let link = group
      .iter()
      .filter_map(|run| page_type(run.at("navigationEndpoint")?))
      .next();
    match link {
      Some("ALBUM" | "AUDIOBOOK" | "LIBRARY_ALBUM" | "PRIVATELY_OWNED_RELEASE_DETAIL_PAGE") => {
        let id = group
          .iter()
          .find_map(|run| run.str_at("navigationEndpoint.browseEndpoint.browseId"));
        facts.album = Some(AlbumRef {
          title: text.to_owned(),
          id: id.and_then(|id| AlbumId::new(id).ok()),
        });
      }
      Some(_) => {
        // A plain text before the linked name is the date of an episode.
        facts.artists.retain(|artist| artist.id.is_some());
        facts.artists.extend(artist_refs(&group));
      }
      None if text.is_empty() => {}
      None if index == 0 && is_type_label(release) => facts.label = Some(release.to_owned()),
      None if clock(text).is_some() => facts.duration = clock(text),
      None if is_year(text) => facts.year = Some(text.to_owned()),
      None if is_statistic(text) => facts.statistics.push(text.to_owned()),
      None if facts.artists.is_empty() => facts.artists = artist_refs(&group),
      None if facts.album.is_none() => {
        facts.album = Some(AlbumRef {
          title: text.to_owned(),
          id: None,
        });
      }
      None => {}
    }
  }
  facts
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  fn link(text: &str, id: &str, kind: &str) -> Value {
    json!({"text": text, "navigationEndpoint": {"browseEndpoint": {"browseId": id,
      "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": kind}}}}})
  }

  #[test]
  fn clocks_and_counts_are_read() {
    assert_eq!(clock("4:51"), Some(Duration::from_secs(291)));
    assert_eq!(clock("1:02:03"), Some(Duration::from_secs(3723)));
    assert_eq!(clock("2 hr 42 min"), Some(Duration::from_secs(9720)));
    assert_eq!(clock("5 min 56 sec"), Some(Duration::from_secs(356)));
    for bad in [
      "451",
      "4:5x",
      ":30",
      "1:2:3:4",
      "",
      "5 min 56",
      "53 minutes",
    ] {
      assert_eq!(clock(bad), None, "{bad:?}");
    }
    assert_eq!(count("1,234 songs"), Some(1234));
    assert_eq!(count("many songs"), None);
  }

  #[test]
  fn a_linked_subtitle_gives_every_fact() {
    let facts = details(&[
      json!({"text": "Song"}),
      json!({"text": " • "}),
      link("Queen", "UCaaa", "MUSIC_PAGE_TYPE_ARTIST"),
      json!({"text": " & "}),
      json!({"text": "David Bowie"}),
      json!({"text": " • "}),
      link("Hot Space", "MPREb_b", "MUSIC_PAGE_TYPE_ALBUM"),
      json!({"text": " • "}),
      json!({"text": "4:09"}),
    ]);
    assert_eq!(facts.label.as_deref(), Some("Song"));
    let names: Vec<_> = facts.artists.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Queen", "David Bowie"]);
    assert_eq!(facts.artists[1].id, None);
    assert_eq!(facts.album.unwrap().title, "Hot Space");
    assert_eq!(facts.duration, Some(Duration::from_secs(249)));
  }

  #[test]
  fn the_like_count_of_a_video_is_not_an_album() {
    let runs = ["Queen", " • ", "1.8B views", " • ", "19M likes"];
    let facts = details(&runs.map(|text| json!({ "text": text })));
    assert_eq!(facts.statistics, ["1.8B views", "19M likes"]);
    assert_eq!(facts.album, None);
  }

  #[test]
  fn an_album_with_the_word_like_is_not_a_like_count() {
    for title in ["No Place like Home", "10 Songs I like Most"] {
      let facts = details(&["Ann", " • ", title].map(|text| json!({ "text": text })));
      assert_eq!(facts.album.unwrap().title, title);
    }
  }

  #[test]
  fn an_episode_count_is_not_an_artist() {
    let facts = details(&[
      json!({"text": "Auto playlist"}),
      json!({"text": " • "}),
      json!({"text": "1,007 episodes"}),
    ]);
    assert_eq!(facts.track_count(), Some(1007));
    assert!(facts.artists.is_empty());
  }

  #[test]
  fn a_chart_and_an_upcoming_release_are_labels_and_no_artists() {
    let chart = details(&[
      json!({"text": "Chart"}),
      json!({"text": " • "}),
      link("Charts", "UCaaa", "MUSIC_PAGE_TYPE_USER_CHANNEL"),
    ]);
    assert_eq!(chart.artists.len(), 1);
    assert_eq!(chart.artists[0].name, "Charts");
    let release = details(&[json!({"text": "Upcoming Single"})]);
    assert_eq!(release.label.as_deref(), Some("Single"));
    assert!(release.artists.is_empty());
  }

  #[test]
  fn an_artist_with_the_name_of_a_label_is_kept_after_the_first_group() {
    let facts = details(&[
      json!({"text": "Album"}),
      json!({"text": " • "}),
      json!({"text": "EP"}),
      json!({"text": " • "}),
      json!({"text": "1999"}),
    ]);
    assert_eq!(facts.artists[0].name, "EP");
    assert_eq!(facts.year.as_deref(), Some("1999"));
  }

  #[test]
  fn the_date_of_an_episode_is_not_an_artist() {
    for show in [
      link(
        "Show",
        "MPSPPLshow",
        "MUSIC_PAGE_TYPE_PODCAST_SHOW_DETAIL_PAGE",
      ),
      link("Show", "UCshow", "MUSIC_PAGE_TYPE_USER_CHANNEL"),
    ] {
      let facts = details(&[
        json!({"text": "Episode"}),
        json!({"text": " • "}),
        json!({"text": "2d ago"}),
        json!({"text": " • "}),
        show,
      ]);
      let names: Vec<_> = facts.artists.iter().map(|a| a.name.as_str()).collect();
      assert_eq!(names, ["Show"]);
      assert_eq!(facts.album, None);
    }
  }

  #[test]
  fn the_viewers_of_a_live_stream_are_not_an_album() {
    let facts = details(&[
      link("Channel", "UCa", "MUSIC_PAGE_TYPE_USER_CHANNEL"),
      json!({"text": " • "}),
      json!({"text": "38 watching"}),
    ]);
    assert_eq!(facts.statistics, ["38 watching"]);
    assert_eq!(facts.album, None);
  }

  #[test]
  fn a_chart_names_its_author() {
    let facts = details(&[
      json!({"text": "Chart"}),
      json!({"text": " • "}),
      json!({"text": "Editors"}),
    ]);
    assert_eq!(facts.artists[0].name, "Editors");
  }
}
