//! Prints the audio files of a track and the time to the first bytes of the AAC file.
//!
//! cargo run --example stream_info -- <video id>

use std::{error::Error, time::Instant};

use ytmusic::{VideoId, YtMusic};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
  let id: VideoId = std::env::args().nth(1).ok_or("give a video id")?.parse()?;
  let client = YtMusic::new()?;

  let start = Instant::now();
  let playback = client.playback(&id).await?;
  println!("The lookup took {} ms.", start.elapsed().as_millis());
  for format in &playback.audio {
    println!(
      "{:>4}  {}  {} kbit/s  {} Hz  {} KiB",
      format.itag,
      format.mime_type,
      format.bitrate / 1000,
      format.sample_rate,
      format.content_length / 1024
    );
  }

  let format = playback.best_aac(None).ok_or("the track has no AAC file")?;
  let bytes = client.stream(&id, format).read_all(0..16 * 1024).await?;
  println!(
    "The first {} bytes of file {} came {} ms after the start.",
    bytes.len(),
    format.itag,
    start.elapsed().as_millis()
  );
  Ok(())
}
