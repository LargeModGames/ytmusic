//! Read-only walks over the renderer JSON.

use serde_json::Value;

pub(crate) trait Nav {
  /// Follows a dotted path. A number is an array index.
  fn at(&self, path: &str) -> Option<&Value>;
  fn str_at(&self, path: &str) -> Option<&str>;
  fn list_at(&self, path: &str) -> &[Value];
  /// The joined text of a `runs` or `simpleText` object at the path.
  fn text_at(&self, path: &str) -> Option<String>;
  /// The first value under `key` at any depth.
  fn find(&self, key: &str) -> Option<&Value>;
  /// Every value under `key` at any depth. It does not look inside a match.
  fn find_all<'a>(&'a self, key: &str) -> Vec<&'a Value>;
}

impl Nav for Value {
  fn at(&self, path: &str) -> Option<&Value> {
    path.split('.').try_fold(self, |value, step| match value {
      Value::Array(items) => items.get(step.parse::<usize>().ok()?),
      other => other.get(step),
    })
  }

  fn str_at(&self, path: &str) -> Option<&str> {
    self.at(path)?.as_str()
  }

  fn list_at(&self, path: &str) -> &[Value] {
    self
      .at(path)
      .and_then(Value::as_array)
      .map_or(&[], Vec::as_slice)
  }

  fn text_at(&self, path: &str) -> Option<String> {
    let value = self.at(path)?;
    let text = match value.get("runs").and_then(Value::as_array) {
      Some(runs) => runs.iter().filter_map(|run| run.str_at("text")).collect(),
      None => value.str_at("simpleText")?.to_owned(),
    };
    (!text.is_empty()).then_some(text)
  }

  fn find(&self, key: &str) -> Option<&Value> {
    match self {
      Value::Object(map) => map
        .get(key)
        .or_else(|| map.values().find_map(|value| value.find(key))),
      Value::Array(items) => items.iter().find_map(|value| value.find(key)),
      _ => None,
    }
  }

  fn find_all<'a>(&'a self, key: &str) -> Vec<&'a Value> {
    fn walk<'a>(value: &'a Value, key: &str, found: &mut Vec<&'a Value>) {
      match value {
        Value::Object(map) => {
          for (name, value) in map {
            if name == key {
              found.push(value);
            } else {
              walk(value, key, found);
            }
          }
        }
        Value::Array(items) => items.iter().for_each(|value| walk(value, key, found)),
        _ => {}
      }
    }
    let mut found = Vec::new();
    walk(self, key, &mut found);
    found
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn a_path_walks_objects_and_arrays() {
    let value = json!({"a": [{"b": "x"}, {"b": {"runs": [{"text": "one "}, {"text": "two"}]}}]});
    assert_eq!(value.str_at("a.0.b"), Some("x"));
    assert_eq!(value.text_at("a.1.b").as_deref(), Some("one two"));
    assert_eq!(value.at("a.2.b"), None);
    assert!(value.list_at("a.0").is_empty());
    assert_eq!(value.find_all("b").len(), 2);
  }
}
