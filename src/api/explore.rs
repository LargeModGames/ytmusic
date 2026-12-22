use serde_json::{Value, json};

use crate::json::Nav;
use crate::model::{BrowseTarget, Category, Continuation, Item, Page, Shelf};
use crate::parse::{
  appended_rows, browse_target, continuation, header_sections, items, section_list, shelf,
};
use crate::transport::{Access, Call};
use crate::{Error, Result, YtMusic};

/// A long list needs one call for each 100 rows.
const MOST_PAGES: usize = 20;

/// The home feed.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Home {
  /// The rows of the feed. Load the next ones with [`YtMusic::home_next`].
  pub shelves: Page<Shelf>,
  /// The filters above the feed, for example "Workout". Open one with [`YtMusic::home_for`].
  pub chips: Vec<Category>,
}

/// The moods or genres under one title.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct MoodGroup {
  /// The title, for example "Genres".
  pub title: String,
  /// The buttons. Open one with [`YtMusic::browse`].
  pub moods: Vec<Category>,
}

/// A page of shelves behind a mood or a "more" button.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct BrowsePage {
  /// The title. Some pages have none.
  pub title: Option<String>,
  /// The rows of the page. Load the next ones with [`YtMusic::browse_next`].
  pub shelves: Page<Shelf>,
}

/// A country with charts of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Country {
  /// The two-letter code. `ZZ` is the global chart.
  pub code: String,
  /// True for the country of these charts.
  pub selected: bool,
}

/// The charts of one country.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Charts {
  /// The charts, for example the top songs and the top artists.
  pub shelves: Vec<Shelf>,
  /// The countries that [`YtMusic::charts`] accepts.
  pub countries: Vec<Country>,
}

/// The error for a page without the part that a parser needs. The server answers 200
/// for a missing or private page, and sends a tab without content for an expired target.
pub(super) fn no_content(page: &Value, part: &'static str) -> Error {
  let tab = page.at("contents.singleColumnBrowseResultsRenderer.tabs.0.tabRenderer");
  if page.get("contents").is_none() || tab.is_some_and(|tab| tab.get("content").is_none()) {
    Error::NotFound
  } else {
    Error::Shape(part)
  }
}

fn page_sections(page: &Value) -> Result<&Value> {
  section_list(page).ok_or_else(|| no_content(page, "a page without sections"))
}

fn untitled(rows: &[Value]) -> Option<Shelf> {
  let items = items(rows);
  (!items.is_empty()).then(|| Shelf {
    items,
    ..Shelf::default()
  })
}

/// Reads the shelves of a section list. A page with one list continues inside that list.
fn shelves(list: &Value) -> Page<Shelf> {
  let sections = list.list_at("contents");
  let single = match sections {
    [only] => [
      "gridRenderer",
      "musicPlaylistShelfRenderer",
      "musicShelfRenderer",
    ]
    .iter()
    .find_map(|name| only.get(name)),
    _ => None,
  };
  Page {
    items: sections
      .iter()
      .filter_map(|section| match section.get("musicPlaylistShelfRenderer") {
        Some(songs) => untitled(songs.list_at("contents")),
        None => shelf(section),
      })
      .collect(),
    next: match single {
      Some(only) => continuation(only, only.list_at("contents")),
      None => continuation(list, sections),
    },
  }
}

/// Reads the shelves of a first page. An empty one without a next page is an error.
fn first_shelves(page: &Value) -> Result<Page<Shelf>> {
  let shelves = shelves(page_sections(page)?);
  if shelves.items.is_empty() && shelves.next.is_none() {
    return Err(Error::Shape("a page without known shelves"));
  }
  Ok(shelves)
}

fn next_shelves(answer: &Value) -> Result<Page<Shelf>> {
  if let Some(list) = answer.at("continuationContents.sectionListContinuation") {
    return Ok(shelves(list));
  }
  let (list, rows) = if let Some(grid) = answer.at("continuationContents.gridContinuation") {
    (grid, grid.list_at("items"))
  } else if let Some(shelf) = answer.at("continuationContents.musicShelfContinuation") {
    (shelf, shelf.list_at("contents"))
  } else {
    let rows = appended_rows(answer);
    if rows.is_empty() {
      return Err(Error::Shape("a next page without rows"));
    }
    (answer, rows)
  };
  Ok(Page {
    items: untitled(rows).into_iter().collect(),
    next: continuation(list, rows),
  })
}

fn chip(entry: &Value) -> Option<Category> {
  let chip = entry.get("chipCloudChipRenderer")?;
  let endpoint = chip.get("navigationEndpoint")?;
  Some(Category {
    title: chip.text_at("text")?,
    // The chips of an account can wrap the target in a list of commands.
    target: browse_target(endpoint).or_else(|| {
      endpoint
        .list_at("commandExecutorCommand.commands")
        .iter()
        .find_map(browse_target)
    })?,
    color: None,
  })
}

fn home_page(page: &Value) -> Result<Home> {
  let list = page_sections(page)?;
  Ok(Home {
    shelves: first_shelves(page)?,
    chips: list
      .list_at("header.chipCloudRenderer.chips")
      .iter()
      .filter_map(chip)
      .collect(),
  })
}

fn mood(entry: &Value) -> Option<Category> {
  let button = entry.get("musicNavigationButtonRenderer")?;
  Some(Category {
    title: button.text_at("buttonText")?,
    target: browse_target(button.get("clickCommand")?)?,
    color: button
      .at("solid.leftStripeColor")
      .and_then(Value::as_u64)
      .and_then(|color| u32::try_from(color).ok()),
  })
}

fn chart_country(mutation: &Value) -> Option<Country> {
  let choice = mutation.at("payload.musicFormBooleanChoice")?;
  Some(Country {
    code: choice.str_at("opaqueToken")?.to_owned(),
    selected: choice.get("selected").and_then(Value::as_bool) == Some(true),
  })
}

impl YtMusic {
  /// The home feed. It is personal with a session.
  pub async fn home(&self) -> Result<Home> {
    home_page(&read_page(self, "FEmusic_home", None).await?)
  }

  /// The home feed behind one of its chips.
  pub async fn home_for(&self, chip: &BrowseTarget) -> Result<Home> {
    home_page(&read_page(self, &chip.browse_id, chip.params.as_deref()).await?)
  }

  /// The next rows of the home feed.
  pub async fn home_next(&self, next: &Continuation) -> Result<Page<Shelf>> {
    self.browse_next(next).await
  }

  /// New releases, trends and new music videos.
  pub async fn explore(&self) -> Result<Vec<Shelf>> {
    let page = read_page(self, "FEmusic_explore", None).await?;
    Ok(first_shelves(&page)?.items)
  }

  /// New albums, singles and music videos.
  pub async fn new_releases(&self) -> Result<Vec<Shelf>> {
    let page = read_page(self, "FEmusic_new_releases", None).await?;
    Ok(first_shelves(&page)?.items)
  }

  /// The charts of a country, or of the region of this client.
  pub async fn charts(&self, country: Option<&str>) -> Result<Charts> {
    let mut body = json!({ "browseId": "FEmusic_charts" });
    // The charts ignore the region of the request context.
    if let Some(code) = country.or(self.inner.region.as_deref()) {
      body["formData"] = json!({ "selectedValues": [code.to_uppercase()] });
    }
    let page = self.send(Call::read("browse", body)).await?;
    Ok(Charts {
      shelves: first_shelves(&page)?.items,
      countries: page
        .list_at("frameworkUpdates.entityBatchUpdate.mutations")
        .iter()
        .filter_map(chart_country)
        .collect(),
    })
  }

  /// The moods and genres. Open one with [`YtMusic::browse`].
  pub async fn moods(&self) -> Result<Vec<MoodGroup>> {
    let page = read_page(self, "FEmusic_moods_and_genres", None).await?;
    let groups: Vec<MoodGroup> = page_sections(&page)?
      .list_at("contents")
      .iter()
      .filter_map(|section| {
        let grid = section.get("gridRenderer")?;
        Some(MoodGroup {
          title: grid
            .text_at("header.gridHeaderRenderer.title")
            .unwrap_or_default(),
          moods: grid.list_at("items").iter().filter_map(mood).collect(),
        })
      })
      .filter(|group| !group.moods.is_empty())
      .collect();
    if groups.is_empty() {
      return Err(Error::Shape("a page without moods"));
    }
    Ok(groups)
  }

  /// Opens a mood, or the page behind the "more" button of a shelf.
  pub async fn browse(&self, target: &BrowseTarget) -> Result<BrowsePage> {
    let page = read_page(self, &target.browse_id, target.params.as_deref()).await?;
    Ok(BrowsePage {
      title: page
        .text_at("header.musicHeaderRenderer.title")
        .or_else(|| {
          header_sections(&page)
            .iter()
            .find_map(|section| section.text_at("musicResponsiveHeaderRenderer.title"))
        }),
      shelves: first_shelves(&page)?,
    })
  }

  /// Loads the next shelves. The rest of a long list is a shelf without a title.
  pub async fn browse_next(&self, next: &Continuation) -> Result<Page<Shelf>> {
    let answer = self
      .send_continuation("browse", next.as_str(), Access::Optional)
      .await?;
    next_shelves(&answer)
  }
}

async fn read_page(client: &YtMusic, browse_id: &str, params: Option<&str>) -> Result<Value> {
  let mut body = json!({ "browseId": browse_id });
  if let Some(params) = params {
    body["params"] = json!(params);
  }
  client.send(Call::read("browse", body)).await
}

/// Reads every item of a list that has an end.
pub(super) async fn all_items(client: &YtMusic, target: &BrowseTarget) -> Result<Vec<Item>> {
  let mut page = client.browse(target).await?.shelves;
  let mut found = Vec::new();
  let mut pages = 1;
  loop {
    found.extend(page.items.into_iter().flat_map(|shelf| shelf.items));
    match page.next {
      Some(next) if pages < MOST_PAGES => page = client.browse_next(&next).await?,
      _ => return Ok(found),
    }
    pages += 1;
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::model::TrackKind;
  use crate::testing::{Mock, Reply, fixture};

  const SECTIONS: &str =
    "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer";

  async fn mock(names: &[&str]) -> Mock {
    Mock::start(names.iter().map(|name| Reply::json(&fixture(name)))).await
  }

  fn page_of(sections: Value) -> Value {
    json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
      { "tabRenderer": { "content": { "sectionListRenderer": { "contents": sections } } } }
    ] } } })
  }

  #[tokio::test]
  async fn the_home_feed_has_shelves_chips_and_a_next_page() {
    let mock = mock(&["home", "home_next"]).await;
    let client = mock.guest();
    let home = client.home().await.unwrap();
    // The third section asks for a taste profile and has no cards.
    assert_eq!(home.shelves.items.len(), 2);
    assert!(matches!(home.shelves.items[0].items[0], Item::Playlist(_)));
    let Item::Track(song) = &home.shelves.items[1].items[0] else {
      panic!("{home:?}");
    };
    assert_eq!(song.plays.as_deref(), Some("2.6B plays"));
    assert!(song.album.as_ref().unwrap().id.is_some());
    assert_eq!(home.chips.len(), 2);
    assert_eq!(home.chips[0].title, "Podcasts");
    assert_eq!(home.chips[0].target.browse_id, "FEmusic_home");
    assert!(home.chips[0].target.params.is_some());

    let next = home.shelves.next.unwrap();
    let more = client.home_next(&next).await.unwrap();
    assert!(!more.items.is_empty());
    assert!(more.next.is_some());

    let requests = mock.requests();
    assert!(requests[0].path.starts_with("/youtubei/v1/browse?"));
    assert_eq!(requests[0].json().str_at("browseId"), Some("FEmusic_home"));
    assert_eq!(requests[0].header("authorization"), None);
    assert_eq!(
      requests[1].json().str_at("continuation"),
      Some(next.as_str())
    );
    assert_eq!(requests[1].json().get("browseId"), None);
  }

  #[tokio::test]
  async fn the_home_feed_of_an_account_has_a_shelf_of_view_models() {
    let mock = mock(&["home_signed"]).await;
    let home = mock.signed_in().home().await.unwrap();
    assert_eq!(home.shelves.items.len(), 3);
    let shelf = &home.shelves.items[2];
    assert_eq!(shelf.title, "Text 38");
    assert_eq!(shelf.more.as_ref().unwrap().browse_id, "FEmusic_history");
    let [Item::Playlist(mix)] = shelf.items.as_slice() else {
      panic!("{shelf:?}");
    };
    assert_eq!(mix.title, "Text 37");
    assert!(mix.id.is_generated());
    assert_eq!(mix.thumbnails.len(), 2);
  }

  #[tokio::test]
  async fn a_chip_opens_the_home_feed_with_its_params() {
    let mock = mock(&["home"]).await;
    let chip = BrowseTarget::new("FEmusic_home", Some("a%3D%3D".to_owned()));
    mock.guest().home_for(&chip).await.unwrap();
    let body = mock.requests()[0].json();
    assert_eq!(body.str_at("browseId"), Some("FEmusic_home"));
    assert_eq!(body.str_at("params"), Some("a%3D%3D"));
  }

  #[test]
  fn a_chip_of_an_account_can_hide_its_target_in_a_command() {
    let target = json!({ "browseEndpoint": { "browseId": "FEmusic_home", "params": "a" } });
    let entry = json!({ "chipCloudChipRenderer": {
      "text": { "runs": [{ "text": "Library" }] },
      "navigationEndpoint": { "commandExecutorCommand": { "commands": [{ "other": {} }, target] } }
    } });
    let found = chip(&entry).unwrap();
    assert_eq!(found.target.params.as_deref(), Some("a"));
  }

  #[tokio::test]
  async fn explore_skips_the_button_rows() {
    let mock = mock(&["explore"]).await;
    let shelves = mock.guest().explore().await.unwrap();
    assert_eq!(shelves.len(), 1);
    assert!(matches!(shelves[0].items[0], Item::Album(_)));
    let more = shelves[0].more.as_ref().unwrap();
    assert_eq!(more.browse_id, "FEmusic_new_releases_albums");
  }

  #[tokio::test]
  async fn a_malformed_card_between_good_ones_is_skipped() {
    let mut page = fixture("explore");
    let cards = page
      .pointer_mut(&format!(
        "{SECTIONS}/contents/1/musicCarouselShelfRenderer/contents"
      ))
      .and_then(Value::as_array_mut)
      .unwrap();
    assert_eq!(cards.len(), 2);
    cards.insert(1, json!({ "musicTwoRowItemRenderer": { "title": 5 } }));
    cards.insert(1, json!({ "unknownRenderer": {} }));
    let mock = Mock::start([Reply::json(&page)]).await;
    let shelves = mock.guest().new_releases().await.unwrap();
    assert_eq!(shelves[0].items.len(), 2);
    assert_eq!(
      mock.requests()[0].json().str_at("browseId"),
      Some("FEmusic_new_releases")
    );
  }

  #[tokio::test]
  async fn the_charts_of_a_country_are_asked_with_a_form() {
    let mut page = fixture("charts");
    let choice = |code: &str, selected: bool| json!({ "payload": { "musicFormBooleanChoice": { "opaqueToken": code, "selected": selected } } });
    page["frameworkUpdates"] = json!({ "entityBatchUpdate": { "mutations": [
      { "payload": { "musicForm": {} } }, choice("US", true), choice("ZZ", false)
    ] } });
    let mock = Mock::with(move |_| Reply::json(&page)).await;
    let charts = mock.guest().charts(Some("us")).await.unwrap();
    assert_eq!(charts.shelves.len(), 2);
    let Item::Playlist(chart) = &charts.shelves[0].items[0] else {
      panic!("{charts:?}");
    };
    assert!(!chart.title.is_empty());
    assert!(matches!(charts.shelves[1].items[0], Item::Artist(_)));
    let codes: Vec<_> = charts.countries.iter().map(|c| c.code.as_str()).collect();
    assert_eq!(codes, ["US", "ZZ"]);
    assert!(charts.countries[0].selected && !charts.countries[1].selected);

    mock.guest().charts(None).await.unwrap();
    let german = YtMusic::builder().base_url(&mock.url).region("de").build();
    german.unwrap().charts(None).await.unwrap();
    let requests = mock.requests();
    let picked = |at: usize| {
      let body = requests[at].json();
      body.str_at("formData.selectedValues.0").map(str::to_owned)
    };
    assert_eq!(picked(0).as_deref(), Some("US"));
    assert_eq!(picked(1), None);
    assert_eq!(picked(2).as_deref(), Some("DE"));
  }

  #[tokio::test]
  async fn the_moods_come_in_groups_with_a_color() {
    let mut page = fixture("moods");
    let buttons = format!("{SECTIONS}/contents/0/gridRenderer/items");
    let buttons = page
      .pointer_mut(&buttons)
      .and_then(Value::as_array_mut)
      .unwrap();
    buttons[0]["musicNavigationButtonRenderer"]["solid"] =
      json!({ "leftStripeColor": 4288988671_u32 });
    buttons.insert(1, json!({ "musicNavigationButtonRenderer": {} }));
    let mock = Mock::start([Reply::json(&page)]).await;
    let groups = mock.guest().moods().await.unwrap();
    let titles: Vec<_> = groups.iter().map(|group| group.title.as_str()).collect();
    assert_eq!(titles, ["Moods & moments", "Genres"]);
    assert_eq!(groups[0].moods.len(), 2);
    assert_eq!(groups[0].moods[0].color, Some(4288988671));
    assert_eq!(groups[0].moods[1].color, None);
    let target = &groups[1].moods[0].target;
    assert_eq!(target.browse_id, "FEmusic_moods_and_genres_category");
    assert!(target.params.is_some());
  }

  #[tokio::test]
  async fn a_mood_opens_as_shelves_with_a_title() {
    let mock = mock(&["mood"]).await;
    let mood = BrowseTarget::new("FEmusic_moods_and_genres_category", Some("p".to_owned()));
    let page = mock.guest().browse(&mood).await.unwrap();
    assert!(page.title.is_some());
    assert_eq!(page.shelves.items.len(), 2);
    assert!(page.shelves.items[0].more.is_some());
    assert_eq!(page.shelves.next, None);
    assert_eq!(mock.requests()[0].json().str_at("params"), Some("p"));
  }

  #[tokio::test]
  async fn a_grid_is_one_shelf_that_continues() {
    let mock = mock(&["releases", "releases_next"]).await;
    let client = mock.guest();
    let target = BrowseTarget::new("MPADUCa", None);
    let page = client.browse(&target).await.unwrap();
    assert_eq!(page.shelves.items.len(), 1);
    assert_eq!(page.shelves.items[0].items.len(), 2);
    let next = client
      .browse_next(&page.shelves.next.unwrap())
      .await
      .unwrap();
    assert_eq!(next.items.len(), 1);
    assert!(matches!(next.items[0].items[0], Item::Album(_)));
    assert!(next.next.is_some());
  }

  #[tokio::test]
  async fn a_song_list_behind_a_more_button_is_one_shelf_that_continues() {
    let list = fixture("song_list");
    let rows = list
      .pointer(&format!(
        "{SECTIONS}/contents/0/musicPlaylistShelfRenderer/contents"
      ))
      .unwrap();
    let last = json!({ "onResponseReceivedActions": [
      { "appendContinuationItemsAction": { "continuationItems": [rows[0]] } }
    ] });
    let mock = Mock::start([Reply::json(&list), Reply::json(&last)]).await;
    let client = mock.guest();
    let target = BrowseTarget::new("VLOLAK5uy_a", None);
    let page = client.browse(&target).await.unwrap();
    assert_eq!(page.title.as_deref(), Some("Top songs"));
    assert_eq!(page.shelves.items[0].items.len(), 2);
    let next = client
      .browse_next(&page.shelves.next.unwrap())
      .await
      .unwrap();
    assert!(matches!(next.items[0].items[0], Item::Track(_)));
    assert_eq!(next.next, None);
  }

  #[tokio::test]
  async fn a_podcast_show_is_one_shelf_that_continues() {
    let mock = mock(&["show", "show_next"]).await;
    let client = mock.guest();
    let target = BrowseTarget::new("MPSPPLa", None);
    let page = client.browse(&target).await.unwrap();
    assert!(page.title.is_some());
    assert_eq!(page.shelves.items[0].items.len(), 2);
    let next = client
      .browse_next(&page.shelves.next.unwrap())
      .await
      .unwrap();
    let Item::Track(episode) = &next.items[0].items[0] else {
      panic!("{next:?}");
    };
    assert_eq!(episode.kind, TrackKind::Episode);
    assert!(next.next.is_some());
  }

  #[tokio::test]
  async fn a_next_page_of_an_unknown_form_is_an_error() {
    let answer = json!({ "continuationContents": { "otherContinuation": { "contents": [{}] } } });
    let mock = Mock::start([Reply::json(&answer)]).await;
    let next = Continuation::from_token("t");
    let result = mock.guest().browse_next(&next).await;
    assert!(matches!(result, Err(Error::Shape(_))), "{result:?}");
  }

  #[tokio::test]
  async fn a_missing_page_and_an_expired_target_are_not_found() {
    let missing = json!({ "microformat": {} });
    let expired = json!({ "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [
      { "tabRenderer": { "selected": true } }
    ] } } });
    let mock = Mock::start([Reply::json(&missing), Reply::json(&expired)]).await;
    let client = mock.guest();
    let target = BrowseTarget::new("UCa", None);
    for _ in 0..2 {
      let result = client.browse(&target).await;
      assert!(matches!(result, Err(Error::NotFound)), "{result:?}");
    }
  }

  #[tokio::test]
  async fn a_page_with_only_a_message_is_an_error_and_not_an_empty_list() {
    let page =
      page_of(json!([{ "itemSectionRenderer": { "contents": [{ "messageRenderer": {} }] } }]));
    let mock = Mock::with(move |_| Reply::json(&page)).await;
    let client = mock.guest();
    assert!(matches!(client.explore().await, Err(Error::Shape(_))));
    assert!(matches!(client.moods().await, Err(Error::Shape(_))));
    let next = Continuation::from_token("t");
    let result = client.browse_next(&next).await;
    assert!(matches!(result, Err(Error::Shape(_))), "{result:?}");
  }

  #[tokio::test]
  async fn the_end_of_a_feed_is_an_empty_page() {
    let end = json!({ "continuationContents": { "sectionListContinuation": {} } });
    let mock = Mock::start([Reply::json(&end)]).await;
    let next = Continuation::from_token("t");
    let page = mock.guest().home_next(&next).await.unwrap();
    assert_eq!(page, Page::default());
  }

  /// Keeps the calls to the live service apart.
  async fn pause() {
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn the_live_home_feed_continues_and_opens_a_chip() {
    let client = YtMusic::new().unwrap();
    pause().await;
    let home = client.home().await.unwrap();
    assert!(!home.shelves.items.is_empty());
    pause().await;
    let next = client.home_next(&home.shelves.next.unwrap()).await.unwrap();
    assert!(!next.items.is_empty());
    pause().await;
    let chip = client.home_for(&home.chips[0].target).await.unwrap();
    assert!(!chip.shelves.items.is_empty());
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn the_live_discovery_pages_have_shelves() {
    let client = YtMusic::new().unwrap();
    pause().await;
    assert!(!client.explore().await.unwrap().is_empty());
    pause().await;
    assert!(!client.new_releases().await.unwrap().is_empty());
    pause().await;
    let charts = client.charts(Some("US")).await.unwrap();
    assert!(!charts.shelves.is_empty());
    let selected = charts.countries.iter().find(|country| country.selected);
    assert_eq!(selected.map(|country| country.code.as_str()), Some("US"));
    pause().await;
    assert!(!client.moods().await.unwrap()[0].moods.is_empty());
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn a_live_song_list_continues() {
    let client = YtMusic::new().unwrap();
    let target = BrowseTarget::new("VLOLAK5uy_mQiMtE2GbOYoSr3oI6dVKxejeiGMsY0LM", None);
    pause().await;
    let page = client.browse(&target).await.unwrap().shelves;
    assert_eq!(page.items[0].items.len(), 100);
    pause().await;
    let next = client.browse_next(&page.next.unwrap()).await.unwrap();
    assert_eq!(next.items[0].items.len(), 100);
  }

  #[tokio::test]
  #[ignore = "calls the live service"]
  async fn a_live_podcast_show_continues() {
    let client = YtMusic::new().unwrap();
    let target = BrowseTarget::new("MPSPPLrAXtmErZgOdP_8GztsuKi9nrraNbKKp4", None);
    pause().await;
    let page = client.browse(&target).await.unwrap();
    assert!(page.title.is_some());
    pause().await;
    let next = client.browse_next(&page.shelves.next.unwrap()).await;
    assert!(!next.unwrap().items[0].items.is_empty());
  }
}
