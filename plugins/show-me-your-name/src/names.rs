use velacord_sdk::{
   Tree,
   past::{
      self,
      Cell,
   },
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spot {
   Server(u64),
   Private,
   Unknown,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Names {
   pub username: String,
   pub shown:    String,
}

impl Names {
   pub fn new(username: String, nickname: Option<String>, display_name: Option<String>) -> Self {
      let shown = nickname
         .or(display_name)
         .unwrap_or_else(|| username.clone());
      Self { username, shown }
   }

   pub fn same(&self) -> bool {
      self.shown.trim().to_lowercase() == self.username.to_lowercase()
   }
}

const IN_A_SERVER: &str = "SELECT u.k, \
   json_extract(CAST(u.v AS TEXT), '$.username'), \
   json_extract(CAST(u.v AS TEXT), '$.global_name'), \
   json_extract(CAST(m.v AS TEXT), '$.nick') \
   FROM json_each(?) AS wanted \
   JOIN users AS u ON u.k = wanted.value \
   LEFT JOIN members AS m ON m.k = ? || ':' || wanted.value";

const IN_PRIVATE: &str = "SELECT u.k, \
   json_extract(CAST(u.v AS TEXT), '$.username'), \
   json_extract(CAST(u.v AS TEXT), '$.global_name'), NULL \
   FROM json_each(?) AS wanted \
   JOIN users AS u ON u.k = wanted.value";

const ANYWHERE: &str = "WITH wanted AS (SELECT value AS k FROM json_each(?)), \
   nicks AS (SELECT substr(k, 22) AS k, max(json_extract(CAST(v AS TEXT), '$.nick')) AS nick \
      FROM members WHERE substr(k, 22) IN (SELECT k FROM wanted) GROUP BY 1) \
   SELECT u.k, \
   json_extract(CAST(u.v AS TEXT), '$.username'), \
   json_extract(CAST(u.v AS TEXT), '$.global_name'), nicks.nick \
   FROM wanted \
   JOIN users AS u ON u.k = wanted.k \
   LEFT JOIN nicks ON nicks.k = wanted.k";

fn text_in(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Nothing | Cell::Whole(_) | Cell::Number(_) => None,
   }
   .filter(|text| !text.is_empty())
}

pub async fn load(spot: Spot, users: &[u64]) -> Result<Vec<(u64, Names)>, String> {
   let keys = users
      .iter()
      .map(|user| format!("\"{user:020}\""))
      .collect::<Vec<_>>()
      .join(",");
   let wanted = format!("[{keys}]");
   let found = match spot {
      Spot::Server(server) => {
         past::ask(IN_A_SERVER.to_owned(), vec![
            wanted,
            format!("{server:020}"),
         ])
         .await?
      },
      Spot::Private => past::ask(IN_PRIVATE.to_owned(), vec![wanted]).await?,
      Spot::Unknown => past::ask(ANYWHERE.to_owned(), vec![wanted]).await?,
   };
   Ok(found
      .rows
      .iter()
      .filter_map(|row| {
         let user = text_in(row.first())?.parse().ok()?;
         let username = text_in(row.get(1))?;
         let names = Names::new(username, text_in(row.get(3)), text_in(row.get(2)));
         Some((user, names))
      })
      .collect())
}

fn word(json: &Tree, key: &str) -> Option<String> {
   json.field(key)?.as_text().filter(|text| !text.is_empty())
}

pub fn told(user: &Tree, member: Option<&Tree>) -> Option<(u64, Names)> {
   let id = user.id("id")?;
   let nickname = member.and_then(|member| word(member, "nick"));
   let names = Names::new(word(user, "username")?, nickname, word(user, "global_name"));
   Some((id, names))
}
