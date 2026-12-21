use sha1::{Digest, Sha1};

/// The hash that the web client sends to prove that it holds the API cookie.
pub(super) fn api_hash(
  secret: &str,
  origin: &str,
  unix_seconds: u64,
  user_session_id: Option<&str>,
) -> String {
  let mut hasher = Sha1::new();
  if let Some(id) = user_session_id {
    hasher.update(id);
    hasher.update(" ");
  }
  hasher.update(format!("{unix_seconds} {secret} {origin}"));
  let digest: String = hasher
    .finalize()
    .iter()
    .map(|b| format!("{b:02x}"))
    .collect();
  let suffix = if user_session_id.is_some() { "_u" } else { "" };
  format!("{unix_seconds}_{digest}{suffix}")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_hash_covers_the_time_the_secret_and_the_origin() {
    // printf '1700000000 abc https://music.youtube.com' | sha1sum
    assert_eq!(
      api_hash("abc", "https://music.youtube.com", 1_700_000_000, None),
      "1700000000_2f3ec011e870f3fbd0238c090c2062c208cead32"
    );
  }
}
