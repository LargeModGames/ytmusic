use sha1::{Digest, Sha1};

/// The hash that the web client sends to prove that it holds the API cookie.
pub(super) fn api_hash(secret: &str, origin: &str, unix_seconds: u64) -> String {
  let digest: String = Sha1::digest(format!("{unix_seconds} {secret} {origin}"))
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect();
  format!("{unix_seconds}_{digest}")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_hash_covers_the_time_the_secret_and_the_origin() {
    // printf '1700000000 abc https://music.youtube.com' | sha1sum
    assert_eq!(
      api_hash("abc", "https://music.youtube.com", 1_700_000_000),
      "1700000000_2f3ec011e870f3fbd0238c090c2062c208cead32"
    );
  }
}
