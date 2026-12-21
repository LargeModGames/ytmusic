//! Signs in through an installed browser and stores the session in a private file.
//!
//! cargo run --example sign_in --features browser-login -- <session file>

use std::{error::Error, fs, io::Write, path::PathBuf, time::Duration};

use ytmusic::auth::browser::Browser;

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
  let file = PathBuf::from(std::env::args().nth(1).ok_or("give a session file")?);
  let folder = file.parent().ok_or("give a full path")?;
  fs::create_dir_all(folder)?;

  let browsers = Browser::installed();
  let browser = browsers.first().ok_or("no supported browser was found")?;
  println!("Sign in to YouTube Music in the {} window.", browser.name());
  let mut sign_in = browser.sign_in(folder).await?;
  if tokio::time::timeout(Duration::from_secs(600), sign_in.wait())
    .await
    .is_err()
  {
    sign_in.cancel().await?;
    return Err("no sign-in within 10 minutes".into());
  }
  let session = sign_in.finish().await?;

  let mut options = fs::OpenOptions::new();
  options.write(true).create(true).truncate(true);
  #[cfg(unix)]
  std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
  options
    .open(&file)?
    .write_all(&serde_json::to_vec(&session)?)?;
  println!("The sign-in is complete.");
  Ok(())
}
