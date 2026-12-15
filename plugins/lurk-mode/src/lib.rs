mod cache;

use std::{
   cell::RefCell,
   collections::{
      BTreeSet,
      HashMap,
   },
};

use exports::velacord::plugin::{
   discord_write_handler::RequestVerdict,
   messages_handler::Verdict,
   voice_join_handler::Verdict as JoinVerdict,
};
use velacord::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::now,
   json::Value,
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   storage,
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Choice,
      MenuAction,
      MenuTarget,
      Mounted,
      add_menu_action,
      hook_voice_join_requests,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "servers",
      title = "Lurk in these servers",
      description = "In these servers typing, messages, reactions and voice joins are stopped",
      default = "",
      ids = "servers"
   )]
   servers:   String,
   #[setting(
      key = "typing",
      title = "Hide typing",
      description = "Nobody sees you typing in these servers",
      default = true
   )]
   typing:    bool,
   #[setting(
      key = "messages",
      title = "Stop messages and files",
      description = "Messages and uploads are not sent, so a slip of the Enter key can't give you away",
      default = true
   )]
   messages:  bool,
   #[setting(
      key = "reactions",
      title = "Stop reactions",
      description = "Reactions you click are not added",
      default = true
   )]
   reactions: bool,
   #[setting(
      key = "voice",
      title = "Stop joining voice",
      description = "Clicking a voice channel in these servers doesn't join it",
      default = true
   )]
   voice:     bool,
   #[setting(
      key = "menu",
      title = "Rows in the server menu",
      description = "Show Start lurking and Stop lurking in the right-click menu of a server",
      default = true
   )]
   menu:      bool,
}

#[derive(Default)]
struct State {
   from_settings: BTreeSet<u64>,
   picked:        BTreeSet<u64>,
   channels:      HashMap<u64, u64>,
   last_toast:    u64,
   held:          Vec<Interceptor>,
   hooks:         Vec<Subscription>,
   rows:          Vec<Action>,
   send:          Option<SendHook>,
   join:          Option<Mounted>,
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
      let at = now();
      let show = at.saturating_sub(state.last_toast) > TOAST_GAP_MS;
      if show {
         state.last_toast = at;
      }
      show
   });
   if show {
      toast(text);
   }
}

fn load_picked() -> BTreeSet<u64> {
   storage::get(PICKED)
      .and_then(|text| Value::parse(&text))
      .map(|list| list.items().iter().filter_map(Value::unsigned).collect())
      .unwrap_or_default()
}

fn save_picked() {
   let list = STATE.with_borrow(|state| state.picked.iter().map(|id| format!("\"{id}\"")).collect::<Vec<_>>().join(","));
   if let Err(err) = storage::set(PICKED, &format!("[{list}]")) {
      write(Level::Warn, &format!("lurk-mode: saving servers: {}", err.name()));
   }
}

async fn load_channels() {
   let mut found = HashMap::new();
   for guild in lurked() {
      let rows = cache::rows("SELECT k FROM channels WHERE k LIKE ?", vec![format!("{guild:020}:%")]).await;
      for key in rows.iter().filter_map(|row| cache::cell_text(row.first())) {
         if let Some(channel) = key.rsplit(':').next().and_then(|id| id.parse::<u64>().ok()) {
            found.insert(channel, guild);
         }
      }
   }
   STATE.with_borrow_mut(|state| state.channels.extend(found));
}

fn row(label: &str, icon: &str) -> MenuAction {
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

fn sync_rows(on: bool) {
   if !on {
      STATE.with_borrow_mut(|state| state.rows.clear());
      return;
   }
   if STATE.with_borrow(|state| !state.rows.is_empty()) {
      return;
   }
   let mut rows = Vec::new();
   for (hook, label) in [(Hook::Start, "Start lurking here"), (Hook::Stop, "Stop lurking here")] {
      match add_menu_action(hook.into(), MenuTarget::Guild, &row(label, "EyeSlash")) {
         Ok(action) => rows.push(action),
         Err(err) => write(Level::Info, &format!("lurk-mode: no server menu row: {}", err.name())),
      }
   }
   STATE.with_borrow_mut(|state| state.rows = rows);
}

fn verdict_for(channel: Option<u64>, wanted: bool, what: &str) -> RequestVerdict {
   if !wanted {
      return RequestVerdict::Keep;
   }
   let Some(guild) = channel.and_then(guild_of) else {
      return RequestVerdict::Keep;
   };
   if !lurking(guild) {
      return RequestVerdict::Keep;
   }
   if !what.is_empty() {
      quiet_toast(what);
   }
   RequestVerdict::Drop
}

struct LurkMode;

#[velacord_sdk::plugin(
   tags: Hook,
   grants: [gateway, discord_write, messages],
   settings: Options,
   description: "Lets you read the servers you pick without giving yourself away by accident: stops typing, messages, reactions and voice joins there. You still show up in the member list",
   version: "1.0.2",
   warning: "Saves the IDs of the servers you pick on this PC",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for LurkMode {
   async fn init() -> Result<(), String> {
      let options = Options::load();
      let routes = [
         (Hook::Typing, Method::Post, Api::Typing),
         (Hook::Messages, Method::Post, Api::Messages),
         (Hook::Reaction, Method::Put, Api::Reaction),
         (Hook::Upload, Method::Post, Api::Attachments),
      ];
      let held = routes
         .into_iter()
         .map(|(hook, method, api)| {
            intercept_requests(hook.into(), &Route {
               method:   Some(method),
               endpoint: api.into(),
            })
         })
         .collect::<Vec<_>>();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for event in [Event::ChannelCreate.name(), "THREAD_CREATE"] {
         match subscribe(Hook::Channels.into(), event, all) {
            Ok(hook) => hooks.push(hook),
            Err(err) => write(Level::Info, &format!("lurk-mode: no {event} events: {}", err.name())),
         }
      }
      let join = match hook_voice_join_requests(Hook::Voice.into()) {
         Ok(mounted) => Some(mounted),
         Err(err) => {
            write(Level::Info, &format!("lurk-mode: no voice join hook: {}", err.name()));
            None
         },
      };
      STATE.with_borrow_mut(|state| {
         state.from_settings = cache::id_list(&options.servers).into_iter().collect();
         state.picked = load_picked();
         state.held = held;
         state.hooks = hooks;
         state.send = Some(hook_send(Hook::Send.into()));
         state.join = join;
      });
      sync_rows(options.menu);
      load_channels().await;
      Ok(())
   }

   async fn gateway_event(_tag: Hook, payload: &Payload) {
      let json = payload.json();
      let (Some(channel), Some(guild)) = (
         json.get("id").and_then(|id| id.unsigned()),
         json.get("guild_id").and_then(|id| id.unsigned()),
      ) else {
         return;
      };
      STATE.with_borrow_mut(|state| state.channels.insert(channel, guild));
   }

   fn discord_request(tag: Hook, request: Request, _body: &Body) -> RequestVerdict {
      let options = Options::load();
      match tag {
         Hook::Typing => verdict_for(request.channel, options.typing, ""),
         Hook::Messages | Hook::Upload => {
            verdict_for(request.channel, options.messages, "Lurk mode is on in this server, so nothing was sent")
         },
         Hook::Reaction => verdict_for(request.channel, options.reactions, "Lurk mode is on in this server, so the reaction was not added"),
         _ => RequestVerdict::Keep,
      }
   }

   fn send(_tag: Hook, _text: String, place: Place) -> Verdict {
      let guild = place.guild.or_else(|| place.channel.and_then(guild_of));
      if guild.is_some_and(lurking) && Options::load().messages {
         quiet_toast("Lurk mode is on in this server, so nothing was sent");
         return Verdict::Drop;
      }
      Verdict::Keep
   }

   fn voice_join_requested(_tag: Hook, channel: u64) -> JoinVerdict {
      if !Options::load().voice {
         return JoinVerdict::Keep;
      }
      if guild_of(channel).is_some_and(lurking) {
         quiet_toast("Lurk mode is on in this server, so you stayed out of voice");
         return JoinVerdict::Drop;
      }
      JoinVerdict::Keep
   }

   fn menu_action_visible(tag: Hook, _target: MenuTarget, id: u64) -> bool {
      let on = STATE.with_borrow(|state| state.picked.contains(&id));
      match tag {
         Hook::Start => !lurking(id),
         Hook::Stop => on,
         _ => false,
      }
   }

   async fn menu_action(tag: Hook, _child: Option<u32>, _target: MenuTarget, id: u64) {
      match tag {
         Hook::Start => {
            STATE.with_borrow_mut(|state| state.picked.insert(id));
            save_picked();
            load_channels().await;
            toast("Lurking here now. Typing, messages, reactions and voice joins stay off");
         },
         Hook::Stop => {
            STATE.with_borrow_mut(|state| state.picked.remove(&id));
            save_picked();
            if lurking(id) {
               toast("This server is still picked in the plugin settings");
            } else {
               toast("Stopped lurking here");
            }
         },
         _ => {},
      }
   }

   async fn setting_changed(key: OptionsKey, options: Options) {
      match key {
         OptionsKey::Servers => {
            STATE.with_borrow_mut(|state| state.from_settings = cache::id_list(&options.servers).into_iter().collect());
            load_channels().await;
         },
         OptionsKey::Menu => sync_rows(options.menu),
         _ => {},
      }
   }
}
