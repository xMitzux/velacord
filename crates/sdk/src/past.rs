use core::str::FromStr;
use std::ops::Deref;

pub use crate::raw::velacord::api::past::{
   Cell,
   message,
};
use crate::{
   Id,
   Tree,
   app::{
      self,
      Level,
   },
   raw::velacord::api::past,
};

impl Cell {
   fn plain(&self) -> Option<&str> {
      match self {
         Self::Text(text) => Some(text),
         Self::Bytes(bytes) => str::from_utf8(bytes).ok(),
         Self::Whole(_) | Self::Number(_) | Self::Nothing => None,
      }
   }

   #[must_use]
   pub fn any_text(&self) -> Option<String> {
      match self {
         Self::Whole(number) => Some(number.to_string()),
         _ => self.plain().map(str::to_owned),
      }
   }

   #[must_use]
   pub fn text(&self) -> Option<String> {
      let blank = self
         .plain()
         .is_some_and(|text| text.trim_start().is_empty());
      if blank { None } else { self.any_text() }
   }

   #[must_use]
   pub fn number<T: FromStr + TryFrom<i64>>(&self) -> Option<T> {
      match self {
         Self::Whole(number) => T::try_from(*number).ok(),
         _ => self.plain()?.trim().parse().ok(),
      }
   }

   #[must_use]
   pub fn id(&self) -> Option<Id> {
      self.number()
   }

   #[must_use]
   pub fn tree(&self) -> Option<Tree> {
      Tree::parse(self.plain()?)
   }

   #[must_use]
   pub fn pair(&self) -> Option<(Id, Id)> {
      let (guild, own) = self.plain()?.split_once(':')?;
      guild.parse().ok().zip(own.parse().ok())
   }
}

#[derive(Clone, Debug, Default)]
pub struct Record(Vec<Cell>);

impl Deref for Record {
   type Target = [Cell];

   fn deref(&self) -> &[Cell] {
      &self.0
   }
}

impl IntoIterator for Record {
   type Item = Cell;
   type IntoIter = std::vec::IntoIter<Cell>;

   fn into_iter(self) -> Self::IntoIter {
      self.0.into_iter()
   }
}

impl From<Vec<Cell>> for Record {
   fn from(cells: Vec<Cell>) -> Self {
      Self(cells)
   }
}

impl Record {
   #[must_use]
   pub fn any_text(&self, column: usize) -> Option<String> {
      self.get(column)?.any_text()
   }

   #[must_use]
   pub fn text(&self, column: usize) -> Option<String> {
      self.get(column)?.text()
   }

   #[must_use]
   pub fn number<T: FromStr + TryFrom<i64>>(&self, column: usize) -> Option<T> {
      self.get(column)?.number()
   }

   #[must_use]
   pub fn id(&self, column: usize) -> Option<Id> {
      self.get(column)?.id()
   }

   #[must_use]
   pub fn tree(&self, column: usize) -> Option<Tree> {
      self.get(column)?.tree()
   }

   #[must_use]
   pub fn pair(&self, column: usize) -> Option<(Id, Id)> {
      self.get(column)?.pair()
   }

   #[must_use]
   pub fn list(&self, column: usize) -> Vec<Tree> {
      self.tree(column).map_or_else(Vec::new, |list| list.items())
   }
}

pub struct Table {
   pub columns: Vec<String>,
   pub rows:    Vec<Record>,
}

impl Table {
   #[must_use]
   pub fn text(&self, row: usize, column: usize) -> Option<String> {
      self.rows.get(row)?.any_text(column)
   }

   #[must_use]
   pub fn named(&self, row: usize, column: &str) -> Option<String> {
      let place = self.columns.iter().position(|name| name == column)?;
      self.text(row, place)
   }
}

pub async fn ask(sql: impl Into<String>, values: Vec<String>) -> Result<Table, String> {
   let past::Table { columns, rows } = past::ask(sql.into(), values).await?;
   let rows = rows.into_iter().map(Record).collect();
   Ok(Table { columns, rows })
}

pub async fn rows(sql: &str, values: Vec<String>) -> Vec<Record> {
   let found = ask(sql, values).await.inspect_err(|err| {
      app::log(Level::Debug, &format!("reading Discord's cache: {err}"));
   });
   found.map(|table| table.rows).unwrap_or_default()
}

pub async fn find(sql: &str, values: Vec<String>) -> Option<Record> {
   rows(sql, values).await.into_iter().next()
}

pub async fn first(sql: &str, values: Vec<String>) -> Record {
   find(sql, values).await.unwrap_or_default()
}
