use crate::velacord::plugin::json::Value;

pub fn snowflake(value: Option<Value>) -> Option<u64> {
   let value = value?;
   value
      .text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.unsigned())
}

pub fn word(value: &Value, key: &str) -> Option<String> {
   value
      .get(key)?
      .text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}
