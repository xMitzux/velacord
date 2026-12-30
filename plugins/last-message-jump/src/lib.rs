use velacord_sdk::{
   Hold,
   Message,
   Trouble,
   app,
   menus,
   menus::{
      On,
      Row,
   },
   past,
   screen,
   travel,
};

const JUMP: u32 = 1;
const COPY_ITS_LINK: u32 = 2;

struct Found {
   guild:   Option<u64>,
   channel: u64,
   message: u64,
}

async fn newest_key(query: &str, args: Vec<String>) -> Option<String> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows.first()?.text(0),
      Err(err) => {
         app::warn(&format!("last-message-jump: reading the cache: {err}"));
         None
      },
   }
}

fn split_key(key: &str) -> Option<(u64, u64)> {
   let (channel, message) = key.split_once(':')?;
   Some((channel.parse().ok()?, message.parse().ok()?))
}

async fn last_message(user: u64) -> Option<Found> {
   let place = screen::here();
   let author = user.to_string();
   if let Some(guild) = place.guild {
      let key = newest_key(
         "SELECT m.k FROM messages m \
          WHERE CAST(json_extract(CAST(m.v AS TEXT), '$.author.id') AS TEXT) = ? \
          AND (substr(m.k, 1, 20) IN (SELECT substr(c.k, 22) FROM channels c WHERE c.k > ? AND c.k < ?) \
          OR CAST(json_extract(CAST(m.v AS TEXT), '$.guild_id') AS TEXT) = ?) \
          ORDER BY substr(m.k, 22) DESC LIMIT 1",
         vec![author, format!("{guild:020}:"), format!("{guild:020};"), guild.to_string()],
      )
      .await?;
      let (channel, message) = split_key(&key)?;
      return Some(Found {
         guild: Some(guild),
         channel,
         message,
      });
   }
   let channel = place.channel?;
   let key = newest_key(
      "SELECT k FROM messages WHERE k > ? AND k < ? \
       AND CAST(json_extract(CAST(v AS TEXT), '$.author.id') AS TEXT) = ? ORDER BY k DESC LIMIT 1",
      vec![format!("{channel:020}:"), format!("{channel:020};"), author],
   )
   .await?;
   let (channel, message) = split_key(&key)?;
   Some(Found {
      guild: None,
      channel,
      message,
   })
}

fn nowhere_open() -> bool {
   let place = screen::here();
   place.guild.is_none() && place.channel.is_none()
}

async fn jump(user: u64) {
   if nowhere_open() {
      screen::toast("Open a server or chat first");
      return;
   }
   let Some(found) = last_message(user).await else {
      screen::toast("No recent message from them is loaded here");
      return;
   };
   match travel::to_message(found.guild, found.channel, found.message) {
      Ok(()) => screen::toast("Jumping to their last message"),
      Err(Trouble::TooSoon) => screen::toast("One moment, still jumping"),
      Err(Trouble::OtherSystem) => screen::toast("Jumping is not available on this device"),
      Err(err) => {
         app::warn(&format!("last-message-jump: jump: {}", err.name()));
         screen::toast("Their last message could not be opened");
      },
   }
}

async fn copy_its_link(user: u64) {
   if nowhere_open() {
      screen::toast("Open a server or chat first");
      return;
   }
   let Some(found) = last_message(user).await else {
      screen::toast("No recent message from them is loaded here");
      return;
   };
   let guild = found
      .guild
      .map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
   screen::copy(&format!(
      "https://discord.com/channels/{guild}/{}/{}",
      found.channel, found.message
   ));
   screen::toast("Link copied");
}

fn entry(label: &str, icon: &str) -> Row {
   Row::new(label, icon).asking()
}

struct LastMessageJump;

#[velacord_sdk::plugin(
   description: "Adds a user menu row that jumps to the newest message that person wrote in the server or chat you have open",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LastMessageJump {
   async fn start() -> Result<(), String> {
      menus::add_somewhere(
         JUMP,
         On::Person,
         entry("Their last message here", "ScreenArrow"),
      )
      .hold()?;
      menus::add_somewhere(
         COPY_ITS_LINK,
         On::Person,
         entry("Copy link to their last message", "Link"),
      )
      .offer("the row for copying is missing");
      Ok(())
   }

   fn row_fits(_tag: u32, target: On, id: u64) -> bool {
      matches!(target, On::Person) && Some(id) != app::me()
   }

   async fn row_chosen(tag: u32, _child: Option<u32>, _target: On, id: u64) {
      if tag == COPY_ITS_LINK {
         copy_its_link(id).await;
      } else {
         jump(id).await;
      }
   }

   fn message_fits(_tag: u32, message: &Message) -> bool {
      message
         .author()
         .is_some_and(|author| Some(author) != app::me())
   }

   async fn message_chosen(tag: u32, _child: Option<u32>, message: &Message) {
      let Some(author) = message.author() else {
         screen::toast("The author of this message is not known");
         return;
      };
      if tag == COPY_ITS_LINK {
         copy_its_link(author).await;
      } else {
         jump(author).await;
      }
   }
}
