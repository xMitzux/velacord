use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   commands::{
      Command,
      Outcome,
      register,
   },
   discord::get as discord_get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      now,
   },
   json::Value,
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
   types::Place,
   ui::{
      Mounted,
      Shortcut,
      add_shortcut,
      toast,
   },
};
use velacord_sdk::Event;

const KEPT: usize = 200;
const FETCHED: u32 = 25;
const AGAIN_WITHIN_MS: u64 = 10_000;
const DM_GUILD: u64 = 0;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Created,
   Deleted,
   Command,
   Shortcut,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "shortcut",
      title = "Jump with Ctrl+Alt+M",
      description = "Press it again within 10 seconds to go one mention further back",
      default = true
   )]
   shortcut: bool,
   #[setting(
      key = "roles",
      title = "Count role and @everyone pings",
      description = "Also jump to messages that pinged a role you have, @everyone or @here",
      default = false
   )]
   roles:    bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Guild {
   Known(Option<u64>),
   Unknown,
}

#[derive(Clone, Debug)]
struct Mention {
   message: u64,
   channel: u64,
   guild:   Guild,
   author:  String,
   direct:  bool,
}

#[derive(Default)]
struct State {
   mentions:   Vec<Mention>,
   fetched:    bool,
   step:       usize,
   last_press: u64,
   hooks:      Vec<Subscription>,
   command:    Option<Command>,
   shortcut:   Option<Mounted>,
   roles:      bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number(value: &Value) -> Option<u64> {
   value.unsigned().or_else(|| value.text()?.trim().parse().ok())
}

fn id_at(json: &Value, key: &str) -> Option<u64> {
   number(&json.get(key)?)
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Blob(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Integer(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

fn author_name(json: &Value) -> String {
   let author = json.get("author");
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         author
            .as_ref()?
            .get(key)?
            .text()
            .filter(|name| !name.trim().is_empty())
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn add(found: Vec<Mention>) {
   STATE.with_borrow_mut(|state| {
      for mention in found {
         if !state.mentions.iter().any(|kept| kept.message == mention.message) {
            state.mentions.push(mention);
         }
      }
      state.mentions.sort_by(|a, b| b.message.cmp(&a.message));
      state.mentions.truncate(KEPT);
   });
}

async fn my_roles(guild: u64, me: u64) -> BTreeSet<u64> {
   let rows = sql(
      "SELECT CAST(v AS TEXT) FROM members WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild:020}:{me:020}")],
   )
   .await;
   rows
      .ok()
      .and_then(|rows| cell_text(rows.rows.first()?.first()))
      .and_then(|text| Value::parse(&text))
      .and_then(|member| member.get("roles"))
      .map(|roles| roles.items().iter().filter_map(number).collect())
      .unwrap_or_default()
}

fn pings_you(json: &Value, me: u64) -> bool {
   let direct = json
      .get("mentions")
      .map(|list| list.items())
      .unwrap_or_default()
      .iter()
      .any(|user| id_at(user, "id") == Some(me));
   let reply = json
      .get("referenced_message")
      .and_then(|message| message.get("author"))
      .and_then(|author| id_at(&author, "id"))
      == Some(me);
   direct || reply
}

async fn pings_your_roles(json: &Value, me: u64, guild: Option<u64>) -> bool {
   if json.get("mention_everyone").and_then(|flag| flag.boolean()) == Some(true) {
      return true;
   }
   let roles = json
      .get("mention_roles")
      .map(|list| list.items().iter().filter_map(number).collect::<Vec<_>>())
      .unwrap_or_default();
   let Some(guild) = guild.filter(|_| !roles.is_empty()) else {
      return false;
   };
   let mine = my_roles(guild, me).await;
   roles.iter().any(|role| mine.contains(role))
}

async fn created(payload: &Payload) {
   let Some(me) = current_user() else {
      return;
   };
   let (Some(message), Some(channel)) = (payload.id(), payload.channel()) else {
      return;
   };
   if payload.author().is_none_or(|author| author == me) {
      return;
   }
   let json = payload.json();
   let guild = payload.guild();
   let direct = pings_you(&json, me);
   if direct || pings_your_roles(&json, me, guild).await {
      add(vec![Mention {
         message,
         channel,
         guild: Guild::Known(guild),
         author: author_name(&json),
         direct,
      }]);
   }
}

fn deleted(payload: &Payload) {
   if let Some(message) = payload.id() {
      STATE.with_borrow_mut(|state| state.mentions.retain(|kept| kept.message != message));
   }
}

async fn fetch() {
   let Some(me) = current_user() else {
      return;
   };
   let path = format!("/users/@me/mentions?limit={FETCHED}&roles=true&everyone=true");
   let response = match discord_get(path).await {
      Ok(response) if (200..300).contains(&response.status) => response,
      Ok(response) => {
         write(Level::Warn, &format!("back-to-mention: mentions returned {}", response.status));
         return;
      },
      Err(err) => {
         write(Level::Warn, &format!("back-to-mention: mentions failed: {}", err.name()));
         return;
      },
   };
   let Some(list) = Value::parse(&response.body) else {
      write(Level::Warn, "back-to-mention: mentions were not readable");
      return;
   };
   let found = list
      .items()
      .iter()
      .filter_map(|message| {
         Some(Mention {
            message: id_at(message, "id")?,
            channel: id_at(message, "channel_id")?,
            guild:   id_at(message, "guild_id").map_or(Guild::Unknown, |guild| Guild::Known(Some(guild))),
            author:  author_name(message),
            direct:  pings_you(message, me),
         })
      })
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.fetched = true);
   add(found);
}

async fn guild_of(channel: u64) -> Result<Option<u64>, ()> {
   let stored = sql(
      "SELECT substr(k, 1, 20) FROM channels WHERE k LIKE ? LIMIT 1".to_owned(),
      vec![format!("%:{channel:020}")],
   )
   .await
   .ok()
   .and_then(|rows| cell_text(rows.rows.first()?.first()))
   .and_then(|text| text.trim().parse::<u64>().ok());
   if let Some(guild) = stored {
      return Ok((guild != DM_GUILD).then_some(guild));
   }
   let response = discord_get(format!("/channels/{channel}")).await.map_err(|_| ())?;
   if !(200..300).contains(&response.status) {
      return Err(());
   }
   let json = Value::parse(&response.body).ok_or(())?;
   Ok(id_at(&json, "guild_id"))
}

fn next_step() -> usize {
   let at = now();
   STATE.with_borrow_mut(|state| {
      state.step = if at.saturating_sub(state.last_press) < AGAIN_WITHIN_MS {
         state.step + 1
      } else {
         0
      };
      state.last_press = at;
      state.step
   })
}

fn at_step(step: usize) -> Option<Mention> {
   STATE.with_borrow(|state| {
      state
         .mentions
         .iter()
         .filter(|mention| state.roles || mention.direct)
         .nth(step)
         .cloned()
   })
}

async fn jump() {
   let step = next_step();
   let mut found = at_step(step);
   if found.is_none() && !STATE.with_borrow(|state| state.fetched) {
      fetch().await;
      found = at_step(step);
   }
   let Some(mention) = found else {
      STATE.with_borrow_mut(|state| state.last_press = 0);
      toast(if step == 0 {
         "No mentions found"
      } else {
         "No older mentions found"
      });
      return;
   };
   let guild = match mention.guild {
      Guild::Known(guild) => guild,
      Guild::Unknown => {
         if let Ok(guild) = guild_of(mention.channel).await {
            guild
         } else {
            toast("Couldn't open that mention");
            return;
         }
      },
   };
   match open_message(guild, mention.channel, mention.message) {
      Ok(()) => toast(&format!("Jumping to {}'s mention", mention.author)),
      Err(NavigationError::TooFast) => toast("One moment, still jumping"),
      Err(err) => {
         write(Level::Warn, &format!("back-to-mention: open: {}", err.name()));
         toast("Couldn't open that mention");
      },
   }
}

fn sync_shortcut(on: bool) {
   if !on {
      STATE.with_borrow_mut(|state| state.shortcut = None);
      return;
   }
   if STATE.with_borrow(|state| state.shortcut.is_some()) {
      return;
   }
   let shortcut = Shortcut {
      key:   "m".to_owned(),
      ctrl:  true,
      shift: false,
      alt:   true,
   };
   match add_shortcut(Hook::Shortcut.into(), &shortcut) {
      Ok(held) => STATE.with_borrow_mut(|state| state.shortcut = Some(held)),
      Err(err) => write(Level::Info, &format!("back-to-mention: no shortcut: {}", err.name())),
   }
}

struct BackToMention;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_read, navigation],
   settings: Options,
   description: "Adds /lastmention and Ctrl+Alt+M to jump back to the newest message that mentioned you",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for BackToMention {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for (hook, event) in [(Hook::Created, Event::MessageCreate), (Hook::Deleted, Event::MessageDelete)] {
         match subscribe(hook.into(), event.name(), all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => {
               write(
                  Level::Info,
                  &format!("back-to-mention: {} is not followed: {}", event.name(), err.name()),
               );
            },
         }
      }
      let command = register(
         Hook::Command.into(),
         "lastmention",
         "Jump to the newest message that mentioned you, run again to go further back",
         None,
      )
      .inspect_err(|err| write(Level::Info, &format!("back-to-mention: no command: {}", err.name())))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.roles = options.roles;
      });
      sync_shortcut(options.shortcut);
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      match tag {
         Hook::Created => created(payload).await,
         Hook::Deleted => deleted(payload),
         Hook::Command | Hook::Shortcut => {},
      }
   }

   async fn command(_tag: Hook, _args: String, _place: Place) -> Outcome {
      jump().await;
      Outcome::None
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if tag == Hook::Shortcut && matches!(event, UiEvent::Press) {
         jump().await;
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::Shortcut => sync_shortcut(options.shortcut),
         OptionsKey::Roles => {
            STATE.with_borrow_mut(|state| {
               state.roles = options.roles;
               state.step = 0;
               state.last_press = 0;
            });
         },
      }
   }
}
