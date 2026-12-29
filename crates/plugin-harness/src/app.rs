use std::{
   any,
   env,
   fs,
   process::Command,
   sync::MutexGuard,
   thread,
   time::{
      Duration,
      Instant,
   },
};

use phoenix_runtime::{
   ButtonSpot,
   Chosen,
   CommandEnd,
   Decoration,
   Gesture,
   Look,
   MemoryUse,
   MenuTarget,
   PageSpec,
   PluginStatus,
   Tweak,
   arguments::Input,
   discord::{
      self,
      RequestVerdict,
   },
   gateway::{
      self,
      SendVerdict,
   },
   wasm::commands,
};
use serde_json::{
   Value,
   json,
};

use crate::{
   client::{
      Banner,
      Held,
      Use,
      book,
   },
   message::{
      Event,
      Message,
   },
   page::Page,
   session::{
      Session,
      Setup,
      home,
   },
   shape::Json,
   world::{
      ME,
      World,
      world,
   },
};

const API: &str = "https://discord.com/api/v9";
const AS_HOST: &str = "VELACORD_TEST_HOST";

const PICK_LIMIT: Duration = Duration::from_secs(2);
const PICK_LOOK: Duration = Duration::from_millis(10);
const AFTER_PICK: Duration = Duration::from_millis(100);

pub struct Choice(Chosen);

impl From<bool> for Choice {
   fn from(on: bool) -> Self {
      Self(Chosen::Switch(on))
   }
}

impl From<f64> for Choice {
   fn from(number: f64) -> Self {
      Self(Chosen::Number(number))
   }
}

impl From<&str> for Choice {
   fn from(text: &str) -> Self {
      Self(Chosen::Text(text.to_owned()))
   }
}

pub struct App {
   session: Session,
}

impl App {
   #[must_use]
   pub const fn me(&self) -> u64 {
      ME
   }

   pub fn world(&self) -> MutexGuard<'static, World> {
      world()
   }

   pub fn set(&self, key: &str, value: impl Into<Choice>) {
      phoenix_runtime::set_setting(self.session.plugin(), key, value.into().0);
      self.settle();
   }

   pub fn restart(&self) {
      self.session.turn(false).expect("the plugin stops");
      self.session.turn(true).expect("the plugin starts");
   }

   pub fn wait(&self, time: Duration) {
      thread::sleep(time);
      self.session.wait().expect("the plugin settles");
   }

   pub(crate) fn settle(&self) {
      let started = Instant::now();
      let waiting = || !book().picks.is_empty();
      if waiting() {
         while waiting() && started.elapsed() < PICK_LIMIT {
            thread::sleep(PICK_LOOK);
         }
         thread::sleep(AFTER_PICK);
      }
      self.session.wait().expect("the plugin settles");
   }

   pub fn happens(&self, event: impl Into<Event>) {
      let event = event.into();
      let name = event.name;
      assert!(self.receive(event), "{name} did not reach Discord");
   }

   #[must_use]
   pub fn passes_on(&self, event: impl Into<Event>) -> Option<Json> {
      let event = event.into();
      let name = event.name;
      while self.session.taken().is_some() {}
      self.receive(event);
      self.taken(name)
   }

   #[must_use]
   pub fn late_update(&self) -> Option<Json> {
      while self.session.taken().is_some() {}
      let typing = json!({ "user_id": (ME + 1).to_string(), "channel_id": "1" });
      self.happens(("TYPING_START", typing));
      let first = self.session.taken()?;
      self.session.taken()?;
      Some(read_event("MESSAGE_UPDATE", &first))
   }

   fn receive(&self, event: Event) -> bool {
      let Event { name, data } = event;
      assert!(
         self.session.has_event(name),
         "this Discord build has no {name}"
      );
      let frame = json!({ "t": name, "d": Json::written(name, data).whole() });
      let accepted = self.session.receive(&frame.to_string());
      accepted.expect("the plugin settles")
   }

   fn taken(&self, name: &str) -> Option<Json> {
      self.session.taken().map(|event| read_event(name, &event))
   }

   pub fn answers(&self, place: &str, body: Value) {
      book().answer(place, 200, written(place, body), Use::Must);
   }

   pub fn offers(&self, place: &str, body: Value) {
      book().answer(place, 200, written(place, body), Use::May);
   }

   pub fn returns(&self, place: &str, status: u16) {
      book().answer(place, status, Vec::new(), Use::Must);
   }

   #[must_use]
   pub fn requests(&self) -> Vec<String> {
      book().requests.clone()
   }

   #[must_use]
   pub fn send(&self, text: &str) -> Option<String> {
      let open = world().open.map(|channel| channel.to_string());
      phoenix_runtime::wasm_on_send(text.to_owned(), open.as_deref())
   }

   #[must_use]
   pub fn post(&self, message: Value) -> Option<Json> {
      let channel = world().open.unwrap_or(1);
      let path = format!("/channels/{channel}/messages");
      let route = format!("POST {path}");
      let mut message = Json::written(&route, message).whole().clone();
      let text = message["content"].as_str().unwrap_or_default().to_owned();
      message["content"] = self.send(&text)?.into();
      let sent = self.leaves(&path, message.to_string().as_bytes())?;
      let sent = serde_json::from_slice(&sent).expect("the plugin leaves JSON");
      Some(Json::read(&route, sent))
   }

   #[must_use]
   pub fn upload(&self, files: &[&str]) -> Vec<String> {
      let files = files
         .iter()
         .map(|name| json!({ "filename": name }))
         .collect::<Value>();
      let route = "POST /channels/1/attachments";
      let upload = Json::written(route, json!({ "files": files }));
      let sent = self
         .leaves(
            "/channels/1/attachments",
            upload.whole().to_string().as_bytes(),
         )
         .expect("the upload is sent");
      let sent = Json::read(
         route,
         serde_json::from_slice(&sent).expect("the plugin leaves JSON"),
      );
      let names = sent.each("/files", "filename").into_iter();
      names.filter_map(Value::as_str).map(str::to_owned).collect()
   }

   #[must_use]
   pub fn leaves(&self, path: &str, body: &[u8]) -> Option<Vec<u8>> {
      let action = discord::watch_request("POST", &format!("{API}{path}"), &[], body);
      self.session.wait().expect("the plugin settles");
      match action {
         RequestVerdict::Pass => Some(body.to_vec()),
         RequestVerdict::Replace(body) => Some(body),
         RequestVerdict::Drop | RequestVerdict::Respond { .. } => None,
      }
   }

   #[must_use]
   pub fn loads(&self, path: &str, answer: Value) -> Json {
      let route = format!("GET {path}");
      let answer = written(&route, answer);
      let shown = match discord::watch_response("GET", &format!("{API}{path}")) {
         Some(watched) => discord::run_response_hooks(watched, 200, answer).1,
         None => answer,
      };
      self.settle();
      Json::read(
         &route,
         serde_json::from_slice(&shown).expect("the plugin leaves JSON"),
      )
   }

   #[must_use]
   pub fn presence(&self, activities: &Value) -> Value {
      let activities = Json::written("presence", activities.clone());
      let frame = json!({
         "op": 3,
         "d": { "status": "online", "since": 0, "afk": false, "activities": activities.whole() },
      });
      let sent = match gateway::observe_send(&frame.to_string()) {
         SendVerdict::Pass => frame,
         SendVerdict::Replace(frame) => {
            serde_json::from_str(&frame).expect("the plugin leaves JSON")
         },
         SendVerdict::Drop => return Value::Null,
      };
      self.settle();
      let sent = Json::read("presence", sent["d"]["activities"].clone());
      sent.whole().clone()
   }

   #[must_use]
   pub fn command(&self, name: &str, typed: &str) -> CommandEnd {
      let open = world().open;
      let outcome = commands::run(name, Input::Typed(typed), open);
      self.settle();
      outcome.unwrap_or_else(|| panic!("the plugin has no /{name}"))
   }

   #[must_use]
   pub fn double_tap(&self, message: &Message) -> Option<Gesture> {
      phoenix_runtime::wasm_double_tap(&message.checked(), None)
   }

   pub fn uses_memory(&self, memory: MemoryUse) {
      book().memory = Some(memory);
   }

   pub fn will_pick(&self, option: u32) {
      book().picks.push_back(option);
   }

   #[must_use]
   pub fn toasts(&self) -> Vec<String> {
      book().toasts.clone()
   }

   #[must_use]
   pub fn banners(&self) -> Vec<Banner> {
      book().banners.clone()
   }

   #[must_use]
   pub fn opened(&self) -> Vec<String> {
      book().opened.clone()
   }

   #[must_use]
   pub fn copied(&self) -> Vec<String> {
      book().copied.clone()
   }

   #[must_use]
   pub fn drawn(&self, spot: Decoration, id: u64) -> Vec<String> {
      drop(phoenix_runtime::wasm_decorate(spot, id));
      self.session.wait().expect("the plugin settles");
      let drawn = phoenix_runtime::wasm_decorate(spot, id);
      drawn.iter().map(phoenix_runtime::Rendered::text).collect()
   }

   #[must_use]
   pub fn tweaks(&self) -> Vec<Tweak> {
      let mut tweaks = held(|held| {
         match held {
            Held::Tweak(tweak) => Some(*tweak),
            _ => None,
         }
      });
      tweaks.sort_by_key(|tweak| format!("{tweak:?}"));
      tweaks
   }

   #[must_use]
   pub fn hidden(&self) -> Vec<String> {
      held(|held| {
         match held {
            Held::Hidden(id) => Some(id.clone()),
            _ => None,
         }
      })
   }

   #[must_use]
   pub fn looks(&self) -> Vec<Look> {
      held(|held| {
         match held {
            Held::Look(look) => Some(look.clone()),
            _ => None,
         }
      })
   }

   #[must_use]
   pub fn button(&self, slot: ButtonSpot) -> Button<'_> {
      let button = held(|held| {
         match held {
            Held::Button(place, id, label) if *place == slot => Some((*id, label.clone())),
            _ => None,
         }
      });
      let (id, label) = self.newest(button, &format!("button in {slot:?}"));
      Button {
         app: self,
         id,
         label,
      }
   }

   #[must_use]
   pub fn has_row(&self, menu: MenuTarget) -> bool {
      !rows(menu).is_empty()
   }

   #[must_use]
   pub fn row(&self, menu: MenuTarget) -> Row<'_> {
      let (id, label) = self.newest(rows(menu), &format!("row in the {menu:?} menu"));
      Row {
         app: self,
         id,
         label,
      }
   }

   #[must_use]
   pub fn page(&self) -> Page<'_> {
      let page = held(|held| {
         match held {
            Held::Page(id, page) => Some((*id, PageSpec::clone(page))),
            _ => None,
         }
      });
      let (id, spec) = self.newest(page, "open page");
      Page::new(self, id, spec)
   }

   fn newest<T>(&self, mut found: Vec<T>, what: &str) -> T {
      found.pop().unwrap_or_else(|| {
         let calls = book()
            .lines
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<String>>();
         panic!(
            "{} has no {what}, it called:\n{}",
            self.session.plugin(),
            calls.join("\n")
         )
      })
   }
}

fn written(place: &str, body: Value) -> Vec<u8> {
   Json::written(place, body).whole().to_string().into_bytes()
}

fn held<T>(want: impl Fn(&Held) -> Option<T>) -> Vec<T> {
   book().held().filter_map(want).collect()
}

fn rows(menu: MenuTarget) -> Vec<(u64, String)> {
   held(|held| {
      match held {
         Held::Row(place, id, label) if *place == menu => Some((*id, label.clone())),
         _ => None,
      }
   })
}

fn read_event(name: &str, event: &str) -> Json {
   Json::read(
      name,
      serde_json::from_str(event).expect("the plugin leaves JSON"),
   )
}

pub struct Button<'app> {
   label: String,
   id:    u64,
   app:   &'app App,
}

impl Button<'_> {
   pub fn press(&self) {
      let Self { id, app, .. } = *self;
      phoenix_runtime::wasm_button_pressed(id);
      app.settle();
   }

   #[must_use]
   pub fn label(&self) -> &str {
      &self.label
   }
}

#[derive(Clone, Copy)]
pub enum On<'a> {
   Message(&'a Message),
   Person(u64),
}

impl<'a> From<&'a Message> for On<'a> {
   fn from(message: &'a Message) -> Self {
      Self::Message(message)
   }
}

impl From<u64> for On<'_> {
   fn from(person: u64) -> Self {
      Self::Person(person)
   }
}

pub struct Row<'app> {
   app:   &'app App,
   id:    u64,
   label: String,
}

impl Row<'_> {
   #[must_use]
   pub fn label(&self) -> &str {
      &self.label
   }

   #[must_use]
   pub fn shows_on<'a>(&self, on: impl Into<On<'a>>) -> bool {
      let shows = match on.into() {
         On::Message(message) => phoenix_runtime::wasm_action_asked(self.id, &message.checked()),
         On::Person(id) => phoenix_runtime::wasm_menu_asked(self.id, MenuTarget::User, id),
      };
      shows.expect("the plugin answers whether its row shows")
   }

   pub fn press<'a>(&self, on: impl Into<On<'a>>) {
      self.choose(None, on.into());
   }

   pub fn press_child<'a>(&self, child: u32, on: impl Into<On<'a>>) {
      self.choose(Some(child), on.into());
   }

   fn choose(&self, child: Option<u32>, on: On<'_>) {
      match on {
         On::Message(message) => {
            phoenix_runtime::wasm_action_press(self.id, child, &message.checked());
         },
         On::Person(id) => phoenix_runtime::wasm_menu_press(self.id, child, MenuTarget::User, id),
      }
      self.app.settle();
   }
}

pub fn with_plugin<F: FnOnce(&App)>(play: F) {
   let path = any::type_name::<F>();
   let path = path.trim_end_matches("::{{closure}}");
   let (_, test) = path.split_once("::").expect("a test sits in a module");
   let (module, _) = test
      .split_once("::")
      .expect("a test sits in a plugin's module");
   let plugin = module.replace('_', "-");

   let setups = Setup::from_env().unwrap_or_else(|err| panic!("{err}"));
   let acting = env::var(AS_HOST).ok();
   let Some(setup) = setups
      .iter()
      .find(|setup| acting.as_deref() == Some(setup.host.os()))
   else {
      run_on_every_host(test, &setups);
      return;
   };

   if home().exists() {
      fs::remove_dir_all(home()).expect("an older test leaves its folder");
   }
   let session = Session::start(setup, &plugin).unwrap_or_else(|err| panic!("{err}"));
   match session.state().unwrap_or_else(|err| panic!("{err}")) {
      PluginStatus::On => {
         play(&App { session });
         assert_all_asked();
      },
      PluginStatus::Unsupported { .. } => {},
      state => panic!("{plugin} did not start on {}: {state:?}", setup.host),
   }
}

fn assert_all_asked() {
   let (never, requests) = {
      let book = book();
      (book.never_asked(), book.requests.clone())
   };
   assert!(
      never.is_empty(),
      "nobody asked for {never:?}, only for {requests:?}"
   );
}

fn run_on_every_host(test: &str, setups: &[Setup]) {
   let this = env::current_exe().expect("the test binary has a path");
   let failed = thread::scope(|scope| {
      let runs = setups.iter().map(|setup| {
         let mut run = Command::new(&this);
         run.args([test, "--exact", "--nocapture", "--test-threads=1"]);
         run.env(AS_HOST, setup.host.os());
         (setup.host, scope.spawn(move || run.output()))
      });
      let runs = runs.collect::<Vec<_>>().into_iter();
      let failed = runs.filter_map(|(host, run)| {
         let run = run
            .join()
            .expect("the run is watched")
            .expect("the test binary starts");
         let ran = String::from_utf8_lossy(&run.stdout).contains("test result: ok. 1 passed");
         (!run.status.success() || !ran).then(|| {
            format!(
               "on {host}:\n{}",
               String::from_utf8_lossy(&run.stderr).trim_end()
            )
         })
      });
      failed.collect::<Vec<String>>()
   });
   assert!(failed.is_empty(), "{}", failed.join("\n"));
}
