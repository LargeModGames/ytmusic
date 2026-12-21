//! Parsers for the renderers that many pages share.

mod item;
mod text;

use serde_json::Value;

pub(crate) use item::{items, panel_track, responsive_item, responsive_track, shelf, two_row_item};
pub(crate) use text::{clock, count, details, Details};

use crate::json::Nav;
use crate::model::{BrowseTarget, Continuation, Thumbnail};

/// The pictures under any thumbnail renderer, in the order of the server.
pub(crate) fn thumbnails(value: &Value) -> Vec<Thumbnail> {
  let list = value
    .find("thumbnails")
    .and_then(Value::as_array)
    .or_else(|| value.find("sources").and_then(Value::as_array));
  list
    .into_iter()
    .flatten()
    .filter_map(|picture| {
      let url = picture.str_at("url")?;
      Some(Thumbnail {
        url: match url.strip_prefix("//") {
          Some(rest) => format!("https://{rest}"),
          None => url.to_owned(),
        },
        width: picture.at("width").and_then(Value::as_u64).unwrap_or(0) as u32,
        height: picture.at("height").and_then(Value::as_u64).unwrap_or(0) as u32,
      })
    })
    .collect()
}

/// The next page of a renderer: its `continuations` list, or the last entry of `rows`.
pub(crate) fn continuation(renderer: &Value, rows: &[Value]) -> Option<Continuation> {
  let listed = renderer.list_at("continuations").iter().find_map(|entry| {
    entry
      .str_at("nextContinuationData.continuation")
      .or_else(|| entry.str_at("nextRadioContinuationData.continuation"))
  });
  let token = listed.or_else(|| {
    let item = rows.last()?.at("continuationItemRenderer")?;
    item
      .str_at("continuationEndpoint.continuationCommand.token")
      .or_else(|| item.find("token").and_then(Value::as_str))
  });
  token.map(Continuation::from_token)
}

/// The page type of a navigation endpoint, without the common prefix.
pub(crate) fn page_type(endpoint: &Value) -> Option<&str> {
  endpoint
    .str_at("browseEndpoint.browseEndpointContextSupportedConfigs.browseEndpointContextMusicConfig.pageType")
    .map(|kind| kind.strip_prefix("MUSIC_PAGE_TYPE_").unwrap_or(kind))
}

pub(crate) fn browse_target(endpoint: &Value) -> Option<BrowseTarget> {
  let browse = endpoint.at("browseEndpoint")?;
  Some(BrowseTarget {
    browse_id: browse.str_at("browseId")?.to_owned(),
    params: browse.str_at("params").map(str::to_owned),
  })
}

/// The section list of a page, for each layout that the server uses.
pub(crate) fn section_list(response: &Value) -> Option<&Value> {
  const PATHS: [&str; 4] = [
    "contents.singleColumnBrowseResultsRenderer.tabs.0.tabRenderer.content.sectionListRenderer",
    "contents.twoColumnBrowseResultsRenderer.secondaryContents.sectionListRenderer",
    "contents.sectionListRenderer",
    "continuationContents.sectionListContinuation",
  ];
  PATHS.iter().find_map(|path| response.at(path))
}

/// The header column of an album or playlist page.
pub(crate) fn header_sections(response: &Value) -> &[Value] {
  response.list_at(
    "contents.twoColumnBrowseResultsRenderer.tabs.0.tabRenderer.content.sectionListRenderer.contents",
  )
}

/// The rows that a `continuationCommand` answer appends.
pub(crate) fn appended_rows(response: &Value) -> &[Value] {
  response
    .list_at("onResponseReceivedActions")
    .iter()
    .map(|action| action.list_at("appendContinuationItemsAction.continuationItems"))
    .find(|rows| !rows.is_empty())
    .unwrap_or(&[])
}
