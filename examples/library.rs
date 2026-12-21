//! Prints the account, its playlists and its newest saved songs. It changes nothing in the
//! account. It needs the session file of the `sign_in` example.
//!
//! cargo run --example library -- <session file>

use std::{error::Error, fs};

use ytmusic::auth::Session;
use ytmusic::{SortOrder, YtMusic};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
  let file = std::env::args().nth(1).ok_or("give a session file")?;
  let session: Session = serde_json::from_slice(&fs::read(&file)?)?;
  if !session.is_supported() {
    return Err("a newer version of this crate made the session file".into());
  }
  let client = YtMusic::builder().session(Some(session)).build()?;
  let changes = client.session_changes();

  let result = show(&client).await;
  // The server can replace a cookie, and the old copy then stops.
  if changes.has_changed()? {
    fs::write(&file, serde_json::to_vec(&client.session())?)?;
  }
  match result {
    Err(error) if error.needs_sign_in() => Err("run the sign_in example again".into()),
    result => Ok(result?),
  }
}

async fn show(client: &YtMusic) -> ytmusic::Result<()> {
  println!(
    "Signed in as {}.\n\nPlaylists:",
    client.account().await?.name
  );
  for playlist in client.library_playlists().await?.items {
    println!("  {}", playlist.title);
  }
  println!("\nSongs:");
  for song in client.library_songs(SortOrder::Recent).await?.items {
    println!("  {}", song.title);
  }
  Ok(())
}
