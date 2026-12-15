use crate::velacord::plugin::{
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};

pub fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(_) | Cell::Null => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn rows(plugin: &str, query: &str, args: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), args).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Warn, &format!("{plugin}: reading the cache: {err}"));
         Vec::new()
      },
   }
}
