//! Starts a radio from a song and prints the first two pages of its queue.
//!
//! cargo run --example radio -- <video id>

use std::error::Error;

use ytmusic::model::Track;
use ytmusic::{VideoId, WatchTarget, YtMusic};

fn print(tracks: &[Track]) {
  for track in tracks {
    let artists: Vec<_> = track.artists.iter().map(|a| a.name.as_str()).collect();
    println!("{} by {}", track.title, artists.join(", "));
  }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
  let seed: VideoId = std::env::args().nth(1).ok_or("give a video id")?.parse()?;
  let client = YtMusic::new()?;
  let queue = client.watch(&WatchTarget::song_radio(&seed)).await?;
  print(&queue.tracks.items);
  if let Some(next) = queue.tracks.next {
    print(&client.watch_next(&next).await?.items);
  }
  let variants: Vec<_> = queue.chips.iter().map(|chip| chip.title.as_str()).collect();
  println!("\nVariants of this radio: {}", variants.join(", "));
  Ok(())
}
