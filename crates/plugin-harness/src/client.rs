use std::{
   collections::{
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
      LazyLock,
      Mutex,
      MutexGuard,
      PoisonError,
   },
};

use phoenix_hook::image::Image;
use phoenix_runtime::{
   BannerPicture,
   ButtonSpec,
   ChoiceSpec,
   CommandRefusal,
   Face,
   Here,
   Holding,
   Look,
   LookError,
   MenuTarget,
   MountSlot,
   Notice,
   PageControl,
   PageSpec,
   PanelSpec,
   Picker,
   Platform,
   ShortcutSpec,
   ThemeInfo,
   Tweak,
   UiRefusal,
   VoiceRefusal,
   WasmAction,
   WasmCommand,
   WasmCompletions,
   WasmDecorator,
   WasmEmojiAction,
   WasmGifAction,
   WasmStickerAction,
   WasmTab,
   account::FrontAccount,
   discord::{
      Authorization,
      DiscordError,
   },
   fetch::{
      FetchError,
      Request,
      Response,
   },
   store::{
      self,
      Rows,
      StoreError,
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

pub enum Held {
   Row(MenuTarget, u64, String),
   Button(MountSlot, u64, String),
   Page(u64, Box<PageSpec>),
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
      self.let_go(&name);
      self.held.push((name, held));
   }

   fn let_go(&mut self, name: &str) {
      self.held.retain(|(known, _)| known != name);
   }

   fn hold_while(&mut self, on: bool, name: &str) {
      if on {
         self.hold(name.to_owned(), Held::Other);
      } else {
         self.let_go(name);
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

impl Refusal for UiRefusal {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for LookError {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for VoiceRefusal {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for CommandRefusal {
   const MISSING: Self = Self::NotOnThisPlatform;
}

impl Refusal for DiscordError {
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
   book().let_go(name);
}

pub struct Client;

impl Platform for Client {
   fn host(&self) -> (&'static str, &'static str) {
      let host = book().host;
      (host.os(), host.arch())
   }

   fn front_account(&self) -> FrontAccount {
      FrontAccount::User(ME)
   }

   fn here(&self) -> Here {
      Here {
         guild:   None,
         channel: world().open.map(|channel| channel.to_string()),
      }
   }

   fn staff(&self, _: &'static Image<'static>) {}

   fn gateway(&self, _: *mut c_void) {}

   fn started(&self, _: bool, _: &[String]) {}

   fn refresh(&self) {}

   fn send(&self, request: &Request) -> Result<Response, FetchError> {
      note("http", format!("{} {}", request.method, request.url));
      let answer = book().answer_for(&request.url);
      answer.ok_or_else(|| {
         FetchError::Platform {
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
   ) -> Result<Response, DiscordError> {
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
      answer.ok_or(DiscordError::NoSession)
   }

   fn authorize(&self, _: &Authorization) -> Result<String, DiscordError> {
      Err(DiscordError::Unsupported)
   }

   fn command(&self, name: &str, request: &str) -> Result<String, DiscordError> {
      ask::<DiscordError>("command", request.to_owned())?;
      let known = book()
         .commands
         .as_ref()
         .is_none_or(|names| names.contains(name));
      if !known {
         return Err(DiscordError::Command {
            name:    name.to_owned(),
            message: "this Discord build has no such command".to_owned(),
         });
      }
      let answer = commands::answer(&mut world(), request);
      let answer = answer.ok_or_else(|| {
         DiscordError::CommandPending {
            name: name.to_owned(),
         }
      })?;
      Ok(format!(r#"{{"ok":{answer}}}"#))
   }

   fn query(&self, database: &Path, sql: &str, values: &[String]) -> Result<Rows, StoreError> {
      note("query", sql.to_owned());
      cache::write(&world(), database).map_err(|err| StoreError::Backend(Box::new(err)))?;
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
      _: Option<BannerPicture<'_>>,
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
      options: &[ChoiceSpec],
   ) -> Result<Option<u32>, UiRefusal> {
      ask::<UiRefusal>("choose", format!("{title:?} {message:?} {options:?}"))?;
      Ok(book().picks.pop_front())
   }

   fn copy(&self, text: &str) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("copy", format!("{text:?}"))?;
      book().copied.push(text.to_owned());
      Ok(())
   }

   fn open_url(&self, url: &str) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("open_url", format!("{url:?}"))?;
      book().opened.push(url.to_owned());
      Ok(())
   }

   fn insert_composer(&self, text: &str) -> Result<(), UiRefusal> {
      ask("insert_composer", format!("{text:?}"))
   }

   fn mount_button(
      &self,
      plugin: &str,
      slot: MountSlot,
      id: u64,
      button: &ButtonSpec,
   ) -> Result<(), UiRefusal> {
      ask::<UiRefusal>(
         "mount_button",
         format!("{plugin:?} {slot:?} {id} {button:?}"),
      )?;
      let held = Held::Button(slot, id, button.label.clone());
      book().hold(format!("button {id}"), held);
      Ok(())
   }

   fn update_button(&self, id: u64, button: &ButtonSpec) {
      note("update_button", format!("{id} {button:?}"));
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

   fn set_folder_icon(&self, id: u64, folder: u64, url: &str) -> Result<(), UiRefusal> {
      ask("set_folder_icon", format!("{id} {folder} {url:?}"))
   }

   fn add_shortcut(&self, id: u64, shortcut: ShortcutSpec) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("add_shortcut", format!("{id} {shortcut:?}"))?;
      book().hold(format!("shortcut {id}"), Held::Other);
      Ok(())
   }

   fn remove_shortcut(&self, id: u64) {
      gone("remove_shortcut", &id, &format!("shortcut {id}"));
   }

   fn user_panels(&self) -> Result<(), UiRefusal> {
      ask("user_panels", String::new())
   }

   fn profile_cards(&self) -> Result<(), UiRefusal> {
      Ok(())
   }

   fn show_user_panel(&self, id: u64, panel: Option<&PanelSpec>) {
      note("show_user_panel", format!("{id} {panel:?}"));
      book().hold_while(panel.is_some(), &format!("panel {id}"));
   }

   fn remove_user_panel(&self, id: u64) {
      gone("remove_user_panel", &id, &format!("panel {id}"));
   }

   fn open_page(&self, id: u64, page: &PageSpec) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("open_page", format!("{id} {page:?}"))?;
      book().hold(format!("page {id}"), Held::Page(id, Box::new(page.clone())));
      Ok(())
   }

   fn update_page(&self, id: u64, page: &PageSpec) {
      note("update_page", format!("{id} {page:?}"));
      for (_, held) in &mut book().held {
         if let Held::Page(known, shown) = held
            && *known == id
         {
            **shown = page.clone();
         }
      }
   }

   fn page_control(&self, control: PageControl) -> Result<(), UiRefusal> {
      ask("page_control", format!("{control:?}"))
   }

   fn close_page(&self, id: u64) {
      gone("close_page", &id, &format!("page {id}"));
   }

   fn tab_added(&self, tab: &WasmTab) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("tab_added", format!("{tab:?}"))?;
      book().hold(format!("tab {}", tab.id), Held::Other);
      Ok(())
   }

   fn show_tab(&self, tab: &WasmTab, user: u64, id: u64, page: &PageSpec) -> Result<(), UiRefusal> {
      ask("show_tab", format!("{tab:?} {user} {id} {page:?}"))
   }

   fn tab_removed(&self, tab: &WasmTab) {
      gone("tab_removed", tab, &format!("tab {}", tab.id));
   }

   fn command_added(&self, command: &WasmCommand) -> Result<(), CommandRefusal> {
      ask::<CommandRefusal>("command_added", format!("{command:?}"))?;
      book().hold(format!("command {}", command.id), Held::Other);
      Ok(())
   }

   fn command_removed(&self, id: u64) {
      gone("command_removed", &id, &format!("command {id}"));
   }

   fn completions_added(&self, completions: WasmCompletions) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("completions_added", format!("{completions:?}"))?;
      book().hold(format!("completions {}", completions.id), Held::Other);
      Ok(())
   }

   fn completions_removed(&self, id: u64) {
      gone("completions_removed", &id, &format!("completions {id}"));
   }

   fn pickers(&self, picker: Picker, on: bool) {
      note("pickers", format!("{picker:?} {on}"));
      book().hold_while(on, &format!("picker {picker:?}"));
   }

   fn double_taps(&self, on: bool) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("double_taps", on.to_string())?;
      book().hold_while(on, "double taps");
      Ok(())
   }

   fn action_added(&self, action: &WasmAction) -> Result<(), UiRefusal> {
      let label = &action.row.label;
      ask::<UiRefusal>(
         "action_added",
         format!(
            "{} {:?} {label:?} conditional={}",
            action.plugin, action.target, action.conditional
         ),
      )?;
      let held = Held::Row(action.target, action.id, label.clone());
      book().hold(format!("action {}", action.id), held);
      Ok(())
   }

   fn action_removed(&self, action: &WasmAction) {
      gone("action_removed", action, &format!("action {}", action.id));
   }

   fn gif_action_added(&self, action: &WasmGifAction) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("gif_action_added", format!("{action:?}"))?;
      book().hold(format!("gif action {}", action.id), Held::Other);
      Ok(())
   }

   fn gif_action_removed(&self, action: &WasmGifAction) {
      gone(
         "gif_action_removed",
         action,
         &format!("gif action {}", action.id),
      );
   }

   fn emoji_action_added(&self, action: &WasmEmojiAction) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("emoji_action_added", format!("{action:?}"))?;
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

   fn sticker_action_added(&self, action: &WasmStickerAction) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("sticker_action_added", format!("{action:?}"))?;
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

   fn decorator_added(&self, decorator: &WasmDecorator) {
      note("decorator_added", placed(decorator));
      book().hold(format!("decorator {}", decorator.id), Held::Other);
   }

   fn redecorate(&self, decorator: &WasmDecorator, only: Option<u64>) {
      note("redecorate", format!("{} {only:?}", placed(decorator)));
   }

   fn decorator_removed(&self, decorator: &WasmDecorator) {
      gone(
         "decorator_removed",
         decorator,
         &format!("decorator {}", decorator.id),
      );
   }

   fn take(&self, plugin: &str, tweak: Tweak) -> Result<Holding, UiRefusal> {
      ask::<UiRefusal>("take", format!("{plugin:?} {tweak:?}"))?;
      Ok(book().keep(Holding::Tweak, Held::Tweak(tweak)))
   }

   fn hide(&self, plugin: &str, id: &str) -> Result<Holding, UiRefusal> {
      ask::<UiRefusal>("hide", format!("{plugin:?} {id:?}"))?;
      Ok(book().keep(Holding::Hidden, Held::Hidden(id.to_owned())))
   }

   fn let_go(&self, holding: Holding) {
      gone("let_go", &holding, &format!("{holding:?}"));
   }

   fn set_look(&self, id: u64, look: &Look) -> Result<(), LookError> {
      ask::<LookError>("set_look", format!("{id} {look:?}"))?;
      book().hold(format!("look {id}"), Held::Look(look.clone()));
      Ok(())
   }

   fn drop_look(&self, id: u64) {
      gone("drop_look", &id, &format!("look {id}"));
   }

   fn themes(&self) -> Result<Vec<ThemeInfo>, LookError> {
      ask::<LookError>("themes", String::new())?;
      Ok(Vec::new())
   }

   fn open_themes_folder(&self) -> Result<(), LookError> {
      ask("open_themes_folder", String::new())
   }

   fn font_families(&self) -> Result<Vec<String>, LookError> {
      ask::<LookError>("font_families", String::new())?;
      Ok(FONTS.map(str::to_owned).to_vec())
   }

   fn import_font(&self, plugin: &str) -> Result<bool, LookError> {
      ask::<LookError>("import_font", format!("{plugin:?}"))?;
      Ok(false)
   }

   fn add_font(&self, _: &Path, link: &str) -> Result<String, LookError> {
      ask::<LookError>("add_font", format!("{link:?}"))?;
      Ok(link.trim().to_owned())
   }

   fn set_face(&self, plugin: &str, face: Face) -> Result<(), LookError> {
      ask("set_face", format!("{plugin:?} {face:?}"))
   }

   fn restart(&self) -> Result<(), LookError> {
      ask("restart", String::new())
   }

   fn voice_joins(&self, on: bool) -> Result<(), UiRefusal> {
      ask::<UiRefusal>("voice_joins", on.to_string())?;
      book().hold_while(on, "voice joins");
      Ok(())
   }

   fn join_voice(&self, channel: u64) -> Result<(), VoiceRefusal> {
      ask("join_voice", channel.to_string())
   }
}

fn placed(decorator: &WasmDecorator) -> String {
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
      book.let_go("look 1");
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
