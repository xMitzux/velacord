use std::{
   cell::RefCell,
   collections::VecDeque,
};

use exports::velacord::plugin::ui_handler::Event as UiEvent;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Response,
      Route,
   },
   discord_write::{
      Write,
      WriteMethod,
      intercept_responses,
      send,
   },
   entities::Body,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   host::{
      current_user,
      defer,
   },
   json::Value,
   log::{
      Level,
      write,
   },
   settings,
   storage,
   stores::{
      Cell,
      sql,
   },
   tweaks::{
      Held,
      take,
   },
   types::{
      Icon,
      Place,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      UiError,
      mount,
      toast,
   },
};
use velacord_sdk::{
   Api,
   Event,
   Slot,
   Tweak,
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

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "enabled",
      title = "Always super",
      description = "Every reaction you add goes out as a super reaction",
      default = true
   )]
   enabled:     bool,
   #[setting(
      key = "fallback",
      title = "Fall back to normal",
      description = "Adds a normal reaction when Discord doesn't accept the super one",
      default = true
   )]
   fallback:    bool,
   #[setting(
      key = "show_button",
      title = "Chat bar button",
      description = "A sparkle button in the chat bar switches Always super on and off. Only with Nitro",
      default = true
   )]
   show_button: bool,
}

struct SparkleButton {
   node:     Node,
   _mounted: Mounted,
}

impl SparkleButton {
   fn place(on: bool) -> Result<Self, UiError> {
      let node = Node::create(SWITCH, &face(on))?;
      let mounted = mount(Slot::ComposerActions.name(), &node)?;
      Ok(Self {
         node,
         _mounted: mounted,
      })
   }
}

#[derive(Default)]
struct State {
   nitro:   Option<bool>,
   held:    Option<Held>,
   button:  Option<SparkleButton>,
   refused: VecDeque<String>,
   account: Vec<Subscription>,
   answers: Vec<Interceptor>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn face(on: bool) -> Component {
   Component::Button(Button {
      label:    format!("Always super ({})", if on { "on" } else { "off" }),
      icon:     Some(Icon::Svg(SPARKLES.to_owned())),
      style:    ButtonStyle::Icon,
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
      if let Err(err) = button.node.update(&face(options.enabled)) {
         write(
            Level::Warn,
            &format!("the chat bar button can't change: {}", err.name()),
         );
      }
      return;
   }
   match SparkleButton::place(options.enabled) {
      Ok(button) => state.button = Some(button),
      Err(err) => {
         write(
            Level::Info,
            &format!("no button in the chat bar here: {}", err.name()),
         );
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
         let held = take(Tweak::SuperReactions.name()).map_err(|err| {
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
      write(Level::Warn, &reason);
      toast(&reason);
   }
}

fn tell_without_nitro(account: u64) {
   let key = format!("{WARNED}{account}");
   if storage::get(&key).is_some() {
      return;
   }
   toast("Always super needs Nitro. Your reactions stay normal");
   if let Err(err) = storage::set(&key, "true") {
      write(
         Level::Warn,
         &format!("the Nitro hint can't be remembered: {}", err.name()),
      );
   }
}

fn learn(account: u64, premium: &Value) {
   let nitro = premium.unsigned().unwrap_or(0) > 0;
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

fn learn_from(user: &Value) {
   let account = user.get("id").and_then(|id| id.unsigned());
   if let Some(account) = account.filter(|_| account == current_user())
      && let Some(premium) = user.get("premium_type")
   {
      learn(account, &premium);
   }
}

async fn read_account() {
   let query = "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me'";
   let found = match sql(query.to_owned(), Vec::new()).await {
      Ok(found) => found.rows,
      Err(err) => {
         write(Level::Info, &format!("your account can't be read yet: {err}"));
         return;
      },
   };
   if let Some(Cell::Text(me)) = found.first().and_then(|row| row.first())
      && let Some(me) = Value::parse(me)
   {
      learn_from(&me);
   }
}

fn move_saved_choice() {
   let Some(saved) = storage::get(SAVED) else {
      return;
   };
   let on = saved.trim() == "true";
   if on == Options::load().enabled || settings::set(SAVED, &settings::Value::Switch(on)) {
      storage::delete(SAVED);
   }
}

struct AlwaysSuper;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [discord_write, gateway],
   description: "Turns every reaction you add into a super reaction, with a button in the chat bar for a break",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for AlwaysSuper {
   async fn init() -> Result<(), String> {
      move_saved_choice();
      let everywhere = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let account = vec![
         subscribe(ACCOUNT, Event::Ready.name(), everywhere)?,
         subscribe(ACCOUNT, Event::UserUpdate.name(), everywhere)?,
      ];
      let answers = vec![
         intercept_responses(REACTION, &Route {
            method:   Some(Method::Put),
            endpoint: Api::Reaction.into(),
         }),
         intercept_responses(PROFILE, &Route {
            method:   Some(Method::Get),
            endpoint: Endpoint::Path(Pattern {
               prefix: "/users/@me".to_owned(),
               suffix: Some("/@me".to_owned()),
            }),
         }),
      ];
      STATE.with_borrow_mut(|state| {
         state.account = account;
         state.answers = answers;
      });
      read_account().await;
      apply(&Options::load())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let event = payload.json();
      if payload.event() == Event::Ready.name() {
         if let Some(user) = event.get("user") {
            learn_from(&user);
         }
      } else {
         learn_from(&event);
      }
   }

   async fn discord_rewrite_response(
      tag: u32,
      request: Request,
      status: u16,
      body: &Body,
   ) -> Option<Response> {
      if tag == PROFILE {
         if status == 200 {
            learn_from(&body.json()?);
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
         defer(NORMAL, 0);
      }
      None
   }

   async fn deferred(_tag: u32, _id: u64) {
      let Some(path) = STATE.with_borrow_mut(|state| state.refused.pop_front()) else {
         return;
      };
      let answer = send(Write {
         method: WriteMethod::Put,
         path,
         body: None,
      })
      .await;
      match answer {
         Ok(answer) if answer.status < 300 => {},
         Ok(answer) => {
            write(
               Level::Warn,
               &format!("the normal reaction was refused too, status {}", answer.status),
            );
         },
         Err(err) => {
            write(
               Level::Warn,
               &format!("the normal reaction wasn't sent: {}", err.name()),
            );
         },
      }
   }

   async fn ui_event(_tag: u32, event: UiEvent, _place: Place) {
      if !matches!(event, UiEvent::Press) {
         return;
      }
      let on = !Options::load().enabled;
      if !settings::set(SAVED, &settings::Value::Switch(on)) {
         toast("Always super couldn't be switched");
         return;
      }
      apply_or_tell(&Options::load());
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      apply_or_tell(&options);
   }

   async fn account_switched(_user: u64) {
      STATE.with_borrow_mut(|state| state.nitro = None);
      read_account().await;
      apply_or_tell(&Options::load());
   }
}
