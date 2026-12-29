use velacord_sdk::Tree;

pub fn snowflake(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   value
      .as_text()
      .and_then(|text| text.trim().parse().ok())
      .or_else(|| value.as_id())
}

pub fn word(value: &Tree, key: &str) -> Option<String> {
   value
      .field(key)?
      .as_text()
      .map(|text| text.trim().to_owned())
      .filter(|text| !text.is_empty())
}
