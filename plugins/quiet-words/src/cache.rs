use velacord_sdk::Tree;

pub const GROUP_DM: i64 = 3;

pub fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

pub fn text(json: &Tree, key: &str) -> Option<String> {
   json
      .field(key)?
      .as_text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

pub fn truthy(json: &Tree, key: &str) -> bool {
   json
      .field(key)
      .and_then(|value| value.as_truth())
      .unwrap_or(false)
}
