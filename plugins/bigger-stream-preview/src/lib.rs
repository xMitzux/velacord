use std::{
   cell::RefCell,
   collections::HashMap,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   discord::get,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Action,
      Align,
      Choice,
      Component,
      Image,
      MenuAction,
      MenuTarget,
      Mounted,
      Node,
      Space,
      Stack,
      Text,
      TextStyle,
      UiError,
      add_menu_action,
      open_page,
      toast,
   },
};
use velacord_sdk::Event;

const WIDTH: u32 = 960;
const HEIGHT: u32 = 540;
const MISSING: u16 = 404;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Row,
   Page,
   One,
   Many,
   Server,
   ServerGone,
   Call,
   CallGone,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stream {
   server:  Option<u64>,
   channel: u64,
}

impl Stream {
   fn preview_path(self, user: u64) -> String {
      let channel = self.channel;
      self.server.map_or_else(
         || format!("/streams/call:{channel}:{user}/preview"),
         |server| format!("/streams/guild:{server}:{channel}:{user}/preview"),
      )
   }
}

#[derive(Default)]
struct State {
   streams: HashMap<u64, Stream>,
   hooks:   Vec<Subscription>,
   row:     Option<Action>,
   page:    Option<Mounted>,
}

impl State {
   fn read(&mut self, voice: &Value, server: Option<u64>, channel: Option<u64>) {
      let Some(user) = number(voice, "user_id") else {
         return;
      };
      let live = voice
         .get("self_stream")
         .and_then(|live| live.boolean())
         .unwrap_or(false);
      let server = number(voice, "guild_id").or(server);
      match number(voice, "channel_id").or(channel) {
         Some(channel) if live => {
            self.streams.insert(user, Stream { server, channel });
         },
         _ => {
            self.streams.remove(&user);
         },
      }
   }

   fn read_list(&mut self, event: &Value, key: &str, server: Option<u64>, channel: Option<u64>) {
      for voice in event.get(key).map(|list| list.items()).unwrap_or_default() {
         self.read(&voice, server, channel);
      }
   }

   fn read_server(&mut self, server: &Value) {
      let Some(id) = number(server, "id") else {
         return;
      };
      if server.get("voice_states").is_none() {
         return;
      }
      self.streams.retain(|_, stream| stream.server != Some(id));
      self.read_list(server, "voice_states", Some(id), None);
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number(json: &Value, key: &str) -> Option<u64> {
   json.get(key)?.unsigned()
}

fn only_unreachable(gone: &Value) -> bool {
   gone
      .get("unavailable")
      .and_then(|unavailable| unavailable.boolean())
      .unwrap_or(false)
}

async fn picture_of(user: u64, stream: Stream) -> Result<String, &'static str> {
   let answer = get(stream.preview_path(user)).await.map_err(|err| {
      write(Level::Warn, &format!("the preview didn't load: {}", err.name()));
      "The preview didn't load. Check your connection and try again"
   })?;
   if answer.status == MISSING {
      return Err("This stream has no preview yet");
   }
   if answer.status != 200 {
      write(
         Level::Warn,
         &format!("the preview didn't load, status {}", answer.status),
      );
      return Err("Discord didn't give out this preview");
   }
   Value::parse(&answer.body)
      .and_then(|answer| answer.get("url")?.text())
      .filter(|url| !url.is_empty())
      .ok_or("This stream has no preview yet")
}

fn show(picture: String) -> Result<Mounted, UiError> {
   let root = Node::create(Hook::Page.into(), &Component::Column(Stack {
      gap:   Space::Sm,
      align: Align::Center,
      wrap:  false,
   }))?;
   let image = Node::create(Hook::Page.into(), &Component::Image(Image {
      url:    picture,
      width:  WIDTH,
      height: HEIGHT,
   }))?;
   let note = Node::create(Hook::Page.into(), &Component::Text(Text {
      value: "This is a still picture. Open it again to get a newer one.".to_owned(),
      style: TextStyle::Muted,
      color: None,
   }))?;
   root.insert(&image, None);
   root.insert(&note, None);
   open_page("Stream Preview", &root)
}

struct BiggerStreamPreview;

#[velacord_sdk::plugin(
   platform: "desktop",
   grants: [gateway, discord_read],
   description: "Adds a row to the menu of people who are streaming that shows the stream's preview picture in full size (Desktop)",
   version: "1.0.1",
   author: "Velacord",
   tags: Hook,
)]
impl Plugin for BiggerStreamPreview {
   async fn init() -> Result<(), String> {
      let row = add_menu_action(Hook::Row.into(), MenuTarget::User, &MenuAction {
         row:         Choice {
            label:  "View Stream Preview".to_owned(),
            icon:   Some(Icon::Mana("ScreenStream".to_owned())),
            danger: false,
         },
         priority:    0,
         conditional: true,
         children:    Vec::new(),
      })?;
      STATE.with_borrow_mut(|state| state.row = Some(row));
      for (tag, event) in [
         (Hook::Many, Event::ReadySupplemental),
         (Hook::Many, Event::VoiceStateUpdateBatch),
         (Hook::Many, Event::PassiveUpdateV2),
         (Hook::One, Event::VoiceStateUpdate),
         (Hook::Server, Event::GuildCreate),
         (Hook::ServerGone, Event::GuildDelete),
         (Hook::Call, Event::CallCreate),
         (Hook::CallGone, Event::CallDelete),
      ] {
         let everywhere = Filter {
            channel: None,
            guild:   None,
            author:  None,
         };
         match subscribe(tag.into(), event.name(), everywhere) {
            Ok(hook) => STATE.with_borrow_mut(|state| state.hooks.push(hook)),
            Err(err) => {
               write(
                  Level::Warn,
                  &format!("{} can't be read, some streams may be missed: {}", event.name(), err.name()),
               );
            },
         }
      }
      Ok(())
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let event = payload.json();
      STATE.with_borrow_mut(|state| {
         match tag {
            Hook::One => state.read(&event, None, None),
            Hook::Many => {
               for server in event.get("guilds").map(|list| list.items()).unwrap_or_default() {
                  state.read_server(&server);
               }
               let server = number(&event, "guild_id");
               state.read_list(&event, "voice_states", server, None);
               state.read_list(&event, "updated_voice_states", server, None);
               let gone = event
                  .get("removed_voice_states")
                  .map(|list| list.items())
                  .unwrap_or_default();
               for user in gone.iter().filter_map(Value::unsigned) {
                  if state.streams.get(&user).is_some_and(|stream| stream.server == server) {
                     state.streams.remove(&user);
                  }
               }
            },
            Hook::Server => state.read_server(&event),
            Hook::ServerGone | Hook::CallGone if only_unreachable(&event) => {},
            Hook::ServerGone => {
               let server = number(&event, "id");
               state.streams.retain(|_, stream| stream.server != server);
            },
            Hook::Call => state.read_list(&event, "voice_states", None, number(&event, "channel_id")),
            Hook::CallGone => {
               let channel = number(&event, "channel_id");
               state.streams.retain(|_, stream| Some(stream.channel) != channel);
            },
            Hook::Row | Hook::Page => {},
         }
      });
   }

   fn menu_action_visible(_tag: Hook, _target: MenuTarget, user: u64) -> bool {
      STATE.with_borrow(|state| state.streams.contains_key(&user))
   }

   async fn menu_action(_tag: Hook, _child: Option<u32>, _target: MenuTarget, user: u64) {
      let Some(stream) = STATE.with_borrow(|state| state.streams.get(&user).copied()) else {
         toast("This stream has ended");
         return;
      };
      let picture = match picture_of(user, stream).await {
         Ok(picture) => picture,
         Err(reason) => {
            toast(reason);
            return;
         },
      };
      STATE.with_borrow_mut(|state| state.page = None);
      match show(picture) {
         Ok(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
         Err(err) => {
            write(Level::Warn, &format!("the preview can't be shown: {}", err.name()));
            toast("The preview can't be shown in this Discord version");
         },
      }
   }

   async fn ui_event(tag: Hook, event: UiEvent, _place: Place) {
      if tag == Hook::Page && matches!(event, UiEvent::Dismissed) {
         STATE.with_borrow_mut(|state| state.page = None);
      }
   }
}
