use std::{
   collections::{
      BTreeMap,
      BTreeSet,
      VecDeque,
   },
   ffi::c_void,
   fmt::{
      self,
      Debug,
      Display,
      Formatter,
   },
   path::Path,
   sync::{
      Arc,
      LazyLock,
      Mutex,
      MutexGuard,
      PoisonError,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   BannerImage,
   ButtonParts,
   ButtonSpot,
   CommandDenied,
   Denied,
   Face,
   GifRow,
   Here,
   Holding,
   LockFace,
   LockMood,
   Look,
   LookDenied,
   LookOfRow,
   MemoryUse,
   Notice,
   PageCommand,
   PagePlan,
   PanelPlan,
   Picker,
   Platform,
   PluginAction,
   PluginCommand,
   PluginTab,
   ShortcutPlan,
   ThemeFacts,
   Tweak,
   VoiceRefusal,
   WasmEmojiAction,
   WasmHints,
   WasmMark,
   WasmStickerAction,
   Wearer,
   WhereInMenu,
   account::AccountInFront,
   discord::{
      ApiFault,
      AppConsent,
   },
   fetch::{
      FetchTrouble,
      Request,
      Response,
   },
   store::{
      self,
      Rows,
      StoreTrouble,
   },
};
use serde_json::Value;

use crate::{
   cache,
   commands,
   host::Host,
   shape,
   world::{
      ME,
      world,
   },
};

const FONTS: [&str; 3] = ["Inter", "Inter Display", "JetBrains Mono"];

static BOOK: LazyLock<Mutex<Book>> = LazyLock::new(Mutex::default);

pub fn book() -> MutexGuard<'static, Book> {
   BOOK.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
   pub call: &'static str,
   with:     String,
}

impl Display for Line {
   fn fmt(&self, out: &mut Formatter<'_>) -> fmt::Result {
      out.write_str(self.call)?;
      if !self.with.is_empty() {
         write!(out, " {}", self.with)?;
      }
      Ok(())
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Banner {
   pub title: String,
   pub body:  String,
}

#[derive(Clone, Debug)]
pub struct LockShown {
   pub id:   u64,
   pub face: LockFace,
   pub text: String,
   pub mood: LockMood,
}

pub enum Held {
   Row(WhereInMenu, u64, String),
   Button(ButtonSpot, u64, String),
   Page(u64, Box<PagePlan>),
   Look(Look),
   Tweak(Tweak),
   Hidden(String),
   Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
   Must,
   May,
}

struct Answer {
   place:  String,
   status: u16,
   body:   Vec<u8>,
   needed: bool,
}

#[derive(Default)]
pub struct Book {
   host:         Host,
   calls:        BTreeSet<String>,
   commands:     Option<BTreeSet<String>>,
   answers:      Vec<Answer>,
   holdings:     u64,
   held:         Vec<(String, Held)>,
   pub lines:    Vec<Line>,
   pub requests: Vec<String>,
   pub toasts:   Vec<String>,
   pub banners:  Vec<Banner>,
   pub opened:   Vec<String>,
   pub copied:   Vec<String>,
   pub picks:    VecDeque<u32>,
   pub memory:   Option<MemoryUse>,
   pub shown:    BTreeMap<u64, Arc<str>>,
   pub lock:     Option<LockShown>,
}

impl Book {
   pub fn act_as(&mut self, host: Host, commands: Option<&str>) -> Result<(), String> {
      self.calls = host.calls()?;
      self.host = host;
      self.commands = commands.map(|names| names.lines().map(str::to_owned).collect());
      Ok(())
   }

   pub fn answer(&mut self, place: &str, status: u16, body: Vec<u8>, needed: Use) {
      self.answers.push(Answer {
         place: place.to_owned(),
         status,
         body,
         needed: needed == Use::Must,
      });
   }

   fn answer_for(&mut self, place: &str) -> Option<Response> {
      let mut newest_first = self.answers.iter_mut().rev();
      let answer = newest_first.find(|answer| shape::same_place(&answer.place, place))?;
      answer.needed = false;
      Some(response(answer.status, answer.body.clone()))
   }

   pub fn never_asked(&self) -> Vec<String> {
      let needed = self.answers.iter().filter(|answer| answer.needed);
      needed.map(|answer| answer.place.clone()).collect()
   }

   pub fn held(&self) -> impl DoubleEndedIterator<Item = &Held> {
      self.held.iter().map(|(_, held)| held)
   }

   pub fn names_held(&self) -> Vec<&str> {
      self.held.iter().map(|(name, _)| name.as_str()).collect()
   }

   fn keep(&mut self, holding: fn(u64) -> Holding, held: Held) -> Holding {
      self.holdings += 1;
      let holding = holding(self.holdings);
      self.hold(format!("{holding:?}"), held);
      holding
   }

   fn hold(&mut self, name: String, held: Held) {
      self.release_hold(&name);
      self.held.push((name, held));
   }

   fn release_hold(&mut self, name: &str) {
      self.held.retain(|(known, _)| known != name);
   }

   fn hold_while(&mut self, on: bool, name: &str) {
      if on {
         self.hold(name.to_owned(), Held::Other);
      } else {
         self.release_hold(name);
      }
   }
}

fn response(status: u16, body: Vec<u8>) -> Response {
   Response {
      status: i32::from(status),
      headers: Vec::new(),
      body,
   }
}

fn asked_for(route: &str, body: &[u8]) -> String {
   if body.is_empty() {
      return route.to_owned();
   }
   serde_json::from_slice::<Value>(body).map_or_else(
      |_| format!("{route} {}", String::from_utf8_lossy(body)),
      |body| format!("{route} {body}"),
   )
}

trait Refusal {
   const MISSING: Self;
}

impl Refusal for Denied {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for LookDenied {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for VoiceRefusal {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for CommandDenied {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for ApiFault {
   const MISSING: Self = Self::NoCommands;
}

fn note(call: &'static str, with: String) {
   book().lines.push(Line { call, with });
}

fn ask<E: Refusal>(call: &'static str, mut with: String) -> Result<(), E> {
   let here = book().calls.contains(call);
   if !here {
      with.push_str(if with.is_empty() {
         "refused"
      } else {
         " refused"
      });
   }
   note(call, with);
   if here { Ok(()) } else { Err(E::MISSING) }
}

fn gone(call: &'static str, what: &dyn Debug, name: &str) {
   note(call, format!("{what:?}"));
   book().release_hold(name);
}

pub struct Client;

impl Platform for Client {
   fn host(&self) -> (&'static str, &'static str) {
      let host = book().host;
      (host.os(), host.arch())
   }

   fn account_in_front(&self) -> AccountInFront {
      AccountInFront::User(ME)
   }

   fn here(&self) -> Here {
      Here {
         guild:   None,
         channel: world().open.map(|channel| channel.to_string()),
      }
   }

   fn message_on_screen(&self, message: u64) -> Option<Arc<str>> {
      book().shown.get(&message).cloned()
   }

   fn staff(&self, _: &'static Image<'static>) {}

   fn gateway(&self, _: *mut c_void) {}

   fn started(&self, _: bool, _: &[String]) {}

   fn refresh(&self) {}

   fn send(&self, request: &Request) -> Result<Response, FetchTrouble> {
      note("http", format!("{} {}", request.method, request.url));
      let answer = book().answer_for(&request.url);
      answer.ok_or_else(|| {
         FetchTrouble::Platform {
            url:     request.url.clone(),
            message: "no test answers here".to_owned(),
         }
      })
   }

   fn discord(
      &self,
      method: &str,
      path: &str,
      _: Vec<(String, String)>,
      body: Vec<u8>,
   ) -> Result<Response, ApiFault> {
      let route = format!("{method} {path}");
      note(
         "discord",
         format!("{route} {}", String::from_utf8_lossy(&body)),
      );
      let answer = book().answer_for(&route);
      if answer.is_none()
         && let Some(own) = world().reply(&route)
      {
         return Ok(response(200, own.to_string().into_bytes()));
      }
      book().requests.push(asked_for(&route, &body));
      answer.ok_or(ApiFault::NoSession)
   }

   fn authorize(&self, _: &AppConsent) -> Result<String, ApiFault> {
      Err(ApiFault::Unsupported)
   }

   fn command(&self, name: &str, request: &str) -> Result<String, ApiFault> {
      ask::<ApiFault>("command", request.to_owned())?;
      let known = book()
         .commands
         .as_ref()
         .is_none_or(|names| names.contains(name));
      if !known {
         return Err(ApiFault::Command {
            name:    name.to_owned(),
            message: "Discord doesn't know this command".to_owned(),
         });
      }
      let answer = commands::answer(&mut world(), request);
      let answer = answer.ok_or_else(|| {
         ApiFault::CommandPending {
            name: name.to_owned(),
         }
      })?;
      Ok(format!(r#"{{"ok":{answer}}}"#))
   }

   fn query(&self, database: &Path, sql: &str, values: &[String]) -> Result<Rows, StoreTrouble> {
      note("query", sql.to_owned());
      cache::write(&world(), database).map_err(|err| StoreTrouble::Backend(Box::new(err)))?;
      store::sqlite(database, sql, values)
   }

   fn toast(&self, message: &str) {
      note("toast", format!("{message:?}"));
      book().toasts.push(message.to_owned());
   }

   fn notify(&self, _: Notice<'_>) {
      note("notify", String::new());
   }

   fn banner(
      &self,
      plugin: &str,
      title: &str,
      body: Option<&str>,
      _: bool,
      _: Option<BannerImage<'_>>,
   ) {
      note("banner", format!("{plugin:?} {title:?} {body:?}"));
      book().banners.push(Banner {
         title: title.to_owned(),
         body:  body.unwrap_or_default().to_owned(),
      });
   }

   fn choose(
      &self,
      title: Option<&str>,
      message: Option<&str>,
      options: &[LookOfRow],
   ) -> Result<Option<u32>, Denied> {
      ask::<Denied>("choose", format!("{title:?} {message:?} {options:?}"))?;
      Ok(book().picks.pop_front())
   }

   fn copy(&self, text: &str) -> Result<(), Denied> {
      ask::<Denied>("copy", format!("{text:?}"))?;
      book().copied.push(text.to_owned());
      Ok(())
   }

   fn follow_link(&self, url: &str) -> Result<(), Denied> {
      ask::<Denied>("follow_link", format!("{url:?}"))?;
      book().opened.push(url.to_owned());
      Ok(())
   }

   fn show_lock(&self, id: u64, face: &LockFace) -> Result<(), Denied> {
      ask::<Denied>("show_lock", format!("{face:?}"))?;
      book().lock = Some(LockShown {
         id,
         face: face.clone(),
         text: String::new(),
         mood: LockMood::Quiet,
      });
      Ok(())
   }

   fn answer_lock(&self, id: u64, text: &str, mood: LockMood) {
      note("answer_lock", format!("{text:?} {mood:?}"));
      if let Some(lock) = book().lock.as_mut().filter(|lock| lock.id == id) {
         text.clone_into(&mut lock.text);
         lock.mood = mood;
      }
   }

   fn open_lock(&self, id: u64) {
      note("open_lock", String::new());
      book().lock.take_if(|lock| lock.id == id);
   }

   fn memory_use(&self) -> Option<MemoryUse> {
      book().memory
   }

   fn write_in_composer(&self, text: &str) -> Result<(), Denied> {
      ask("write_in_composer", format!("{text:?}"))
   }

   fn put_button(
      &self,
      plugin: &str,
      slot: ButtonSpot,
      id: u64,
      button: &ButtonParts,
   ) -> Result<(), Denied> {
      ask::<Denied>("put_button", format!("{plugin:?} {slot:?} {id} {button:?}"))?;
      let held = Held::Button(slot, id, button.label.clone());
      book().hold(format!("button {id}"), held);
      Ok(())
   }

   fn refresh_button(&self, id: u64, button: &ButtonParts) {
      note("refresh_button", format!("{id} {button:?}"));
      for (_, held) in &mut book().held {
         if let Held::Button(_, known, label) = held
            && *known == id
         {
            label.clone_from(&button.label);
         }
      }
   }

   fn unmount(&self, id: u64) {
      gone("unmount", &id, &format!("button {id}"));
   }

   fn dress_folder(&self, id: u64, folder: u64, url: &str) -> Result<(), Denied> {
      ask("dress_folder", format!("{id} {folder} {url:?}"))
   }

   fn claim_shortcut(&self, id: u64, shortcut: ShortcutPlan) -> Result<(), Denied> {
      ask::<Denied>("claim_shortcut", format!("{id} {shortcut:?}"))?;
      book().hold(format!("shortcut {id}"), Held::Other);
      Ok(())
   }

   fn free_shortcut(&self, id: u64) {
      gone("free_shortcut", &id, &format!("shortcut {id}"));
   }

   fn panels_by_user(&self) -> Result<(), Denied> {
      ask("panels_by_user", String::new())
   }

   fn profile_cards(&self) -> Result<(), Denied> {
      Ok(())
   }

   fn put_panel_up(&self, id: u64, panel: Option<&PanelPlan>) {
      note("put_panel_up", format!("{id} {panel:?}"));
      book().hold_while(panel.is_some(), &format!("panel {id}"));
   }

   fn take_panel_down(&self, id: u64) {
      gone("take_panel_down", &id, &format!("panel {id}"));
   }

   fn open_page(&self, id: u64, page: &PagePlan) -> Result<(), Denied> {
      ask::<Denied>("open_page", format!("{id} {page:?}"))?;
      book().hold(format!("page {id}"), Held::Page(id, Box::new(page.clone())));
      Ok(())
   }

   fn refresh_page(&self, id: u64, page: &PagePlan) {
      note("refresh_page", format!("{id} {page:?}"));
      for (_, held) in &mut book().held {
         if let Held::Page(known, shown) = held
            && *known == id
         {
            **shown = page.clone();
         }
      }
   }

   fn page_command(&self, control: PageCommand) -> Result<(), Denied> {
      ask("page_command", format!("{control:?}"))
   }

   fn take_page_down(&self, id: u64) {
      gone("take_page_down", &id, &format!("page {id}"));
   }

   fn plugin_tab_came(&self, tab: &PluginTab) -> Result<(), Denied> {
      ask::<Denied>("plugin_tab_came", format!("{tab:?}"))?;
      book().hold(format!("tab {}", tab.id), Held::Other);
      Ok(())
   }

   fn fill_tab(&self, tab: &PluginTab, user: u64, id: u64, page: &PagePlan) -> Result<(), Denied> {
      ask("fill_tab", format!("{tab:?} {user} {id} {page:?}"))
   }

   fn plugin_tab_left(&self, tab: &PluginTab) {
      gone("plugin_tab_left", tab, &format!("tab {}", tab.id));
   }

   fn plugin_command_came(&self, command: &PluginCommand) -> Result<(), CommandDenied> {
      ask::<CommandDenied>("plugin_command_came", format!("{command:?}"))?;
      book().hold(format!("command {}", command.id), Held::Other);
      Ok(())
   }

   fn plugin_command_left(&self, id: u64) {
      gone("plugin_command_left", &id, &format!("command {id}"));
   }

   fn hints_added(&self, completions: WasmHints) -> Result<(), Denied> {
      ask::<Denied>("hints_added", format!("{completions:?}"))?;
      book().hold(format!("completions {}", completions.id), Held::Other);
      Ok(())
   }

   fn hints_removed(&self, id: u64) {
      gone("hints_removed", &id, &format!("completions {id}"));
   }

   fn pickers(&self, picker: Picker, on: bool) {
      note("pickers", format!("{picker:?} {on}"));
      book().hold_while(on, &format!("picker {picker:?}"));
   }

   fn watch_double_taps(&self, on: bool) -> Result<(), Denied> {
      ask::<Denied>("watch_double_taps", on.to_string())?;
      book().hold_while(on, "double taps");
      Ok(())
   }

   fn plugin_action_came(&self, action: &PluginAction) -> Result<(), Denied> {
      let label = &action.row.label;
      ask::<Denied>(
         "plugin_action_came",
         format!(
            "{} {:?} {label:?} conditional={}",
            action.plugin, action.target, action.conditional
         ),
      )?;
      let held = Held::Row(action.target, action.id, label.clone());
      book().hold(format!("action {}", action.id), held);
      Ok(())
   }

   fn plugin_action_left(&self, action: &PluginAction) {
      gone(
         "plugin_action_left",
         action,
         &format!("action {}", action.id),
      );
   }

   fn gif_row_added(&self, action: &GifRow) -> Result<(), Denied> {
      ask::<Denied>("gif_row_added", format!("{action:?}"))?;
      book().hold(format!("button on a gif: {}", action.id), Held::Other);
      Ok(())
   }

   fn gif_row_removed(&self, action: &GifRow) {
      gone(
         "gif_row_removed",
         action,
         &format!("button on a gif: {}", action.id),
      );
   }

   fn emoji_action_added(&self, action: &WasmEmojiAction) -> Result<(), Denied> {
      ask::<Denied>("emoji_action_added", format!("{action:?}"))?;
      book().hold(format!("emoji action {}", action.id), Held::Other);
      Ok(())
   }

   fn emoji_action_removed(&self, action: &WasmEmojiAction) {
      gone(
         "emoji_action_removed",
         action,
         &format!("emoji action {}", action.id),
      );
   }

   fn sticker_action_added(&self, action: &WasmStickerAction) -> Result<(), Denied> {
      ask::<Denied>("sticker_action_added", format!("{action:?}"))?;
      book().hold(format!("sticker action {}", action.id), Held::Other);
      Ok(())
   }

   fn sticker_action_removed(&self, action: &WasmStickerAction) {
      gone(
         "sticker_action_removed",
         action,
         &format!("sticker action {}", action.id),
      );
   }

   fn mark_added(&self, decorator: &WasmMark) {
      note("mark_added", placed(decorator));
      book().hold(format!("decorator {}", decorator.id), Held::Other);
   }

   fn redecorate(&self, decorator: &WasmMark, only: Option<u64>) {
      note("redecorate", format!("{} {only:?}", placed(decorator)));
   }

   fn mark_removed(&self, decorator: &WasmMark) {
      gone(
         "mark_removed",
         decorator,
         &format!("decorator {}", decorator.id),
      );
   }

   fn take(&self, plugin: &str, tweak: Tweak) -> Result<Holding, Denied> {
      ask::<Denied>("take", format!("{plugin:?} {tweak:?}"))?;
      Ok(book().keep(Holding::Tweak, Held::Tweak(tweak)))
   }

   fn hide(&self, plugin: &str, id: &str) -> Result<Holding, Denied> {
      ask::<Denied>("hide", format!("{plugin:?} {id:?}"))?;
      Ok(book().keep(Holding::Hidden, Held::Hidden(id.to_owned())))
   }

   fn release_hold(&self, holding: Holding) {
      gone("release_hold", &holding, &format!("{holding:?}"));
   }

   fn wear_look(&self, id: u64, _: Wearer<'_>, look: &Look) -> Result<(), LookDenied> {
      ask::<LookDenied>("wear_look", format!("{id} {look:?}"))?;
      book().hold(format!("look {id}"), Held::Look(look.clone()));
      Ok(())
   }

   fn shows_desktop(&self) -> bool {
      true
   }

   fn bends(&self) -> bool {
      true
   }

   fn look_dropped(&self, id: u64) {
      gone("look_dropped", &id, &format!("look {id}"));
   }

   fn themes(&self) -> Result<Vec<ThemeFacts>, LookDenied> {
      ask::<LookDenied>("themes", String::new())?;
      Ok(Vec::new())
   }

   fn show_theme_folder(&self) -> Result<(), LookDenied> {
      ask("show_theme_folder", String::new())
   }

   fn fonts_here(&self) -> Result<Vec<String>, LookDenied> {
      ask::<LookDenied>("fonts_here", String::new())?;
      Ok(FONTS.map(str::to_owned).to_vec())
   }

   fn import_font(&self, plugin: &str) -> Result<bool, LookDenied> {
      ask::<LookDenied>("import_font", format!("{plugin:?}"))?;
      Ok(false)
   }

   fn add_font(&self, _: &Path, link: &str) -> Result<String, LookDenied> {
      ask::<LookDenied>("add_font", format!("{link:?}"))?;
      Ok(link.trim().to_owned())
   }

   fn set_face(&self, plugin: &str, face: Face) -> Result<(), LookDenied> {
      ask("set_face", format!("{plugin:?} {face:?}"))
   }

   fn restart(&self) -> Result<(), LookDenied> {
      ask("restart", String::new())
   }

   fn watch_voice_entry(&self, on: bool) -> Result<(), Denied> {
      ask::<Denied>("watch_voice_entry", on.to_string())?;
      book().hold_while(on, "voice joins");
      Ok(())
   }

   fn enter_voice(&self, channel: u64) -> Result<(), VoiceRefusal> {
      ask("enter_voice", channel.to_string())
   }
}

fn placed(decorator: &WasmMark) -> String {
   format!(
      "{} {:?} priority={}",
      decorator.plugin, decorator.decoration, decorator.priority
   )
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn the_newest_answer_counts_and_an_unused_one_is_named() {
      let mut book = Book::default();
      book.answer("GET /users/*", 200, b"old".to_vec(), Use::Must);
      book.answer("GET /users/*", 404, b"new".to_vec(), Use::Must);
      book.answer("GET /maybe", 200, Vec::new(), Use::May);
      let answer = book.answer_for("GET /users/7?full=1").unwrap();
      assert_eq!((answer.status, &answer.body[..]), (404, &b"new"[..]));
      assert!(book.answer_for("GET /users/7/profile").is_none());
      assert_eq!(book.never_asked(), ["GET /users/*"]);
   }

   #[test]
   fn holding_the_same_thing_again_replaces_it() {
      let mut book = Book::default();
      book.hold("look 1".to_owned(), Held::Hidden("a".to_owned()));
      book.hold("look 1".to_owned(), Held::Hidden("b".to_owned()));
      assert_eq!(book.names_held(), ["look 1"]);
      assert!(matches!(book.held().next(), Some(Held::Hidden(now)) if now == "b"));
      book.release_hold("look 1");
      assert!(book.names_held().is_empty());
   }

   #[test]
   fn a_request_is_written_down_with_its_body() {
      assert_eq!(asked_for("DELETE /x", b""), "DELETE /x");
      assert_eq!(
         asked_for("PATCH /x", br#"{ "flags" : 4 }"#),
         r#"PATCH /x {"flags":4}"#
      );
      assert_eq!(asked_for("POST /x", b"not json"), "POST /x not json");
   }
}
