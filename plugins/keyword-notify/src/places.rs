use crate::velacord::plugin::{
   discord::get,
   json::Value,
   log::{
      Level,
      write,
   },
   stores::{
      Cell,
      sql,
   },
};

const SERVERS: &str = "SELECT k, coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                       json_extract(CAST(v AS TEXT), '$.name')) FROM guilds";
const CHANNEL: &str = "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1";

fn text_in(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) if !text.is_empty() => Some(text.clone()),
      _ => None,
   }
}

async fn rows(query: &str, parameters: Vec<String>) -> Vec<Vec<Cell>> {
   match sql(query.to_owned(), parameters).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Info, &format!("keyword-notify: Discord's saved names could not be read: {err}"));
         Vec::new()
      },
   }
}

pub fn name_of_server(server: &Value) -> Option<String> {
   server
      .get("properties")
      .and_then(|properties| properties.get("name"))
      .or_else(|| server.get("name"))?
      .text()
      .filter(|name| !name.is_empty())
}

pub async fn saved_servers() -> Vec<(u64, String)> {
   rows(SERVERS, Vec::new())
      .await
      .iter()
      .filter_map(|row| {
         let id = text_in(row.first())?.parse().ok()?;
         Some((id, text_in(row.get(1))?))
      })
      .collect()
}

async fn asked(path: String) -> Option<Value> {
   match get(path).await {
      Ok(response) if response.status == 200 => Value::parse(&response.body),
      Ok(response) => {
         write(Level::Info, &format!("keyword-notify: a name was not found: status {}", response.status));
         None
      },
      Err(err) => {
         write(Level::Info, &format!("keyword-notify: a name was not found: {}", err.name()));
         None
      },
   }
}

pub async fn server_name(guild: u64) -> Option<String> {
   name_of_server(&asked(format!("/guilds/{guild}")).await?)
}

pub async fn channel_name(channel: u64) -> Option<String> {
   let saved = rows(CHANNEL, vec![format!("%:{channel:020}")]).await;
   if let Some(name) = saved.first().and_then(|row| text_in(row.first())) {
      return Some(name);
   }
   asked(format!("/channels/{channel}"))
      .await?
      .get("name")?
      .text()
}
