use std::cell::{
   Cell,
   RefCell,
};

use velacord_sdk::{
   FromJson as _,
   Icon,
   Spot,
   Tree,
   Trouble,
   app,
   events::{
      self,
      Heard,
      Listener,
      Only,
   },
   screen::{
      self,
      Dialog,
      DialogSize,
      Shown,
      Slot,
   },
   share,
   store,
   tweaks::{
      self,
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
const MOST_NAME: usize = 40;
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
   Gateway,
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
   Part,
}

#[derive(Clone, velacord_sdk::ToJson, velacord_sdk::FromJson)]
struct Profile {
   name:   String,
   share:  String,
   first:  String,
   second: String,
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
   status:   Node,
   stream:   Node,
   _parts:   Vec<Node>,
   _mounted: Shown,
}

#[derive(Default)]
struct State {
   store:  Store,
   hooks:  Vec<Listener>,
   button: Option<(Shown, Node)>,
   window: Option<Window>,
   codec:  Option<(String, Kept)>,
   stream: Option<String>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
   static STARTING: Cell<bool> = const { Cell::new(false) };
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
            &format!("Screen {} (not connected)", profile.share),
         ),
      );
   }
   Pick {
      offers: entries,
      chosen: Some(profile.share.clone()),
   }
}

fn codec_list(picked: &str) -> Pick {
   let mut entries = vec![entry(DISCORD, "Discord decides")];
   entries.extend(CODECS.iter().map(|(value, label)| entry(value, label)));
   Pick {
      offers: entries,
      chosen: Some(picked.to_owned()),
   }
}

fn button(label: &str, style: ButtonLook, disabled: bool) -> Part {
   Part::Button(Button {
      label: label.to_owned(),
      icon: None,
      look: style,
      active: false,
      disabled,
   })
}

fn button_look(streaming: bool) -> Part {
   Part::Button(Button {
      label:    "Stream Panel".to_owned(),
      icon:     Some(Icon::Drawn(PANEL.to_owned())),
      look:     ButtonLook::Symbol,
      active:   streaming,
      disabled: false,
   })
}

fn stream_look(streaming: bool) -> Part {
   if streaming {
      button("Stop stream", ButtonLook::Danger, false)
   } else {
      button("Start stream", ButtonLook::Main, STARTING.get())
   }
}

fn text(value: &str, style: Lettering) -> Part {
   Part::Words(Words {
      text:      value.to_owned(),
      lettering: style,
      color:     None,
   })
}

fn status(store: &Store, streaming: bool) -> Part {
   let window = store
      .profile()
      .is_some_and(|profile| profile.share == FRONT_WINDOW);
   text(
      if streaming {
         "You are streaming. A new codec counts from your next stream on."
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

fn redraw() {
   STATE.with_borrow(|state| {
      let streaming = state.stream.is_some();
      let mut drawn = Vec::new();
      if let Some((_, button)) = &state.button {
         drawn.push(button.change(&button_look(streaming)));
      }
      if let (Some(window), Some(profile)) = (&state.window, state.store.profile()) {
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
               .change(&Part::Dropdown(codec_list(&profile.first))),
         );
         drawn.push(
            window
               .second
               .change(&Part::Dropdown(codec_list(&profile.second))),
         );
         if profile.first == DISCORD {
            window.root.take(&window.backup);
         } else {
            window.root.put(&window.backup, Some(&window.status));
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
   Stack {
      gap,
      align,
      wraps: false,
   }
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
      &Part::Dropdown(codec_list(&profile.first)),
   )?;
   let second = Node::new(
      Hook::Second.into(),
      &Part::Dropdown(codec_list(&profile.second)),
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
   root.put(&status, None);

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
      state.window = Some(Window {
         pick,
         name,
         changes,
         delete,
         share,
         first,
         second,
         backup,
         root,
         status,
         stream,
         _parts: parts,
         _mounted: mounted,
      });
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
         Trouble::NotReady => "Not started: join a voice channel first",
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
   STATE.with_borrow_mut(|state| state.stream = (event == STREAM_CREATE).then_some(key));
   redraw();
}

fn show_button() {
   let made = Node::new(Hook::Open.into(), &button_look(false))
      .and_then(|node| Ok((screen::place(Slot::AccountActions, &node)?, node)));
   match made {
      Ok(button) => STATE.with_borrow_mut(|state| state.button = Some(button)),
      Err(err) => warn(&format!("no button beside Mute: {}", err.name())),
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
         let name = picked.trim().chars().take(MOST_NAME).collect::<String>();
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
   description: "Starts and stops your stream from a button beside Mute. Keeps profiles with what you share and which video codec Discord should use",
   warning: "Starts streams right away, without Discord's preview: everyone in the voice channel can watch. The codec of the picked profile also counts for your camera and for streams you start the normal way. People whose Discord can't play that codec may not see your stream",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for StreamPanel {
   async fn start() -> Result<(), String> {
      let mut hooks = Vec::new();
      for event in [STREAM_CREATE, STREAM_DELETE, events::Event::Ready.name()] {
         let anywhere = Only::ALL;
         hooks.push(
            events::listen(Hook::Gateway, event, anywhere)
               .map_err(|err| format!("{event}: {err:?}"))?,
         );
      }
      STATE.with_borrow_mut(|state| {
         state.hooks = hooks;
         state.store = Store::load();
      });
      hold_codec();
      show_button();
      Ok(())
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
         (Hook::Window, Touch::Closed) => STATE.with_borrow_mut(|state| state.window = None),
         (tag, Touch::Typed(picked) | Touch::Entered(picked)) => picked_event(tag, picked),
         _ => {},
      }
   }
}
