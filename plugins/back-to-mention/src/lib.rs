use std::{
   cell::RefCell,
   collections::BTreeSet,
};

use velacord_sdk::{
   Spot,
   Tree,
   Trouble,
   app,
   commands::{
      self,
      Call,
      Command,
      Form,
   },
   events::{
      self,
      Event,
      Heard,
      Listener,
      Only,
   },
   past::{
      self,
      Cell,
   },
   rest,
   screen::{
      self,
      Keys,
      Shown,
   },
   travel,
   view,
};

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

#[derive(Clone, velacord_sdk::Options)]
struct Options {
   #[option(
      key = "shortcut",
      title = "Jump with Ctrl+Alt+M",
      about = "Press it again within 10 seconds to go one mention further back",
      usual = true
   )]
   shortcut: bool,
   #[option(
      key = "roles",
      title = "Count role and @everyone pings",
      about = "Also jump to messages that pinged a role you have, @everyone or @here",
      usual = false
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
   hooks:      Vec<Listener>,
   command:    Option<Command>,
   shortcut:   Option<Shown>,
   roles:      bool,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number(value: &Tree) -> Option<u64> {
   value
      .as_id()
      .or_else(|| value.as_text()?.trim().parse().ok())
}

fn id_at(json: &Tree, key: &str) -> Option<u64> {
   number(&json.field(key)?)
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.trim().is_empty())
}

fn author_name(json: &Tree) -> String {
   let author = json.at("author");
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| {
         author
            .as_ref()?
            .field(key)?
            .as_text()
            .filter(|name| !name.trim().is_empty())
      })
      .unwrap_or_else(|| "Someone".to_owned())
}

fn add(found: Vec<Mention>) {
   STATE.with_borrow_mut(|state| {
      for mention in found {
         if !state
            .mentions
            .iter()
            .any(|kept| kept.message == mention.message)
         {
            state.mentions.push(mention);
         }
      }
      state.mentions.sort_by(|a, b| b.message.cmp(&a.message));
      state.mentions.truncate(KEPT);
   });
}

async fn my_roles(guild: u64, me: u64) -> BTreeSet<u64> {
   let rows = past::ask(
      "SELECT CAST(v AS TEXT) FROM members WHERE k = ? LIMIT 1".to_owned(),
      vec![format!("{guild:020}:{me:020}")],
   )
   .await;
   rows
      .ok()
      .and_then(|rows| cell_text(rows.rows.first()?.first()))
      .and_then(|text| Tree::parse(&text))
      .and_then(|member| member.at("roles"))
      .map(|roles| roles.items().iter().filter_map(number).collect())
      .unwrap_or_default()
}

fn pings_you(json: &Tree, me: u64) -> bool {
   let direct = json
      .list("mentions")
      .iter()
      .any(|user| id_at(user, "id") == Some(me));
   let reply = json
      .at("referenced_message")
      .and_then(|message| message.at("author"))
      .and_then(|author| id_at(&author, "id"))
      == Some(me);
   direct || reply
}

async fn pings_your_roles(json: &Tree, me: u64, guild: Option<u64>) -> bool {
   if json.truth("mention_everyone") == Some(true) {
      return true;
   }
   let roles = json
      .at("mention_roles")
      .map(|list| list.items().iter().filter_map(number).collect::<Vec<_>>())
      .unwrap_or_default();
   let Some(guild) = guild.filter(|_| !roles.is_empty()) else {
      return false;
   };
   let mine = my_roles(guild, me).await;
   roles.iter().any(|role| mine.contains(role))
}

async fn created(payload: &Heard) {
   let Some(me) = app::me() else {
      return;
   };
   let (Some(message), Some(channel)) = (payload.id("id"), payload.channel()) else {
      return;
   };
   if payload.author().is_none_or(|author| author == me) {
      return;
   }
   let json = payload;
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

fn deleted(payload: &Heard) {
   if let Some(message) = payload.id("id") {
      STATE.with_borrow_mut(|state| state.mentions.retain(|kept| kept.message != message));
   }
}

async fn fetch() {
   let Some(me) = app::me() else {
      return;
   };
   let path = format!("/users/@me/mentions?limit={FETCHED}&roles=true&everyone=true");
   let response = match rest::get(path).await {
      Ok(response) if (200..300).contains(&response.status) => response,
      Ok(response) => {
         app::warn(&format!(
            "back-to-mention: mentions returned {}",
            response.status
         ));
         return;
      },
      Err(err) => {
         app::warn(&format!("back-to-mention: mentions failed: {}", err.name()));
         return;
      },
   };
   let Some(list) = response.body.tree() else {
      app::warn("back-to-mention: mentions were not readable");
      return;
   };
   let found = list
      .items()
      .iter()
      .filter_map(|message| {
         Some(Mention {
            message: id_at(message, "id")?,
            channel: id_at(message, "channel_id")?,
            guild:   id_at(message, "guild_id")
               .map_or(Guild::Unknown, |guild| Guild::Known(Some(guild))),
            author:  author_name(message),
            direct:  pings_you(message, me),
         })
      })
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.fetched = true);
   add(found);
}

async fn guild_of(channel: u64) -> Result<Option<u64>, ()> {
   let stored = past::ask(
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
   let response = rest::get(format!("/channels/{channel}"))
      .await
      .map_err(|_| ())?;
   if !(200..300).contains(&response.status) {
      return Err(());
   }
   let json = response.body.tree().ok_or(())?;
   Ok(id_at(&json, "guild_id"))
}

fn next_step() -> usize {
   let at = app::clock();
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
      screen::toast(if step == 0 {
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
            screen::toast("Couldn't open that mention");
            return;
         }
      },
   };
   match travel::to_message(guild, mention.channel, mention.message) {
      Ok(()) => screen::toast(&format!("Jumping to {}'s mention", mention.author)),
      Err(Trouble::TooSoon) => screen::toast("One moment, still jumping"),
      Err(err) => {
         app::warn(&format!("back-to-mention: open: {}", err.name()));
         screen::toast("Couldn't open that mention");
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
   let shortcut = Keys {
      key:   "m".to_owned(),
      ctrl:  true,
      shift: false,
      alt:   true,
   };
   match screen::shortcut(Hook::Shortcut, &shortcut) {
      Ok(held) => STATE.with_borrow_mut(|state| state.shortcut = Some(held)),
      Err(err) => app::note(&format!("back-to-mention: no shortcut: {}", err.name())),
   }
}

struct BackToMention;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Adds /lastmention and Ctrl+Alt+M to jump back to the newest message that mentioned you",
   version: "1.0.0",
   author: "Velacord",
   platform: "desktop",
   enabled: false,
)]
impl Plugin for BackToMention {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for (hook, event) in [
         (Hook::Created, Event::MessageCreate),
         (Hook::Deleted, Event::MessageDelete),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => {
               app::note(&format!(
                  "back-to-mention: {} is not followed: {}",
                  event.name(),
                  err.name()
               ));
            },
         }
      }
      let command = commands::add(
         Hook::Command,
         "lastmention",
         "Jump to the newest message that mentioned you, run again to go further back",
         None,
         &Form::Words,
      )
      .inspect_err(|err| app::note(&format!("back-to-mention: no command: {}", err.name())))
      .ok();
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.command = command;
         state.roles = options.roles;
      });
      sync_shortcut(options.shortcut);
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      match tag {
         Hook::Created => created(payload).await,
         Hook::Deleted => deleted(payload),
         Hook::Command | Hook::Shortcut => {},
      }
   }

   async fn run(_tag: Hook, _call: Call) -> commands::Answer {
      jump().await;
      commands::Answer::Nothing
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if tag == Hook::Shortcut && matches!(event, view::Touch::Pressed) {
         jump().await;
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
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
