use std::{
   cell::RefCell,
   collections::VecDeque,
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
   options::{
      self,
      Value,
   },
   past::{
      self,
      Cell,
   },
   rest::{
      self,
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   screen::{
      self,
      Shown,
      Slot,
   },
   store,
   tweaks::{
      self,
      Kept,
      Tweak,
   },
   view::{
      self,
      Button,
      ButtonLook,
      Node,
      Part,
   },
};

const SWITCH: u32 = 1;
const ACCOUNT: u32 = 2;
const REACTION: u32 = 3;
const PROFILE: u32 = 4;
const NORMAL: u32 = 5;

const SAVED: &str = "enabled";
const WARNED: &str = "nitro_warned_";
const SPARKLES: &str = concat!(
   r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24">"##,
   r##"<path fill="#fff" d="M10 4c.7 5.3 2.700 7.300 8 8-5.300.7-7.300 2.700-8 8-.7-5.300-2.700-7.300-8-8 5.300-.7 7.300-2.700 8-8z"/>"##,
   r##"<path fill="#fff" d="M19 2c.3 2.200 1.100 3 3 3.300-1.900.3-2.700 1.100-3 3.300-.3-2.200-1.100-3-3-3.300 1.900-.3 2.700-1.100 3-3.300z"/>"##,
   r##"<path fill="#fff" d="M18.500 16c.3 1.900.9 2.500 2.800 2.800-1.900.3-2.500.9-2.800 2.800-.3-1.900-.9-2.500-2.800-2.800 1.900-.3 2.500-.9 2.800-2.800z"/>"##,
   "</svg>"
);

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "enabled",
      title = "Always super",
      about = "Every reaction you add goes out as a super reaction",
      usual = true
   )]
   enabled:     bool,
   #[option(
      key = "fallback",
      title = "Fall back to normal",
      about = "Adds a normal reaction when Discord doesn't accept the super one",
      usual = true
   )]
   fallback:    bool,
   #[option(
      key = "show_button",
      title = "Chat bar button",
      about = "A sparkle button in the chat bar switches Always super on and off. Only with Nitro",
      usual = true
   )]
   show_button: bool,
}

struct SparkleButton {
   node:     Node,
   _mounted: Shown,
}

impl SparkleButton {
   fn place(on: bool) -> Result<Self, Trouble> {
      let node = Node::new(SWITCH, &face(on))?;
      let mounted = screen::place(Slot::ComposerActions, &node)?;
      Ok(Self {
         node,
         _mounted: mounted,
      })
   }
}

#[derive(Default)]
struct State {
   nitro:   Option<bool>,
   held:    Option<Kept>,
   button:  Option<SparkleButton>,
   refused: VecDeque<String>,
   account: Vec<Listener>,
   answers: Vec<rest::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn face(on: bool) -> Part {
   Part::Button(Button {
      label:    format!("Always super ({})", if on { "on" } else { "off" }),
      icon:     Some(Icon::Drawn(SPARKLES.to_owned())),
      look:     ButtonLook::Symbol,
      active:   on,
      disabled: false,
   })
}

fn show_button(state: &mut State, options: &Options) {
   if !options.show_button || state.nitro == Some(false) {
      state.button = None;
      return;
   }
   if let Some(button) = &state.button {
      if let Err(err) = button.node.change(&face(options.enabled)) {
         app::warn(&format!("the chat bar button can't change: {}", err.name()));
      }
      return;
   }
   match SparkleButton::place(options.enabled) {
      Ok(button) => state.button = Some(button),
      Err(err) => {
         app::note(&format!("no button in the chat bar here: {}", err.name()));
      },
   }
}

fn apply(options: &Options) -> Result<(), String> {
   STATE.with_borrow_mut(|state| {
      show_button(state, options);
      if !options.enabled || state.nitro == Some(false) {
         state.held = None;
         return Ok(());
      }
      if state.held.is_none() {
         let held = tweaks::take(Tweak::SuperReactions).map_err(|err| {
            format!(
               "Reactions can't be sent as super reactions in this Discord version: {}",
               err.name()
            )
         })?;
         state.held = Some(held);
      }
      Ok(())
   })
}

fn apply_or_tell(options: &Options) {
   if let Err(reason) = apply(options) {
      app::warn(&reason);
      screen::toast(&reason);
   }
}

fn tell_without_nitro(account: u64) {
   let key = format!("{WARNED}{account}");
   if store::read(&key).is_some() {
      return;
   }
   screen::toast("Always super needs Nitro. Your reactions stay normal");
   if let Err(err) = store::write(&key, "true") {
      app::warn(&format!(
         "the Nitro hint can't be remembered: {}",
         err.name()
      ));
   }
}

fn learn(account: u64, premium: &Tree) {
   let nitro = premium.as_id().unwrap_or(0) > 0;
   let changed = STATE.with_borrow_mut(|state| {
      let changed = state.nitro != Some(nitro);
      state.nitro = Some(nitro);
      changed
   });
   if !changed {
      return;
   }
   let options = Options::load();
   apply_or_tell(&options);
   if !nitro && options.enabled {
      tell_without_nitro(account);
   }
}

fn learn_from(user: &Tree) {
   let account = user.id("id");
   if let Some(account) = account.filter(|_| account == app::me())
      && let Some(premium) = user.at("premium_type")
   {
      learn(account, &premium);
   }
}

async fn read_account() {
   let query = "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me'";
   let found = match past::ask(query.to_owned(), Vec::new()).await {
      Ok(found) => found.rows,
      Err(err) => {
         app::note(&format!("your account can't be read yet: {err}"));
         return;
      },
   };
   if let Some(Cell::Text(me)) = found.first().and_then(|row| row.first())
      && let Some(me) = Tree::parse(me)
   {
      learn_from(&me);
   }
}

fn move_saved_choice() {
   let Some(saved) = store::read(SAVED) else {
      return;
   };
   let on = saved.trim() == "true";
   if on == Options::load().enabled || options::change(SAVED, &Value::Switch(on)) {
      store::forget(SAVED);
   }
}

struct AlwaysSuper;

#[velacord_sdk::plugin(
   options: Options,
   description: "Turns every reaction you add into a super reaction, with a button in the chat bar for a break",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AlwaysSuper {
   async fn start() -> Result<(), String> {
      move_saved_choice();
      let everywhere = Only::ALL;
      let account = vec![
         events::listen(ACCOUNT, Event::Ready, everywhere)?,
         events::listen(ACCOUNT, Event::UserUpdate, everywhere)?,
      ];
      let answers = vec![
         rest::hold_answers(REACTION, &Route::to(Endpoint::Reaction).only(Method::Put)),
         rest::hold_answers(
            PROFILE,
            &Route::to(Target::Around(("/users/@me".to_owned(), "/@me".to_owned())))
               .only(Method::Get),
         ),
      ];
      STATE.with_borrow_mut(|state| {
         state.account = account;
         state.answers = answers;
      });
      read_account().await;
      apply(&Options::load())
   }

   async fn heard(_tag: u32, payload: &Heard) {
      let event = payload;
      if payload.is(Event::Ready) {
         if let Some(user) = event.at("user") {
            learn_from(&user);
         }
      } else {
         learn_from(&event);
      }
   }

   async fn held(tag: u32, request: Request, status: u16, body: &Tree) -> Option<(u16, String)> {
      if tag == PROFILE {
         if status == 200 {
            learn_from(&body.at("")?);
         }
         return None;
      }
      let was_super = request
         .query
         .iter()
         .any(|(name, value)| name == "type" && value == "1");
      let options = Options::load();
      if was_super && options.enabled && options.fallback && matches!(status, 400 | 402 | 403) {
         let path = request.path.split('?').next().unwrap_or_default();
         STATE.with_borrow_mut(|state| state.refused.push_back(format!("{path}?type=0")));
         app::later(NORMAL, 0);
      }
      None
   }

   async fn later(_tag: u32, _id: u64) {
      let Some(path) = STATE.with_borrow_mut(|state| state.refused.pop_front()) else {
         return;
      };
      let answer = rest::send(Method::Put, path, None).await;
      match answer {
         Ok(answer) if answer.status < 300 => {},
         Ok(answer) => {
            app::warn(&format!(
               "the normal reaction was refused too, status {}",
               answer.status
            ));
         },
         Err(err) => {
            app::warn(&format!("the normal reaction wasn't sent: {}", err.name()));
         },
      }
   }

   async fn touched(_tag: u32, event: view::Touch, _place: Spot) {
      if !matches!(event, view::Touch::Pressed) {
         return;
      }
      let on = !Options::load().enabled;
      if !options::change(SAVED, &Value::Switch(on)) {
         screen::toast("Always super couldn't be switched");
         return;
      }
      apply_or_tell(&Options::load());
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply_or_tell(&options);
   }

   async fn account(_user: u64) {
      STATE.with_borrow_mut(|state| state.nitro = None);
      read_account().await;
      apply_or_tell(&Options::load());
   }
}
