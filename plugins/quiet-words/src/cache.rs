use crate::velacord::plugin::json::Value;

pub const GROUP_DM: i64 = 3;

pub fn id(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

pub fn text(json: &Value, key: &str) -> Option<String> {
   json.get(key)?
      .text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}

pub fn truthy(json: &Value, key: &str) -> bool {
   json.get(key).and_then(|value| value.boolean()).unwrap_or(false)
}
