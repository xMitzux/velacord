use velacord_sdk::{
   Tree,
   app,
   past,
   rest,
};

const SERVERS: &str = "SELECT k, coalesce(json_extract(CAST(v AS TEXT), '$.properties.name'), \
                       json_extract(CAST(v AS TEXT), '$.name')) FROM guilds";
const CHANNEL: &str =
   "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1";

pub fn name_of_server(server: &Tree) -> Option<String> {
   server
      .at("properties")
      .and_then(|properties| properties.at("name"))
      .or_else(|| server.at("name"))?
      .as_text()
      .filter(|name| !name.is_empty())
}

pub async fn saved_servers() -> Vec<(u64, String)> {
   past::rows(SERVERS, Vec::new())
      .await
      .iter()
      .filter_map(|row| {
         let id = row.number(0)?;
         Some((id, row.text(1)?))
      })
      .collect()
}

async fn asked(path: String) -> Option<Tree> {
   match rest::get(path).await {
      Ok(response) if response.status == 200 => response.body.tree(),
      Ok(response) => {
         app::note(&format!(
            "keyword-notify: a name was not found: status {}",
            response.status
         ));
         None
      },
      Err(err) => {
         app::note(&format!(
            "keyword-notify: a name was not found: {}",
            err.name()
         ));
         None
      },
   }
}

pub async fn server_name(guild: u64) -> Option<String> {
   name_of_server(&asked(format!("/guilds/{guild}")).await?)
}

pub async fn name_of_channel(channel: u64) -> Option<String> {
   let saved = past::rows(CHANNEL, vec![format!("%:{channel:020}")]).await;
   if let Some(name) = saved.first().and_then(|row| row.text(0)) {
      return Some(name);
   }
   asked(format!("/channels/{channel}")).await?.text("name")
}
