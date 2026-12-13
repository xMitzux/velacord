use std::cell::RefCell;

use velacord::plugin::{
   entities::Message,
   host::current_user,
   log::{
      Level,
      write,
   },
   navigation::{
      NavigationError,
      open_message,
   },
   stores::{
      Cell,
      sql,
   },
   types::Icon,
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      UiError,
      add_menu_action,
      add_message_action,
      copy,
      current_place,
      toast,
   },
};

const JUMP: u32 = 1;
const COPY_LINK: u32 = 2;

struct Found {
   guild:   Option<u64>,
   channel: u64,
   message: u64,
}

thread_local! {
   static ACTIONS: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      Cell::Real(_) | Cell::Null => None,
   }
   .filter(|text| !text.is_empty())
}

async fn newest_key(query: &str, args: Vec<String>) -> Option<String> {
   match sql(query.to_owned(), args).await {
      Ok(found) => cell_text(found.rows.first()?.first()),
      Err(err) => {
         write(Level::Warn, &format!("last-message-jump: reading the cache: {err}"));
         None
      },
   }
}

fn split_key(key: &str) -> Option<(u64, u64)> {
   let (channel, message) = key.split_once(':')?;
   Some((channel.parse().ok()?, message.parse().ok()?))
}

async fn last_message(user: u64) -> Option<Found> {
   let place = current_place();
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
   let place = current_place();
   place.guild.is_none() && place.channel.is_none()
}

async fn jump(user: u64) {
   if nowhere_open() {
      toast("Open a server or chat first");
      return;
   }
   let Some(found) = last_message(user).await else {
      toast("No recent message from them is loaded here");
      return;
   };
   match open_message(found.guild, found.channel, found.message) {
      Ok(()) => toast("Jumping to their last message"),
      Err(NavigationError::TooFast) => toast("One moment, still jumping"),
      Err(NavigationError::NotOnThisPlatform) => toast("Jumping is not available on this device"),
      Err(err) => {
         write(Level::Warn, &format!("last-message-jump: jump: {}", err.name()));
         toast("Their last message could not be opened");
      },
   }
}

async fn copy_link(user: u64) {
   if nowhere_open() {
      toast("Open a server or chat first");
      return;
   }
   let Some(found) = last_message(user).await else {
      toast("No recent message from them is loaded here");
      return;
   };
   let guild = found.guild.map_or_else(|| "@me".to_owned(), |guild| guild.to_string());
   copy(&format!(
      "https://discord.com/channels/{guild}/{}/{}",
      found.channel, found.message
   ));
   toast("Link copied");
}

fn entry(label: &str, icon: &str) -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Mana(icon.to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    Vec::new(),
   }
}

fn place_row(tag: u32, row: &MenuAction) -> Result<Action, UiError> {
   match add_menu_action(tag, MenuTarget::User, row) {
      Err(UiError::NotOnThisPlatform) => add_message_action(tag, row),
      placed => placed,
   }
}

struct LastMessageJump;

#[velacord_sdk::plugin(
   grants: [gateway, navigation],
   description: "Adds a user menu row that jumps to the newest message that person wrote in the server or chat you have open",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LastMessageJump {
   async fn init() -> Result<(), String> {
      let jump_row = place_row(JUMP, &entry("Their last message here", "ScreenArrow"))
         .map_err(|err| err.name().to_owned())?;
      let mut held = vec![jump_row];
      match place_row(COPY_LINK, &entry("Copy link to their last message", "Link")) {
         Ok(action) => held.push(action),
         Err(err) => write(Level::Info, &format!("last-message-jump: no copy row: {}", err.name())),
      }
      ACTIONS.set(held);
      Ok(())
   }

   fn menu_action_visible(_tag: u32, target: MenuTarget, id: u64) -> bool {
      matches!(target, MenuTarget::User) && Some(id) != current_user()
   }

   async fn menu_action(tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if tag == COPY_LINK {
         copy_link(id).await;
      } else {
         jump(id).await;
      }
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message
         .author()
         .and_then(|author| author.id())
         .is_some_and(|author| Some(author) != current_user())
   }

   async fn message_action(tag: u32, _child: Option<u32>, message: &Message) {
      let Some(author) = message.author().and_then(|author| author.id()) else {
         toast("The author of this message is not known");
         return;
      };
      if tag == COPY_LINK {
         copy_link(author).await;
      } else {
         jump(author).await;
      }
   }
}
