use std::collections::HashMap;

use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   Trouble,
   app,
   events,
   events::{
      Event,
      Heard,
      Listener,
      Only,
   },
   menus,
   menus::{
      On,
      Row,
   },
   rest,
   screen,
   screen::Shown,
   view,
   view::{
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
   page:    Option<Shown>,
}

impl State {
   fn read(&mut self, voice: &Tree, server: Option<u64>, channel: Option<u64>) {
      let Some(user) = voice.id("user_id") else {
         return;
      };
      let live = voice.truth("self_stream").unwrap_or(false);
      let server = voice.guild().or(server);
      match voice.channel().or(channel) {
         Some(channel) if live => {
            self.streams.insert(user, Stream { server, channel });
         },
         _ => {
            self.streams.remove(&user);
         },
      }
   }

   fn list_from(&mut self, event: &Tree, key: &str, server: Option<u64>, channel: Option<u64>) {
      for voice in event
         .field(key)
         .map(|list| list.items())
         .unwrap_or_default()
      {
         self.read(&voice, server, channel);
      }
   }

   fn read_server(&mut self, server: &Tree) {
      let Some(id) = server.id("id") else {
         return;
      };
      if server.at("voice_states").is_none() {
         return;
      }
      self.streams.retain(|_, stream| stream.server != Some(id));
      self.list_from(server, "voice_states", Some(id), None);
   }
}

velacord_sdk::memory! {
   STATE: State;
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
      return Err("There's no picture of this stream so far");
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
      .ok_or("There's no picture of this stream so far")
}

fn show(picture: String) -> Result<Shown, Trouble> {
   let root = Node::new(
      Hook::Page.into(),
      &Part::Column(Stack::new(Gap::Small, Align::Middle)),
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
      &Part::from(Words::new(
         "This is a still picture. Open it again to get a newer one.",
         Lettering::Quiet,
      )),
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
      menus::add(
         Hook::Row,
         On::Person,
         &Row::new("Look at the Stream's Picture", "ScreenStream").asking(),
      )
      .hold()?;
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
               let server = event.guild();
               state.list_from(&event, "voice_states", server, None);
               state.list_from(&event, "updated_voice_states", server, None);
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
               let server = event.id("id");
               state.streams.retain(|_, stream| stream.server != server);
            },
            Hook::Call => state.list_from(&event, "voice_states", None, event.channel()),
            Hook::CallGone => {
               let channel = event.channel();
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
