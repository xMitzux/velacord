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

pub const DM: i64 = 1;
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

pub struct ChannelInfo {
   pub kind:       Option<i64>,
   pub name:       Option<String>,
   pub recipients: Vec<u64>,
}

pub async fn channel_info(channel: u64) -> ChannelInfo {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.type'), json_extract(CAST(v AS TEXT), '$.name'), \
       json_extract(CAST(v AS TEXT), '$.recipient_ids'), json_extract(CAST(v AS TEXT), '$.recipients') \
       FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   let kind = cell_text(row.first()).and_then(|kind| kind.parse().ok());
   let name = cell_text(row.get(1));
   let recipients = [row.get(2), row.get(3)]
      .into_iter()
      .filter_map(|cell| cell_text(cell))
      .find_map(|text| {
         let ids = ids_in_list(&text);
         (!ids.is_empty()).then_some(ids)
      })
      .unwrap_or_default();
   ChannelInfo {
      kind,
      name,
      recipients,
   }
}

fn ids_in_list(text: &str) -> Vec<u64> {
   let Some(list) = Tree::parse(text) else {
      return Vec::new();
   };
   let mut ids = list
      .items()
      .iter()
      .filter_map(|item| item.as_id().or_else(|| item.id("id")))
      .collect::<Vec<_>>();
   ids.sort_unstable();
   ids.dedup();
   ids
}

pub async fn chat_label(channel: u64, me: Option<u64>) -> (bool, String) {
   let info = channel_info(channel).await;
   match info.kind {
      Some(DM) => {
         let partner = info.recipients.iter().copied().find(|&id| Some(id) != me);
         let name = match partner {
            Some(partner) => user_name(partner).await,
            None => None,
         };
         (
            true,
            name.map_or_else(
               || "Direct message".to_owned(),
               |name| format!("DM with {name}"),
            ),
         )
      },
      Some(GROUP_DM) => {
         if let Some(name) = info.name {
            return (true, name);
         }
         let mut names = Vec::new();
         for user in info
            .recipients
            .iter()
            .copied()
            .filter(|&id| Some(id) != me)
            .take(3)
         {
            if let Some(name) = user_name(user).await {
               names.push(name);
            }
         }
         if names.is_empty() {
            (true, "Group DM".to_owned())
         } else {
            (true, names.join(", "))
         }
      },
      _ => {
         (
            false,
            info
               .name
               .map_or_else(|| "Unknown channel".to_owned(), |name| format!("#{name}")),
         )
      },
   }
}
