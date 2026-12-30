mod picture;

use velacord_sdk::{
   FromJson as _,
   Hold,
   Spot,
   Tree,
   Trouble,
   Verdict,
   app,
   events,
   events::{
      Heard,
      Only,
   },
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   screen::{
      Dialog,
      DialogSize,
      Fixed,
      Fixture,
      Shown,
      Slot,
   },
   share,
   stay,
   store,
   tweaks,
   tweaks::{
      Dial,
      Kept,
   },
   view::{
      Align,
      Button,
      ButtonLook,
      Gap,
      Input,
      InputLook,
      Lettering,
      Node,
      Offer,
      Part,
      Pick,
      Picture,
      Stack,
      Touch,
      Words,
   },
};

const STREAM_CREATE: &str = "STREAM_CREATE";
const STREAM_DELETE: &str = "STREAM_DELETE";
const STORE: &str = "profiles";
const FRONT_WINDOW: &str = "window";
const DISCORD: &str = "discord";
const COUNTDOWN_MS: u32 = 4_000;
const MOST_PROFILES: usize = 20;
const LETTERS_IN_NAME: usize = 40;
const PICTURE_WIDTH: u32 = 320;
const PICTURE_HEIGHT: u32 = 180;
const PICTURE_FIELD: &str = "thumbnail";
const CODECS: [(&str, &str); 5] = [
   ("AV1", "AV1"),
   ("H265", "H.265"),
   ("H264", "H.264"),
   ("VP9", "VP9"),
   ("VP8", "VP8"),
];
const PANEL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="12" rx="2"/><path d="M8 20h8M12 16v4M9 10h6M9 8v4M15 8v4"/></svg>"#;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Part,
   Gateway,
   Preview,
   Open,
   Window,
   Pick,
   Name,
   New,
   Delete,
   Share,
   First,
   Second,
   Stream,
   Choose,
   Link,
   Remove,
   Load,
}

#[derive(Clone, velacord_sdk::ToJson, velacord_sdk::FromJson)]
struct Profile {
   name:    String,
   share:   String,
   first:   String,
   second:  String,
   picture: Option<String>,
}

#[derive(Clone, velacord_sdk::ToJson, velacord_sdk::FromJson)]
struct Store {
   picked:   u32,
   profiles: Vec<Profile>,
}

impl Profile {
   fn fresh(name: String) -> Self {
      Self {
         name,
         share: "1".to_owned(),
         first: DISCORD.to_owned(),
         second: DISCORD.to_owned(),
         picture: None,
      }
   }
}

impl Default for Store {
   fn default() -> Self {
      Self {
         picked:   0,
         profiles: vec![Profile::fresh("My stream".to_owned())],
      }
   }
}

impl Store {
   fn load() -> Self {
      let mut store = store::load::<Tree>(STORE)
         .and_then(|tree| Self::from_tree(&tree))
         .filter(|store| !store.profiles.is_empty())
         .unwrap_or_default();
      if store.at() >= store.profiles.len() {
         store.picked = 0;
      }
      store
   }

   fn at(&self) -> usize {
      usize::try_from(self.picked).unwrap_or(0)
   }

   fn profile(&self) -> Option<&Profile> {
      self.profiles.get(self.at())
   }

   fn picture(&self) -> Option<&str> {
      self.profile()?.picture.as_deref()
   }

   fn pictures(&self) -> Vec<&str> {
      let profiles = self.profiles.iter();
      profiles
         .filter_map(|profile| profile.picture.as_deref())
         .collect()
   }
}

struct Window {
   pick:     Node,
   name:     Node,
   changes:  Node,
   delete:   Node,
   share:    Node,
   first:    Node,
   second:   Node,
   backup:   Node,
   root:     Node,
   heading:  Node,
   shown:    Node,
   picture:  Option<(String, Node)>,
   remove:   Node,
   link:     Node,
   below:    Node,
   load:     Node,
   status:   Node,
   stream:   Node,
   _parts:   Vec<Node>,
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   store:  Store,
   window: Option<Window>,
   codec:  Option<(String, Kept)>,
   stream: Option<String>,
   given:  Option<String>,
   link:   String,
}

velacord_sdk::memory! {
   static BUTTON: Fixture = Fixture::new(Slot::AccountActions, Hook::Open as u32);
   STATE: State;
   STARTING: Cell<bool>;
}

fn warn(text: &str) {
   app::warn(&format!("stream-panel: {text}"));
}

fn entry(value: &str, label: &str) -> Offer {
   Offer {
      value: value.to_owned(),
      label: label.to_owned(),
   }
}

fn profiles_list(store: &Store) -> Pick {
   Pick {
      offers: store
         .profiles
         .iter()
         .enumerate()
         .map(|(at, profile)| entry(&at.to_string(), &profile.name))
         .collect(),
      chosen: Some(store.picked.to_string()),
   }
}

fn share_list(profile: &Profile) -> Pick {
   let mut entries = share::sources()
      .iter()
      .enumerate()
      .map(|(at, screen)| entry(&(at + 1).to_string(), &screen.name))
      .collect::<Vec<_>>();
   entries.push(entry(FRONT_WINDOW, "A window I bring to the front"));
   if !entries.iter().any(|entry| entry.value == profile.share) {
      entries.insert(
         0,
         entry(
            &profile.share,
            &format!("Screen {} (it's gone)", profile.share),
         ),
      );
   }
   Pick {
      offers: entries,
      chosen: Some(profile.share.clone()),
   }
}

fn codecs_listed(picked: &str) -> Pick {
   let mut entries = vec![entry(DISCORD, "Discord decides")];
   entries.extend(CODECS.iter().map(|(value, label)| entry(value, label)));
   Pick {
      offers: entries,
      chosen: Some(picked.to_owned()),
   }
}

fn button(label: &str, style: ButtonLook, disabled: bool) -> Part {
   Part::from(Button::new(label, style).locked(disabled))
}

fn button_look(streaming: bool) -> Part {
   Part::from(
      Button::new("Stream Panel", ButtonLook::Symbol)
         .drawn(PANEL)
         .lit(streaming),
   )
}

fn stream_look(streaming: bool) -> Part {
   if streaming {
      button("Stop stream", ButtonLook::Danger, false)
   } else {
      button("Start stream", ButtonLook::Main, STARTING.get())
   }
}

fn text(value: &str, style: Lettering) -> Part {
   Part::from(Words::new(value, style))
}

fn status(store: &Store, streaming: bool) -> Part {
   let window = store
      .profile()
      .is_some_and(|profile| profile.share == FRONT_WINDOW);
   text(
      if streaming {
         "You are streaming. A new picture shows up within 5 minutes, a new codec counts from your next stream on."
      } else if STARTING.get() {
         "Bring the window to the front now."
      } else if window {
         "Works while you are in a voice channel. After you press Start, you have 4 seconds to bring the window to the front."
      } else {
         "Works while you are in a voice channel."
      },
      Lettering::Quiet,
   )
}

fn remove_look(store: &Store) -> Part {
   button("Remove", ButtonLook::Second, store.picture().is_none())
}

fn load_look(link: &str) -> Part {
   button("Use this link", ButtonLook::Second, link.is_empty())
}

impl Window {
   fn show_picture(&mut self, file: Option<&str>) -> Result<(), Trouble> {
      if self.picture.as_ref().map(|(shown, _)| shown.as_str()) == file {
         return Ok(());
      }
      let old = self.picture.take();
      let Some(file) = file else {
         if let Some((_, old)) = old {
            self.shown.take(&old);
         }
         return Ok(());
      };
      let look = Part::Picture(Picture {
         url:    picture::open(file).ok_or(Trouble::Gone)?,
         width:  PICTURE_WIDTH,
         height: PICTURE_HEIGHT,
      });
      let node = if let Some((_, node)) = old {
         node.change(&look)?;
         node
      } else {
         let node = Node::new(Hook::Part.into(), &look)?;
         self.shown.put(&node, None);
         node
      };
      self.picture = Some((file.to_owned(), node));
      Ok(())
   }
}

fn redraw() {
   STATE.with_borrow_mut(|state| {
      let streaming = state.stream.is_some();
      BUTTON.draw(|| button_look(streaming));
      let mut drawn = Vec::new();
      if let (Some(window), Some(profile)) = (&mut state.window, state.store.profile()) {
         drawn.push(window.show_picture(state.store.picture()));
         drawn.push(window.remove.change(&remove_look(&state.store)));
         drawn.push(
            window
               .pick
               .change(&Part::Dropdown(profiles_list(&state.store))),
         );
         drawn.push(window.delete.change(&button(
            "Delete",
            ButtonLook::Second,
            state.store.profiles.len() < 2,
         )));
         drawn.push(window.share.change(&Part::Dropdown(share_list(profile))));
         drawn.push(
            window
               .first
               .change(&Part::Dropdown(codecs_listed(&profile.first))),
         );
         drawn.push(
            window
               .second
               .change(&Part::Dropdown(codecs_listed(&profile.second))),
         );
         if profile.first == DISCORD {
            window.root.take(&window.backup);
         } else {
            window.root.put(&window.backup, Some(&window.heading));
         }
         drawn.push(window.status.change(&status(&state.store, streaming)));
         drawn.push(window.stream.change(&stream_look(streaming)));
      }
      for err in drawn.into_iter().filter_map(Result::err) {
         warn(&format!("drawing: {}", err.name()));
      }
   });
}

fn hold_codec() {
   STATE.with_borrow_mut(|state| {
      let wanted = state.store.profile().and_then(|profile| {
         let named = |name: &String| {
            CODECS
               .iter()
               .any(|(value, _)| value == name)
               .then(|| name.clone())
         };
         let first = named(&profile.first)?;
         let second = named(&profile.second).filter(|second| *second != first);
         Some(Dial::StreamCodec(&first, second.as_deref()).to_string())
      });
      if state.codec.as_ref().map(|(name, _)| name) == wanted.as_ref() {
         return;
      }
      state.codec = None;
      let Some(wanted) = wanted else {
         return;
      };
      match tweaks::take(&wanted) {
         Ok(held) => state.codec = Some((wanted, held)),
         Err(err) => {
            warn(&format!("{wanted}: {}", err.name()));
            screen::toast("Stream Panel can't change the video codec in this Discord version");
         },
      }
   });
}

fn change(edit: impl FnOnce(&mut Store)) {
   let saved = STATE.with_borrow_mut(|state| {
      edit(&mut state.store);
      picture::tidy(&state.store.pictures());
      store::save(STORE, &state.store)
   });
   if let Err(err) = saved {
      warn(&format!("saving: {}", err.name()));
      screen::toast("Stream Panel couldn't save your profile");
   }
   hold_codec();
   redraw();
}

fn change_profile(edit: impl FnOnce(&mut Profile)) {
   change(|store| {
      let at = store.at();
      if let Some(profile) = store.profiles.get_mut(at) {
         edit(profile);
      }
   });
}

fn name_field(name: &str) -> Result<Node, Trouble> {
   Node::new(
      Hook::Name.into(),
      &Part::Input(Input {
         text:       name.to_owned(),
         hint:       "Name of this profile".to_owned(),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )
}

fn link_field() -> Result<Node, Trouble> {
   Node::new(
      Hook::Link.into(),
      &Part::Input(Input {
         text:       String::new(),
         hint:       "Or paste a link to a JPG or PNG".to_owned(),
         look:       InputLook::Normal,
         many_lines: false,
      }),
   )
}

fn show_name() {
   STATE.with_borrow_mut(|state| {
      let Some(profile) = state.store.profile() else {
         return;
      };
      let field = name_field(&profile.name);
      if let Some(window) = &mut state.window {
         match field {
            Ok(field) => {
               window.root.put(&field, Some(&window.changes));
               window.root.take(&window.name);
               window.name = field;
            },
            Err(err) => warn(&format!("name field: {}", err.name())),
         }
      }
   });
}

fn free_name(store: &Store) -> String {
   (2..)
      .map(|number| format!("My stream {number}"))
      .find(|name| store.profiles.iter().all(|profile| profile.name != *name))
      .unwrap_or_default()
}

fn stack(gap: Gap, align: Align) -> Stack {
   Stack::new(gap, align)
}

fn open_window() -> Result<(), Trouble> {
   let (store, streaming) =
      STATE.with_borrow(|state| (state.store.clone(), state.stream.is_some()));
   let Some(profile) = store.profile() else {
      return Err(Trouble::Invalid);
   };
   let part = |component: &Part| Node::new(Hook::Part.into(), component);
   let label = |value: &str| part(&text(value, Lettering::Label));
   let mut parts = Vec::new();

   let root = Node::new(
      Hook::Window.into(),
      &Part::Column(stack(Gap::Small, Align::Stretch)),
   )?;
   let pick = Node::new(Hook::Pick.into(), &Part::Dropdown(profiles_list(&store)))?;
   let name = name_field(&profile.name)?;
   let changes = part(&Part::Row(stack(Gap::Small, Align::Start)))?;
   let new = Node::new(
      Hook::New.into(),
      &button(
         "New profile",
         ButtonLook::Second,
         store.profiles.len() >= MOST_PROFILES,
      ),
   )?;
   let delete = Node::new(
      Hook::Delete.into(),
      &button("Delete", ButtonLook::Second, store.profiles.len() < 2),
   )?;
   changes.put(&new, None);
   changes.put(&delete, None);
   let share = Node::new(Hook::Share.into(), &Part::Dropdown(share_list(profile)))?;
   let first = Node::new(
      Hook::First.into(),
      &Part::Dropdown(codecs_listed(&profile.first)),
   )?;
   let second = Node::new(
      Hook::Second.into(),
      &Part::Dropdown(codecs_listed(&profile.second)),
   )?;
   let status = part(&status(&store, streaming))?;

   for (title, node) in [("Profile", &pick), ("Name", &name)] {
      let title = label(title)?;
      root.put(&title, None);
      root.put(node, None);
      parts.push(title);
   }
   root.put(&changes, None);
   for (title, node) in [("What to share", &share), ("Video codec", &first)] {
      let title = label(title)?;
      root.put(&title, None);
      root.put(node, None);
      parts.push(title);
   }
   let backup = part(&Part::Column(stack(Gap::Small, Align::Stretch)))?;
   let title = label("If that one isn't possible")?;
   backup.put(&title, None);
   backup.put(&second, None);
   parts.push(title);
   if profile.first != DISCORD {
      root.put(&backup, None);
   }
   let heading = label("Picture people see before they join")?;
   let about = part(&text(
      "Discord shows it instead of its own preview of your stream. 16:9 looks best. Whoever joins still sees your stream.",
      Lettering::Quiet,
   ))?;
   let shown = part(&Part::Column(stack(Gap::Small, Align::Start)))?;
   let buttons = part(&Part::Row(stack(Gap::Small, Align::Start)))?;
   let choose = Node::new(
      Hook::Choose.into(),
      &button("Choose a picture", ButtonLook::Second, false),
   )?;
   let remove = Node::new(Hook::Remove.into(), &remove_look(&store))?;
   buttons.put(&choose, None);
   buttons.put(&remove, None);
   let link = link_field()?;
   let below = part(&Part::Row(stack(Gap::Small, Align::Start)))?;
   let load = Node::new(Hook::Load.into(), &load_look(""))?;
   below.put(&load, None);
   for node in [&heading, &about, &shown, &buttons, &link, &below, &status] {
      root.put(node, None);
   }
   parts.extend([about, buttons, choose]);

   let footer = part(&Part::Row(stack(Gap::Small, Align::End)))?;
   let stream = Node::new(Hook::Stream.into(), &stream_look(streaming))?;
   footer.put(&stream, None);
   let mounted = screen::open_dialog(
      &Dialog {
         title:    "Stream Panel".to_owned(),
         subtitle: None,
         size:     DialogSize::Medium,
      },
      &root,
      Some(&footer),
   )?;
   parts.extend([new, footer]);
   STATE.with_borrow_mut(|state| {
      let mut window = Window {
         pick,
         name,
         changes,
         delete,
         share,
         first,
         second,
         backup,
         root,
         heading,
         shown,
         picture: None,
         remove,
         link,
         below,
         load,
         status,
         stream,
         _parts: parts,
         _mounted: mounted,
      };
      if let Err(err) = window.show_picture(store.picture()) {
         warn(&format!("picture: {}", err.name()));
      }
      state.link.clear();
      state.window = Some(window);
   });
   Ok(())
}

async fn source() -> Option<String> {
   let share =
      STATE.with_borrow(|state| state.store.profile().map(|profile| profile.share.clone()))?;
   if share == FRONT_WINDOW {
      screen::toast("Bring the window to the front. Your stream starts in 4 seconds.");
      app::sleep(COUNTDOWN_MS).await;
      let window = share::front_window();
      if window.is_none() {
         screen::toast("Not started: Discord itself was in front");
      }
      return window;
   }
   let screen = share
      .parse::<usize>()
      .ok()
      .and_then(|number| share::sources().into_iter().nth(number.checked_sub(1)?));
   if screen.is_none() {
      screen::toast(&format!("Not started: screen {share} isn't connected"));
   }
   screen.map(|screen| screen.key)
}

async fn start() {
   if STARTING.replace(true) {
      return;
   }
   redraw();
   if let Some(source) = source().await
      && let Err(err) = share::begin(source).await
   {
      warn(&format!("starting: {}", err.name()));
      screen::toast(match err {
         Trouble::NotReady => "It didn't start, you're in no voice channel",
         Trouble::Gone => "Not started: that window is closed",
         Trouble::OtherSystem => "Stream Panel can't start a stream in this Discord version",
         _ => "Discord didn't start the stream",
      });
   }
   STARTING.set(false);
   redraw();
}

async fn stop(key: String) {
   if let Err(err) = share::end(key).await {
      warn(&format!("stopping: {}", err.name()));
      screen::toast("Discord didn't stop the stream");
   }
}

fn follow_stream(event: &str, payload: &Heard) {
   let Some(key) = payload.text("stream_key") else {
      return;
   };
   let mine = app::me().is_some_and(|user| key.ends_with(&format!(":{user}")));
   if !mine {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.stream = (event == STREAM_CREATE).then_some(key);
      state.given = state.store.picture().map(str::to_owned);
   });
   redraw();
}

fn use_picture(file: String) {
   change_profile(|profile| profile.picture = Some(file));
}

fn typed_link(link: String) {
   STATE.with_borrow_mut(|state| {
      if let Some(window) = &state.window
         && let Err(err) = window.load.change(&load_look(link.trim()))
      {
         warn(&format!("link button: {}", err.name()));
      }
      state.link = link;
   });
}

async fn load_link() {
   let link = STATE.with_borrow(|state| state.link.trim().to_owned());
   if link.is_empty() {
      return;
   }
   screen::toast("Loading the picture");
   let Some(file) = picture::from_link(&link).await else {
      return;
   };
   use_picture(file);
   typed_link(String::new());
   STATE.with_borrow_mut(|state| {
      if let Some(window) = &mut state.window {
         match link_field() {
            Ok(field) => {
               window.root.put(&field, Some(&window.below));
               window.root.take(&window.link);
               window.link = field;
            },
            Err(err) => warn(&format!("link field: {}", err.name())),
         }
      }
   });
}

async fn pass_picture_on() {
   let changed = STATE.with_borrow_mut(|state| {
      let stream = state.stream.clone()?;
      let now = state.store.picture().map(str::to_owned);
      if state.given == now {
         return None;
      }
      state.given.clone_from(&now);
      Some((stream, now?))
   });
   if let Some((stream, file)) = changed {
      picture::send(&stream, &file).await;
   }
}

fn picked_event(tag: Hook, picked: String) {
   match tag {
      Hook::Pick => {
         let Ok(at) = picked.parse() else {
            return;
         };
         change(|store| store.picked = at);
         show_name();
      },
      Hook::Name => {
         let name = picked
            .trim()
            .chars()
            .take(LETTERS_IN_NAME)
            .collect::<String>();
         if !name.is_empty() {
            change_profile(|profile| profile.name = name);
         }
      },
      Hook::Share => change_profile(|profile| profile.share = picked),
      Hook::First => change_profile(|profile| profile.first = picked),
      Hook::Second => change_profile(|profile| profile.second = picked),
      _ => {},
   }
}

struct StreamPanel;

#[velacord_sdk::plugin(
   tags: Hook,
   platform: "windows-x86_64",
   enabled: false,
   description: "Starts and stops your stream from a button beside Mute. Keeps profiles with what you share, which video codec Discord should use and which picture people see before they join",
   warning: "Starts streams right away, without Discord's preview: everyone in the voice channel can watch. The codec of the picked profile also counts for your camera and for streams you start the normal way. People whose Discord can't play that codec may not see your stream. If you pick a picture, Discord gets it instead of its own preview of your stream, but whoever joins still sees the stream. A picture from a link is loaded once, straight from that website",
   version: "1.1.0",
   author: "Velacord",
)]
impl Plugin for StreamPanel {
   async fn start() -> Result<(), String> {
      for event in [STREAM_CREATE, STREAM_DELETE, events::Event::Ready.name()] {
         let anywhere = Only::ALL;
         events::listen(Hook::Gateway, event, anywhere).needed(&format!("{event}"))?;
      }
      STATE.with_borrow_mut(|state| {
         state.store = Store::load();
      });
      hold_codec();
      let preview = Target::under("/streams/", Some("/preview"));
      stay(rest::hold_requests(
         Hook::Preview,
         &Route::to(preview).only(Method::Post),
      ));
      BUTTON.show(true, || button_look(false));
      Ok(())
   }

   fn asked(_tag: Hook, _request: Request, body: &Tree) -> Verdict {
      let Some(file) = STATE.with_borrow(|state| state.store.picture().map(str::to_owned)) else {
         return Verdict::Keep;
      };
      let known = body.text(PICTURE_FIELD).is_some();
      let Some(own) = picture::open(&file).filter(|_| known) else {
         warn("the preview wasn't sent, because your picture couldn't be put in");
         return Verdict::Drop;
      };
      if let Err(err) = body.put_text(PICTURE_FIELD, &own) {
         warn(&format!("the preview wasn't sent: {}", err.name()));
         return Verdict::Drop;
      }
      Verdict::Keep
   }

   async fn heard(_tag: Hook, payload: &Heard) {
      let event = payload.name.clone();
      if event == events::Event::Ready.name() {
         STATE.with_borrow_mut(|state| state.stream = None);
         redraw();
      } else {
         follow_stream(&event, payload);
      }
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| state.stream = None);
      redraw();
   }

   async fn touched(tag: Hook, event: Touch, _place: Spot) {
      match (tag, event) {
         (Hook::Open, Touch::Pressed) => {
            if let Err(err) = open_window() {
               warn(&format!("window: {}", err.name()));
               screen::toast("Stream Panel couldn't open its window");
            }
         },
         (Hook::New, Touch::Pressed) => {
            change(|store| {
               if store.profiles.len() < MOST_PROFILES {
                  let mut profile = store
                     .profile()
                     .cloned()
                     .unwrap_or_else(|| Profile::fresh(String::new()));
                  profile.name = free_name(store);
                  store.profiles.push(profile);
                  store.picked = u32::try_from(store.profiles.len() - 1).unwrap_or(0);
               }
            });
            show_name();
         },
         (Hook::Delete, Touch::Pressed) => {
            change(|store| {
               if store.profiles.len() > 1 {
                  store.profiles.remove(store.at());
                  store.picked = store.picked.saturating_sub(1);
               }
            });
            show_name();
         },
         (Hook::Stream, Touch::Pressed) => {
            match STATE.with_borrow(|state| state.stream.clone()) {
               Some(key) => stop(key).await,
               None => start().await,
            }
         },
         (Hook::Choose, Touch::Pressed) => {
            if let Some(file) = picture::from_pc().await {
               use_picture(file);
            }
         },
         (Hook::Remove, Touch::Pressed) => change_profile(|profile| profile.picture = None),
         (Hook::Link, Touch::Typed(link)) => typed_link(link),
         (Hook::Link, Touch::Entered(link)) => {
            typed_link(link);
            load_link().await;
         },
         (Hook::Load, Touch::Pressed) => load_link().await,
         (Hook::Window, Touch::Closed) => STATE.with_borrow_mut(|state| state.window = None),
         (tag, Touch::Typed(picked) | Touch::Entered(picked)) => picked_event(tag, picked),
         _ => {},
      }
      pass_picture_on().await;
   }
}
