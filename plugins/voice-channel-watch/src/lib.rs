use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
      HashSet,
   },
};

use velacord_sdk::{
   Icon,
   Tree,
   app::{
      self,
      Level,
   },
   data,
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
const COOLDOWN_MS: u64 = 120_000;
const VOICE: i64 = 2;
const STAGE: i64 = 13;

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "only_empty",
      title = "Only when the channel was empty",
      about = "Only notify when someone joins a watched channel nobody else was in",
      usual = false
   )]
   only_empty: bool,
   #[option(
      key = "channels",
      title = "Watched voice channels",
      about = "Voice channel IDs separated by commas. You can also right-click a voice channel and pick Watch this voice channel",
      usual = "",
      ids = "channels"
   )]
   channels:   String,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Voice,
   Batch,
   Passive,
   Ready,
   Seed,
   GuildGone,
   Channel,
   ChannelGone,
   Watch,
   Unwatch,
}

#[derive(Clone, Copy)]
struct Spot {
   guild:   u64,
   channel: u64,
}

#[derive(Default)]
struct State {
   hooks:          Vec<Listener>,
   menus:          Vec<Entry>,
   picked:         BTreeSet<u64>,
   listed:         BTreeSet<u64>,
   only_empty:     bool,
   live:           HashMap<u64, Spot>,
   seeded:         HashSet<u64>,
   voice_channels: HashSet<u64>,
   last_alert:     HashMap<(u64, u64), u64>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

struct Joined {
   user:    u64,
   guild:   u64,
   channel: u64,
   avatar:  Option<String>,
   name:    Option<String>,
}

fn id(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn text(json: &Tree, key: &str) -> Option<String> {
   json.field(key)?.as_text().filter(|text| !text.is_empty())
}

fn ids_in(text: &str) -> BTreeSet<u64> {
   text
      .split(|letter: char| letter == ',' || letter.is_whitespace())
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn load_picked() -> BTreeSet<u64> {
   store::load::<Tree>(PICKED_KEY)
      .map(|list| {
         list
            .items()
            .iter()
            .filter_map(|item| item.as_id())
            .collect()
      })
      .unwrap_or_default()
}

fn save_picked(picked: &BTreeSet<u64>) {
   let list = picked
      .iter()
      .map(|id| format!("\"{id}\""))
      .collect::<Vec<_>>()
      .join(",");
   if let Err(err) = store::write(PICKED_KEY, &format!("[{list}]")) {
      app::warn(&format!("saving watched channels: {}", err.name()));
      screen::toast("Couldn't save the watched channels");
   }
}

fn use_options(options: &Options) {
   let listed = ids_in(&options.channels);
   let only_empty = options.only_empty;
   STATE.with_borrow_mut(|state| {
      state.listed = listed;
      state.only_empty = only_empty;
   });
}

fn watched(channel: u64) -> bool {
   STATE.with_borrow(|state| state.picked.contains(&channel) || state.listed.contains(&channel))
}

fn apply(
   json: &Tree,
   user: u64,
   guild: Option<u64>,
   channel: Option<u64>,
   seeding: bool,
) -> Option<Joined> {
   let guild = guild?;
   let me = app::me();
   let at = app::clock();
   STATE.with_borrow_mut(|state| {
      if let Some(channel) = channel {
         state.voice_channels.insert(channel);
      }
      let before = match channel {
         Some(channel) => state.live.insert(user, Spot { guild, channel }),
         None => state.live.remove(&user),
      };
      let channel = channel?;
      if seeding || Some(user) == me || before.is_some_and(|spot| spot.channel == channel) {
         return None;
      }
      if before.is_none() && !state.seeded.contains(&guild) {
         return None;
      }
      if !(state.picked.contains(&channel) || state.listed.contains(&channel)) {
         return None;
      }
      if state.only_empty {
         let others = state
            .live
            .iter()
            .filter(|(other, spot)| **other != user && spot.channel == channel)
            .count();
         if others > 0 {
            return None;
         }
      }
      let key = (user, channel);
      if state
         .last_alert
         .get(&key)
         .is_some_and(|last| at.saturating_sub(*last) < COOLDOWN_MS)
      {
         return None;
      }
      state.last_alert.insert(key, at);
      state
         .last_alert
         .retain(|_, last| at.saturating_sub(*last) < COOLDOWN_MS);
      let member_user = json.at("member").and_then(|member| member.at("user"));
      let avatar = member_user
         .as_ref()
         .and_then(|person| text(person, "avatar"))
         .map(|hash| format!("https://cdn.discordapp.com/avatars/{user}/{hash}.png?size=128"));
      let name = json.at("member").and_then(|member| {
         text(&member, "nick").or_else(|| {
            member.at("user").and_then(|person| {
               text(&person, "global_name").or_else(|| text(&person, "username"))
            })
         })
      });
      Some(Joined {
         user,
         guild,
         channel,
         avatar,
         name,
      })
   })
}

fn collect(json: &Tree, guild: Option<u64>, found: &mut Vec<(Tree, Option<u64>)>) {
   match json.sort() {
      data::Kind::List => {
         for item in json.items() {
            collect(&item, guild, found);
         }
      },
      data::Kind::Object => {
         let guild = id(json, "guild_id").or(guild);
         if json.at("user_id").is_some() {
            if let Some(state) = json.at("") {
               found.push((state, guild));
            }
            return;
         }
         let inner = id(json, "id").or(guild);
         for key in ["voice_states", "guilds"] {
            if let Some(list) = json.field(key) {
               collect(&list, if key == "guilds" { None } else { inner }, found);
            }
         }
      },
      _ => {},
   }
}

fn learn_channels(json: &Tree) {
   let mut voice = Vec::new();
   let mut others = Vec::new();
   let mut look = |channel: &Tree| {
      if let Some(channel_id) = id(channel, "id") {
         match channel.whole("type") {
            Some(VOICE | STAGE) => voice.push(channel_id),
            Some(_) => others.push(channel_id),
            None => {},
         }
      }
   };
   if json.at("type").is_some() && json.at("channels").is_none() {
      look(json);
   }
   for guild in json.list("guilds").iter().chain(std::iter::once(json)) {
      for channel in guild.list("channels") {
         look(&channel);
      }
   }
   STATE.with_borrow_mut(|state| {
      for channel in others {
         state.voice_channels.remove(&channel);
      }
      state.voice_channels.extend(voice);
   });
}

fn seed(json: &Tree) {
   let mut guilds = Vec::new();
   if let Some(list) = json.at("guilds") {
      guilds.extend(list.items().iter().filter_map(|guild| id(guild, "id")));
   } else if let Some(guild) = id(json, "id") {
      guilds.push(guild);
   }
   let mut found = Vec::new();
   collect(json, None, &mut found);
   for (state, guild) in &found {
      if let Some(user) = id(state, "user_id") {
         let _ = apply(state, user, *guild, id(state, "channel_id"), true);
      }
   }
   STATE.with_borrow_mut(|state| state.seeded.extend(guilds));
   learn_channels(json);
}

fn cell_text(cell: Option<&Cell>) -> Option<String> {
   match cell? {
      Cell::Text(text) => Some(text.clone()),
      Cell::Bytes(bytes) => String::from_utf8(bytes.clone()).ok(),
      Cell::Whole(number) => Some(number.to_string()),
      _ => None,
   }
   .filter(|text| !text.is_empty())
}

async fn first_row(query: &str, args: Vec<String>) -> Vec<Cell> {
   match past::ask(query.to_owned(), args).await {
      Ok(found) => found.rows.into_iter().next().unwrap_or_default(),
      Err(err) => {
         app::log(Level::Debug, &format!("reading the cache: {err}"));
         Vec::new()
      },
   }
}

async fn channel_name(channel: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.name') FROM channels WHERE k LIKE ? LIMIT 1",
      vec![format!("%:{channel:020}")],
   )
   .await;
   cell_text(row.first())
}

async fn guild_name(guild: u64) -> Option<String> {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.properties.name'), json_extract(CAST(v AS TEXT), '$.name') FROM guilds WHERE k = ? LIMIT 1",
      vec![format!("{guild:020}")],
   )
   .await;
   cell_text(row.first()).or_else(|| cell_text(row.get(1)))
}

async fn announce(joined: Joined) {
   let row = first_row(
      "SELECT json_extract(CAST(v AS TEXT), '$.global_name'), json_extract(CAST(v AS TEXT), '$.username'), json_extract(CAST(v AS TEXT), '$.avatar') FROM users WHERE k = ? LIMIT 1",
      vec![format!("{:020}", joined.user)],
   )
   .await;
   let name = joined
      .name
      .or_else(|| cell_text(row.first()))
      .or_else(|| cell_text(row.get(1)))
      .unwrap_or_else(|| "Someone".to_owned());
   let avatar = joined.avatar.or_else(|| {
      cell_text(row.get(2)).map(|hash| {
         format!(
            "https://cdn.discordapp.com/avatars/{}/{hash}.png?size=128",
            joined.user
         )
      })
   });
   let place = channel_name(joined.channel)
      .await
      .unwrap_or_else(|| "a voice channel you watch".to_owned());
   let title = format!("{name} joined {place}");
   let body = guild_name(joined.guild)
      .await
      .map(|server| format!("In {server}"));
   match avatar {
      Some(url) => {
         screen::notify(
            &Note::new(&title, body.as_deref().unwrap_or_default())
               .with(&url, PictureShape::Circle),
         )
      },
      None => screen::notify(&Note::new(&title, body.as_deref().unwrap_or_default())),
   }
}

async fn handle(json: &Tree, guild: Option<u64>) {
   let Some(user) = id(json, "user_id") else {
      return;
   };
   if let Some(joined) = apply(json, user, guild, id(json, "channel_id"), false) {
      announce(joined).await;
   }
}

async fn load_voice_channels() {
   let rows = match past::ask(
      "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.type') IN (2, 13)".to_owned(),
      Vec::new(),
   )
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::note(&format!("voice channels from the cache: {err}"));
         return;
      },
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| {
         cell_text(row.first())?
            .rsplit(':')
            .next()?
            .parse::<u64>()
            .ok()
      })
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.voice_channels.extend(found));
}

fn menu_row(label: &str, icon: &str) -> Row {
   Row {
      face:       Choice {
         label:  label.to_owned(),
         icon:   Some(Icon::Named(icon.to_owned())),
         danger: false,
      },
      order:      0,
      asks_first: true,
      children:   Vec::new(),
   }
}

struct VoiceChannelWatch;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Notifies you when someone joins a voice channel you chose to watch",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for VoiceChannelWatch {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      let mut hooks = vec![
         events::listen(Hook::Voice, Event::VoiceStateUpdate, all).map_err(|_| {
            "This Discord version doesn't share voice updates with plugins".to_owned()
         })?,
      ];
      for (hook, event) in [
         (Hook::Batch, Event::VoiceStateUpdateBatch.name()),
         (Hook::Passive, Event::PassiveUpdateV2.name()),
         (Hook::Ready, Event::Ready.name()),
         (Hook::Seed, Event::ReadySupplemental.name()),
         (Hook::Seed, Event::GuildCreate.name()),
         (Hook::GuildGone, Event::GuildDelete.name()),
         (Hook::Channel, Event::ChannelCreate.name()),
         (Hook::Channel, Event::ChannelUpdate.name()),
         (Hook::ChannelGone, Event::ChannelDelete.name()),
      ] {
         match events::listen(hook, event, all) {
            Ok(subscription) => hooks.push(subscription),
            Err(err) => app::note(&format!("{event} is not followed: {err:?}")),
         }
      }
      let mut menus = Vec::new();
      for (hook, row) in [
         (Hook::Watch, menu_row("Watch this voice channel", "Bell")),
         (
            Hook::Unwatch,
            menu_row("Stop watching this voice channel", "BellSlash"),
         ),
      ] {
         match menus::add(hook, On::Channel, &row) {
            Ok(action) => menus.push(action),
            Err(err) => app::note(&format!("no channel menu row: {}", err.name())),
         }
      }
      let picked = load_picked();
      use_options(&Options::load());
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.menus = menus;
         state.picked = picked;
      });
      load_voice_channels().await;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Voice => {
            let guild = id(&json, "guild_id");
            handle(&json, guild).await;
         },
         Hook::Batch => {
            let mut found = Vec::new();
            collect(&json, None, &mut found);
            for (state, guild) in &found {
               handle(state, *guild).await;
            }
         },
         Hook::Passive => {
            let guild = id(&json, "guild_id");
            for state in json.list("updated_voice_states") {
               handle(&state, guild).await;
            }
            let removed = json
               .list("removed_voice_states")
               .iter()
               .filter_map(|user| user.as_id())
               .collect::<Vec<_>>();
            STATE.with_borrow_mut(|state| {
               for user in removed {
                  if state
                     .live
                     .get(&user)
                     .is_some_and(|spot| Some(spot.guild) == guild)
                  {
                     state.live.remove(&user);
                  }
               }
            });
         },
         Hook::Ready => {
            STATE.with_borrow_mut(|state| {
               state.live.clear();
               state.seeded.clear();
            });
            seed(&json);
         },
         Hook::Seed => seed(&json),
         Hook::GuildGone => {
            let gone = json.truth("unavailable") != Some(true);
            if let Some(guild) = id(&json, "id").filter(|_| gone) {
               STATE.with_borrow_mut(|state| {
                  state.live.retain(|_, spot| spot.guild != guild);
                  state.seeded.remove(&guild);
               });
            }
         },
         Hook::Channel => learn_channels(&json),
         Hook::ChannelGone => {
            if let Some(channel) = id(&json, "id") {
               STATE.with_borrow_mut(|state| state.voice_channels.remove(&channel));
            }
         },
         Hook::Watch | Hook::Unwatch => {},
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      use_options(&options);
   }

   fn row_fits(tag: Hook, _target: On, id: u64) -> bool {
      let voice = STATE.with_borrow(|state| state.voice_channels.contains(&id));
      if !voice {
         return false;
      }
      match tag {
         Hook::Watch => !watched(id),
         Hook::Unwatch => watched(id),
         _ => false,
      }
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      let name = channel_name(id)
         .await
         .unwrap_or_else(|| "this channel".to_owned());
      match tag {
         Hook::Watch => {
            STATE.with_borrow_mut(|state| {
               state.picked.insert(id);
               save_picked(&state.picked);
            });
            screen::toast(&format!(
               "You will get a notification when someone joins {name}"
            ));
         },
         Hook::Unwatch => {
            if STATE.with_borrow(|state| state.listed.contains(&id)) {
               screen::toast(
                  "This channel is in the plugin settings. Remove it there to stop watching",
               );
               return;
            }
            STATE.with_borrow_mut(|state| {
               state.picked.remove(&id);
               save_picked(&state.picked);
            });
            screen::toast(&format!("Stopped watching {name}"));
         },
         _ => {},
      }
   }
}
