use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Icon,
   Tree,
   app,
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   menus::{
      self,
      Choice,
      Entry,
      On,
      Row,
   },
   past::{
      self,
      Cell,
   },
   screen::{
      self,
      Note,
      PictureShape,
   },
   store,
};

const PICKED_KEY: &str = "picked";
const SNIPPET_CHARS: usize = 120;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "users",
      title = "People to watch",
      about = "User IDs separated by commas. You can also right-click someone and pick Message alerts",
      usual = ""
   )]
   users:        String,
   #[option(
      key = "openChannel",
      title = "Also in the open channel",
      about = "Alert even when the message lands in the channel you are looking at",
      usual = false
   )]
   open_channel: bool,
   #[option(
      key = "showPreview",
      title = "Show what they wrote",
      about = "Put the start of the message in the alert",
      usual = true
   )]
   show_preview: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Menu,
}

#[derive(Default)]
struct State {
   picked: BTreeSet<u64>,
   hook:   Option<Listener>,
   menu:   Option<Entry>,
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
   store::load::<Tree>(PICKED_KEY)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(PICKED_KEY, &format!("[{list}]")) {
      app::warn(&format!("saving watched people: {err:?}"));
   }
}

fn watched(user: u64) -> bool {
   ids_in(&Options::load().users).contains(&user)
      || STATE.with_borrow(|state| state.picked.contains(&user))
}

fn text_of(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      _ => None,
   }
}

async fn lookup(query: &str, key: String) -> Option<String> {
   let rows = past::ask(query.to_owned(), vec![key]).await.ok()?;
   text_of(rows.rows.first()?.first()).filter(|text| !text.is_empty())
}

async fn place_name(channel: Option<u64>, guild: Option<u64>) -> String {
   let channel_name =
      match channel {
         Some(channel) => lookup(
            "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
            format!("%:{channel:020}"),
         )
         .await,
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

async fn alert(payload: &Heard) {
   let json = payload;
   let Some(author) = json.at("author") else {
      return;
   };
   let Some(author_id) = author.id("id") else {
      return;
   };
   if Some(author_id) == app::me() || !watched(author_id) {
      return;
   }
   let kind = json.id("type").unwrap_or(0);
   if kind != 0 && kind != 19 {
      return;
   }
   let options = Options::load();
   let channel = payload.channel();
   if !options.open_channel && channel.is_some() && screen::here().channel == channel {
      return;
   }
   let name = ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         author
            .field(key)
            .and_then(|value| value.as_text())
            .filter(|text| !text.is_empty())
      })
      .unwrap_or_else(|| "Someone you watch".to_owned());
   let place = place_name(channel, payload.guild()).await;
   let content = payload.content().unwrap_or_default();
   let body = if options.show_preview && !content.trim().is_empty() {
      format!("In {place}: {}", snippet(&content))
   } else {
      format!("In {place}")
   };
   let title = format!("{name} sent a message");
   match author.text("avatar") {
      Some(avatar) if !avatar.is_empty() => {
         let url = format!("https://cdn.discordapp.com/avatars/{author_id}/{avatar}.png?size=128");
         screen::notify(&Note::new(&title, &body).with(&url, PictureShape::Circle));
      },
      _ => screen::notify(&Note::new(&title, &body)),
   }
}

fn menu_row() -> Row {
   Row {
      face:       Choice {
         label:  "Message alerts".to_owned(),
         icon:   Some(Icon::Named("Bell".to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   vec![Choice {
         label:  "Alert me when they post".to_owned(),
         icon:   None,
         danger: false,
      }],
   }
}

struct MessageNotifier;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Sends you an alert whenever someone you picked posts a message",
   version: "1.0.1",
   warning: "Saves the IDs of the people you pick on this PC",
   author: "Velacord",
)]
impl Plugin for MessageNotifier {
   async fn start() -> Result<(), String> {
      let picked = load_picked();
      let hook = events::listen(Hook::Created, Event::MessageCreate, Only::ALL)
         .map_err(|err| format!("no message events: {err:?}"))?;
      let menu = menus::add(Hook::Menu, On::Person, &menu_row())
         .inspect_err(|err| app::note(&format!("no menu row on people: {}", err.name())))
         .ok();
      STATE.with_borrow_mut(|state| {
         state.picked = picked;
         state.hook = Some(hook);
         state.menu = menu;
      });
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      alert(payload).await;
   }

   fn row_fits(_tag: Hook, _target: On, id: u64) -> bool {
      Some(id) != app::me()
   }

   fn row_children(_tag: Hook, _target: On, id: u64) -> Vec<Choice> {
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

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      if ids_in(&Options::load().users).contains(&id) {
         screen::toast("This person is in the plugin settings. Remove them there to stop alerts");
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
         screen::toast("You will get an alert when they post");
      } else {
         screen::toast("Alerts for this person are off");
      }
   }
}
