use std::{
   cell::RefCell,
   collections::HashMap,
};

use velacord_sdk::{
   Icon,
   Spot,
   Tree,
   Trouble,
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
   rest,
   screen::{
      self,
      Shown,
   },
   view::{
      self,
      Align,
      Gap,
      Lettering,
      Node,
      Part,
      Picture,
      Stack,
      Words,
   },
};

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
   hooks:   Vec<Listener>,
   row:     Option<Entry>,
   page:    Option<Shown>,
}

impl State {
   fn read(&mut self, voice: &Tree, server: Option<u64>, channel: Option<u64>) {
      let Some(user) = number(voice, "user_id") else {
         return;
      };
      let live = voice.truth("self_stream").unwrap_or(false);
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

   fn read_list(&mut self, event: &Tree, key: &str, server: Option<u64>, channel: Option<u64>) {
      for voice in event
         .field(key)
         .map(|list| list.items())
         .unwrap_or_default()
      {
         self.read(&voice, server, channel);
      }
   }

   fn read_server(&mut self, server: &Tree) {
      let Some(id) = number(server, "id") else {
         return;
      };
      if server.at("voice_states").is_none() {
         return;
      }
      self.streams.retain(|_, stream| stream.server != Some(id));
      self.read_list(server, "voice_states", Some(id), None);
   }
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn number(json: &Tree, key: &str) -> Option<u64> {
   json.field(key)?.as_id()
}

fn only_unreachable(gone: &Tree) -> bool {
   gone.truth("unavailable").unwrap_or(false)
}

async fn picture_of(user: u64, stream: Stream) -> Result<String, &'static str> {
   let answer = rest::get(stream.preview_path(user)).await.map_err(|err| {
      app::warn(&format!("the preview didn't load: {}", err.name()));
      "The preview didn't load. Check your connection and try again"
   })?;
   if answer.status == MISSING {
      return Err("This stream has no preview yet");
   }
   if answer.status != 200 {
      app::warn(&format!(
         "the preview didn't load, status {}",
         answer.status
      ));
      return Err("Discord didn't give out this preview");
   }
   answer
      .body
      .tree()
      .and_then(|answer| answer.text("url"))
      .filter(|url| !url.is_empty())
      .ok_or("This stream has no preview yet")
}

fn show(picture: String) -> Result<Shown, Trouble> {
   let root = Node::new(
      Hook::Page.into(),
      &Part::Column(Stack {
         gap:   Gap::Small,
         align: Align::Middle,
         wraps: false,
      }),
   )?;
   let image = Node::new(
      Hook::Page.into(),
      &Part::Picture(Picture {
         url:    picture,
         width:  WIDTH,
         height: HEIGHT,
      }),
   )?;
   let note = Node::new(
      Hook::Page.into(),
      &Part::Words(Words {
         text:      "This is a still picture. Open it again to get a newer one.".to_owned(),
         lettering: Lettering::Quiet,
         color:     None,
      }),
   )?;
   root.put(&image, None);
   root.put(&note, None);
   screen::open_page("Stream Preview", &root)
}

struct BiggerStreamPreview;

#[velacord_sdk::plugin(
   platform: "desktop",
   description: "Adds a row to the menu of people who are streaming that shows the stream's preview picture in full size (Desktop)",
   version: "1.0.2",
   author: "Velacord",
   tags: Hook,
)]
impl Plugin for BiggerStreamPreview {
   async fn start() -> Result<(), String> {
      let row = menus::add(Hook::Row, On::Person, &Row {
         face:       Choice {
            label:  "View Stream Preview".to_owned(),
            icon:   Some(Icon::Named("ScreenStream".to_owned())),
            danger: false,
         },
         order:      0,
         asks_first: true,
         children:   Vec::new(),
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
         let everywhere = Only::ALL;
         match events::listen(tag, event, everywhere) {
            Ok(hook) => STATE.with_borrow_mut(|state| state.hooks.push(hook)),
            Err(err) => {
               app::warn(&format!(
                  "{} can't be read, some streams may be missed: {}",
                  event.name(),
                  err.name()
               ));
            },
         }
      }
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let event = payload;
      STATE.with_borrow_mut(|state| {
         match tag {
            Hook::One => state.read(&event, None, None),
            Hook::Many => {
               for server in event.list("guilds") {
                  state.read_server(&server);
               }
               let server = number(&event, "guild_id");
               state.read_list(&event, "voice_states", server, None);
               state.read_list(&event, "updated_voice_states", server, None);
               let gone = event.list("removed_voice_states");
               for user in gone.iter().filter_map(Tree::as_id) {
                  if state
                     .streams
                     .get(&user)
                     .is_some_and(|stream| stream.server == server)
                  {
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
            Hook::Call => {
               state.read_list(&event, "voice_states", None, number(&event, "channel_id"))
            },
            Hook::CallGone => {
               let channel = number(&event, "channel_id");
               state
                  .streams
                  .retain(|_, stream| Some(stream.channel) != channel);
            },
            Hook::Row | Hook::Page => {},
         }
      });
   }

   fn row_fits(_tag: Hook, _target: On, user: u64) -> bool {
      STATE.with_borrow(|state| state.streams.contains_key(&user))
   }

   async fn row_chosen(_tag: Hook, _child: Option<u32>, _target: On, user: u64) {
      let Some(stream) = STATE.with_borrow(|state| state.streams.get(&user).copied()) else {
         screen::toast("This stream has ended");
         return;
      };
      let picture = match picture_of(user, stream).await {
         Ok(picture) => picture,
         Err(reason) => {
            screen::toast(reason);
            return;
         },
      };
      STATE.with_borrow_mut(|state| state.page = None);
      match show(picture) {
         Ok(page) => STATE.with_borrow_mut(|state| state.page = Some(page)),
         Err(err) => {
            app::warn(&format!("the preview can't be shown: {}", err.name()));
            screen::toast("The preview can't be shown in this Discord version");
         },
      }
   }

   async fn touched(tag: Hook, event: view::Touch, _place: Spot) {
      if tag == Hook::Page && matches!(event, view::Touch::Closed) {
         STATE.with_borrow_mut(|state| state.page = None);
      }
   }
}
