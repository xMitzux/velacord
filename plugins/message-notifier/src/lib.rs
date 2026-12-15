use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::current_user,
   json::Value,
   log::{
      Level,
      write,
   },
   storage,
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
      PictureShape,
      add_menu_action,
      current_place,
      notify,
      notify_picture,
      toast,
   },
};
use velacord_sdk::Event;

const PICKED_KEY: &str = "picked";
const SNIPPET_CHARS: usize = 120;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "users",
      title = "People to watch",
      description = "User IDs separated by commas. You can also right-click someone and pick Message alerts",
      default = ""
   )]
   users:         String,
   #[setting(
      key = "openChannel",
      title = "Also in the open channel",
      description = "Alert even when the message lands in the channel you are looking at",
      default = false
   )]
   open_channel:  bool,
   #[setting(
      key = "showPreview",
      title = "Show what they wrote",
      description = "Put the start of the message in the alert",
      default = true
   )]
   show_preview:  bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Menu,
}

#[derive(Default)]
struct State {
   picked: BTreeSet<u64>,
   hook:   Option<Subscription>,
   menu:   Option<Action>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   storage::get(PICKED_KEY)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = storage::set(PICKED_KEY, &format!("[{list}]")) {
      write(Level::Warn, &format!("saving watched people: {err:?}"));
   }
}

fn watched(user: u64) -> bool {
   ids_in(&Options::load().users).contains(&user)
      || STATE.with_borrow(|state| state.picked.contains(&user))
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = sql(query.to_owned(), vec![key]).await.ok()?;
   text_of(rows.rows.first()?.first()).filter(|text| !text.is_empty())
}

async fn place_name(channel: Option<u64>, guild: Option<u64>) -> String {
   let channel_name = match channel {
      Some(channel) => {
         lookup(
            "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
            format!("%:{channel:020}"),
         )
         .await
      },
      None => None,
   };
   let guild_name = match guild {
      Some(guild) => {
         lookup(
            "SELECT json_extract(CAST(v AS TEXT), '$.properties.name') FROM guilds WHERE k = ? LIMIT 1",
            format!("{guild:020}"),
         )
         .await
      },
      None => None,
   };
   match (guild_name, channel_name) {
      (Some(guild), Some(channel)) => format!("#{channel} in {guild}"),
      (None, Some(channel)) if guild.is_some() => format!("#{channel}"),
      (Some(guild), None) => guild,
      (None, Some(channel)) => channel,
      _ if guild.is_some() => "a server channel".to_owned(),
      _ => "your DMs".to_owned(),
   }
}

fn snippet(content: &str) -> String {
   let flat = content.split_whitespace().collect::<Vec<_>>().join(" ");
   if flat.chars().count() <= SNIPPET_CHARS {
      return flat;
   }
   let cut = flat.chars().take(SNIPPET_CHARS).collect::<String>();
   format!("{}…", cut.trim_end())
}

async fn alert(payload: &Payload) {
   let json = payload.json();
   let Some(author) = json.get("author") else {
      return;
   };
   let Some(author_id) = author.get("id").and_then(|id| id.unsigned()) else {
      return;
   };
   if Some(author_id) == current_user() || !watched(author_id) {
      return;
   }
   let kind = json.get("type").and_then(|kind| kind.unsigned()).unwrap_or(0);
   if kind != 0 && kind != 19 {
      return;
   }
   let options = Options::load();
   let channel = payload.channel();
   if !options.open_channel && channel.is_some() && current_place().channel == channel {
      return;
   }
   let name = ["global_name", "username"]
      .into_iter()
      .find_map(|key| author.get(key).and_then(|value| value.text()).filter(|text| !text.is_empty()))
      .unwrap_or_else(|| "Someone you watch".to_owned());
   let place = place_name(channel, payload.guild()).await;
   let content = payload.content().unwrap_or_default();
   let body = if options.show_preview && !content.trim().is_empty() {
      format!("In {place}: {}", snippet(&content))
   } else {
      format!("In {place}")
   };
   let title = format!("{name} sent a message");
   match author.get("avatar").and_then(|avatar| avatar.text()) {
      Some(avatar) if !avatar.is_empty() => {
         let url = format!("https://cdn.discordapp.com/avatars/{author_id}/{avatar}.png?size=128");
         notify_picture(&title, Some(&body), false, &url, PictureShape::Circle);
      },
      _ => notify(&title, Some(&body), false),
   }
}

fn menu_row() -> MenuAction {
   MenuAction {
      row:         Choice {
         label:  "Message alerts".to_owned(),
         icon:   Some(Icon::Mana("Bell".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![Choice {
         label:  "Alert me when they post".to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

struct MessageNotifier;

#[velacord_sdk::plugin(
   grants: [gateway],
   settings: Options,
   tags: Hook,
   description: "Sends you an alert whenever someone you picked posts a message",
   version: "1.0.1",
   warning: "Saves the IDs of the people you pick on this PC",
   author: "Velacord",
)]
impl Plugin for MessageNotifier {
   async fn init() -> Result<(), String> {
      let picked = load_picked();
      let hook = subscribe(Hook::Created.into(), Event::MessageCreate.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })
      .map_err(|err| format!("no message events: {err:?}"))?;
      let menu = add_menu_action(Hook::Menu.into(), MenuTarget::User, &menu_row())
         .inspect_err(|err| write(Level::Info, &format!("no menu row on people: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.hook = Some(hook);
         state.menu = menu;
      });
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      alert(payload).await;
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, id: u64) -> bool {
      Some(id) != current_user()
   }

   fn menu_children(_tag: Hook, _target: MenuTarget, id: u64) -> Vec<Choice> {
      let label = if watched(id) {
         "Stop alerts for them"
      } else {
         "Alert me when they post"
      };
      vec![Choice {
         label:  label.to_owned(),
         icon:   None,
         danger: false,
      }]
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         toast("This person is in the plugin settings. Remove them there to stop alerts");
         return;
      }
      let now_watched = STATE.with_borrow_mut(|state| {
         let added = if state.picked.remove(&id) {
            false
         } else {
            state.picked.insert(id);
            true
         };
         save_picked(&state.picked);
         added
      });
      if now_watched {
         toast("You will get an alert when they post");
      } else {
         toast("Alerts for this person are off");
      }
   }
}
