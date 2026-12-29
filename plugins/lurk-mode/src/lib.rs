mod cache;

use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Verdict,
   app,
   chat,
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
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen::{
      self,
   },
   store,
   typing::{
      self,
      Moment,
   },
};

const PICKED: &str = "picked";
const TOAST_GAP_MS: u64 = 4_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Typing,
   Messages,
   Reaction,
   Upload,
   Channels,
   Start,
   Stop,
   Voice,
   Send,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "servers",
      title = "Lurk in these servers",
      about = "In these servers typing, messages, reactions and voice joins are stopped",
      usual = "",
      ids = "servers"
   )]
   servers:   String,
   #[option(
      key = "typing",
      title = "Hide typing",
      about = "Nobody sees you typing in these servers",
      usual = true
   )]
   typing:    bool,
   #[option(
      key = "messages",
      title = "Stop messages and files",
      about = "Messages and uploads are not sent, so a slip of the Enter key can't give you away",
      usual = true
   )]
   messages:  bool,
   #[option(
      key = "reactions",
      title = "Stop reactions",
      about = "Reactions you click are not added",
      usual = true
   )]
   reactions: bool,
   #[option(
      key = "voice",
      title = "Stop joining voice",
      about = "Clicking a voice channel in these servers doesn't join it",
      usual = true
   )]
   voice:     bool,
   #[option(
      key = "menu",
      title = "Rows in the server menu",
      about = "Show Start lurking and Stop lurking in the right-click menu of a server",
      usual = true
   )]
   menu:      bool,
}

#[derive(Default)]
struct State {
   from_settings: BTreeSet<u64>,
   picked:        BTreeSet<u64>,
   channels:      HashMap<u64, u64>,
   last_toast:    u64,
   held:          Vec<rest::Watch>,
   hooks:         Vec<Listener>,
   rows:          Vec<Entry>,
   send:          Option<typing::Watch>,
   join:          Option<chat::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn lurking(guild: u64) -> bool {
   STATE.with_borrow(|state| state.from_settings.contains(&guild) || state.picked.contains(&guild))
}

fn lurked() -> BTreeSet<u64> {
   STATE.with_borrow(|state| state.from_settings.union(&state.picked).copied().collect())
}

fn guild_of(channel: u64) -> Option<u64> {
   STATE.with_borrow(|state| state.channels.get(&channel).copied())
}

fn quiet_toast(text: &str) {
   let show = STATE.with_borrow_mut(|state| {
      let at = app::clock();
      let show = at.saturating_sub(state.last_toast) > TOAST_GAP_MS;
      if show {
         state.last_toast = at;
      }
      show
   });
   if show {
      screen::toast(text);
   }
}

fn load_picked() -> BTreeSet<u64> {
   store::load::<Tree>(PICKED)
      .map(|list| list.items().iter().filter_map(Tree::as_id).collect())
      .unwrap_or_default()
}

fn save_picked() {
   let list = STATE.with_borrow(|state| {
      state
         .picked
         .iter()
         .map(|id| format!("\"{id}\""))
         .collect::<Vec<_>>()
         .join(",")
   });
   if let Err(err) = store::write(PICKED, &format!("[{list}]")) {
      app::warn(&format!("lurk-mode: saving servers: {}", err.name()));
   }
}

async fn load_channels() {
   let mut found = HashMap::new();
   for guild in lurked() {
      let rows = cache::rows("SELECT k FROM channels WHERE k LIKE ?", vec![format!(
         "{guild:020}:%"
      )])
      .await;
      for key in rows.iter().filter_map(|row| cache::cell_text(row.first())) {
         if let Some(channel) = key.rsplit(':').next().and_then(|id| id.parse::<u64>().ok()) {
            found.insert(channel, guild);
         }
      }
   }
   STATE.with_borrow_mut(|state| state.channels.extend(found));
}

fn row(label: &str, icon: &str) -> Row {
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

fn sync_rows(on: bool) {
   if !on {
      STATE.with_borrow_mut(|state| state.rows.clear());
      return;
   }
   if STATE.with_borrow(|state| !state.rows.is_empty()) {
      return;
   }
   let mut rows = Vec::new();
   for (hook, label) in [
      (Hook::Start, "Start lurking here"),
      (Hook::Stop, "Stop lurking here"),
   ] {
      match menus::add(hook, On::Guild, &row(label, "EyeSlash")) {
         Ok(action) => rows.push(action),
         Err(err) => app::note(&format!("lurk-mode: no server menu row: {}", err.name())),
      }
   }
   STATE.with_borrow_mut(|state| state.rows = rows);
}

fn verdict_for(channel: Option<u64>, wanted: bool, what: &str) -> Verdict {
   if !wanted {
      return Verdict::Keep;
   }
   let Some(guild) = channel.and_then(guild_of) else {
      return Verdict::Keep;
   };
   if !lurking(guild) {
      return Verdict::Keep;
   }
   if !what.is_empty() {
      quiet_toast(what);
   }
   Verdict::Drop
}

struct LurkMode;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Lets you read the servers you pick without giving yourself away by accident: stops typing, messages, reactions and voice joins there. You still show up in the member list",
   version: "1.0.2",
   warning: "Saves the IDs of the servers you pick on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LurkMode {
   async fn start() -> Result<(), String> {
      let options = Options::load();
      let routes = [
         (Hook::Typing, Method::Post, Endpoint::Typing),
         (Hook::Messages, Method::Post, Endpoint::Messages),
         (Hook::Reaction, Method::Put, Endpoint::Reaction),
         (Hook::Upload, Method::Post, Endpoint::Attachments),
      ];
      let held = routes
         .into_iter()
         .map(|(hook, method, api)| rest::hold_requests(hook, &Route::to(api).only(method)))
         .collect::<Vec<_>>();
      let all = Only::ALL;
      let mut hooks = Vec::new();
      for event in [Event::ChannelCreate.name(), "THREAD_CREATE"] {
         match events::listen(Hook::Channels, event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => app::note(&format!("lurk-mode: no {event} events: {}", err.name())),
         }
      }
      let join = match chat::watch_joins(Hook::Voice) {
         Ok(mounted) => Some(mounted),
         Err(err) => {
            app::note(&format!("lurk-mode: no voice join hook: {}", err.name()));
            None
         },
      };
      let send = typing::follow(Hook::Send, Moment::Send)?;
      STATE.with_borrow_mut(|state| {
         state.from_settings = cache::id_list(&options.servers).into_iter().collect();
         state.picked = load_picked();
         state.held = held;
         state.hooks = hooks;
         state.send = Some(send);
         state.join = join;
      });
      sync_rows(options.menu);
      load_channels().await;
      Ok(())
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let json = payload;
      let (Some(channel), Some(guild)) = (json.id("id"), json.id("guild_id")) else {
         return;
      };
      STATE.with_borrow_mut(|state| state.channels.insert(channel, guild));
   }

   fn asked(tag: Hook, request: Request, _body: &Tree) -> Verdict {
      let options = Options::load();
      match tag {
         Hook::Typing => verdict_for(request.channel, options.typing, ""),
         Hook::Messages | Hook::Upload => {
            verdict_for(
               request.channel,
               options.messages,
               "Lurk mode is on in this server, so nothing was sent",
            )
         },
         Hook::Reaction => {
            verdict_for(
               request.channel,
               options.reactions,
               "Lurk mode is on in this server, so the reaction was not added",
            )
         },
         _ => Verdict::Keep,
      }
   }

   fn before_send(_tag: Hook, _text: String, place: Spot) -> Verdict {
      let guild = place.guild.or_else(|| place.channel.and_then(guild_of));
      if guild.is_some_and(lurking) && Options::load().messages {
         quiet_toast("Lurk mode is on in this server, so nothing was sent");
         return Verdict::Drop;
      }
      Verdict::Keep
   }

   fn may_join(_tag: Hook, channel: u64) -> bool {
      if !Options::load().voice {
         return true;
      }
      if guild_of(channel).is_some_and(lurking) {
         quiet_toast("Lurk mode is on in this server, so you stayed out of voice");
         return false;
      }
      true
   }

   fn row_fits(tag: Hook, _target: On, id: u64) -> bool {
      let on = STATE.with_borrow(|state| state.picked.contains(&id));
      match tag {
         Hook::Start => !lurking(id),
         Hook::Stop => on,
         _ => false,
      }
   }

   async fn row_chosen(tag: Hook, _child: Option<u32>, _target: On, id: u64) {
      match tag {
         Hook::Start => {
            STATE.with_borrow_mut(|state| state.picked.insert(id));
            save_picked();
            load_channels().await;
            screen::toast("Lurking here now. Typing, messages, reactions and voice joins stay off");
         },
         Hook::Stop => {
            STATE.with_borrow_mut(|state| state.picked.remove(&id));
            save_picked();
            if lurking(id) {
               screen::toast("This server is still picked in the plugin settings");
            } else {
               screen::toast("Stopped lurking here");
            }
         },
         _ => {},
      }
   }

   async fn changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::Servers => {
            STATE.with_borrow_mut(|state| {
               state.from_settings = cache::id_list(&options.servers).into_iter().collect()
            });
            load_channels().await;
         },
         OptionsKey::Menu => sync_rows(options.menu),
         _ => {},
      }
   }
}
