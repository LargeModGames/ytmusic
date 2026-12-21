//! Searches for songs and prints them with their video ids.
//!
//! cargo run --example search -- feeling good

use std::error::Error;

use ytmusic::model::Item;
use ytmusic::{SearchFilter, YtMusic};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
  let words: Vec<String> = std::env::args().skip(1).collect();
  if words.is_empty() {
    return Err("give a text to search for".into());
  }
  let client = YtMusic::new()?;
  let page = client.search(&words.join(" "), SearchFilter::Songs).await?;
  for item in page.items {
    let Item::Track(track) = item else { continue };
    let artists: Vec<_> = track.artists.iter().map(|a| a.name.as_str()).collect();
    let id = track.video_id.as_ref().map_or("-", |id| id.as_str());
    println!("{id}  {} by {}", track.title, artists.join(", "));
  }
  Ok(())
}
