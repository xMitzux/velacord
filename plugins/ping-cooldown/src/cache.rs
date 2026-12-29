use velacord_sdk::{
   Tree,
   app::{
      self,
      Level,
   },
   past::{
      self,
      Cell,
   },
};

pub const GROUP_DM: i64 = 3;

pub fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      Cell::Number(number) => Some(number.to_string()),
      Cell::Nothing => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn rows(query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         app::log(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

pub fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

pub fn truthy(json: &Tree, key: &str) -> bool {
   json
      .field(key)
      .and_then(|value| value.as_truth())
      .unwrap_or(false)
}
