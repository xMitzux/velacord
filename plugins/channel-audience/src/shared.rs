use velacord_sdk::{
   Tree,
   app::{
      self,
      Level,
   },
   data::Kind,
   past::{
      self,
      Cell,
   },
};

pub const LIST_CAP: usize = 200;

pub const RED: u32 = 0x00F2_3F43;
pub const YELLOW: u32 = 0x00F0_B232;
pub const GREEN: u32 = 0x0057_F287;
pub const VIOLET: u32 = 0x007C_5CF6;
pub const GREY: u32 = 0x0094_9BA4;

pub fn plural(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

pub fn more_line(hidden: usize) -> String {
   format!("and {hidden} more")
}

pub fn snowflake(value: Option<Tree>) -> Option<u64> {
   let value = value?;
   match value.sort() {
      Kind::Text => value.as_text()?.trim().parse().ok(),
      _ => value.as_id(),
   }
   .filter(|id| *id != 0)
}

pub fn word(value: &Tree, key: &str) -> Option<String> {
   value
      .field(key)
      .and_then(|field| field.as_text())
      .filter(|text| !text.trim().is_empty())
}

pub fn number(value: &Tree, key: &str) -> Option<u64> {
   value.field(key).and_then(|field| field.as_id())
}

pub fn flag(value: &Tree, key: &str) -> bool {
   value
      .field(key)
      .and_then(|field| field.as_truth())
      .unwrap_or(false)
}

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

pub async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   rows(query, args)
      .await
      .into_iter()
      .next()
      .unwrap_or_default()
}

pub async fn user_name(user: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), \
       json_extract(CAST(v AS TEXT), '$.username') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{user:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

pub async fn server_name(guild: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), \
       json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

pub fn id_list(text: &str) -> Vec<u64> {
   let Some(list) = Tree::parse(text) else {
      return Vec::new();
   };
   list
      .items()
      .into_iter()
      .filter_map(|item| {
         match item.sort() {
            Kind::Object => snowflake(item.at("id")),
            _ => snowflake(Some(item)),
         }
      })
      .collect()
}
