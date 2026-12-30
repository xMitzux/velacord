use std::collections::HashSet;

use velacord_sdk::{
   Hold,
   Spot,
   Tree,
   Verdict,
   app,
   data,
   events,
   events::{
      Event,
      Heard,
   },
   past,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
   },
   screen,
   status,
   stay,
   typing,
   typing::Moment,
};

const CONFIRM_MS: u64 = 60_000;
const WAIT_BEFORE_RESTORE: u32 = 250;
const ZERO_GUILD: &str = "00000000000000000000";

velacord_sdk::options! {
   hide_typing = switch(on),
      "Hide typing while invisible",
      "Others don't see that you are typing while your status is invisible";

   warn_first = switch(on),
      "Warn before my first message while invisible",
      "Holds the first message you send while invisible, because sending shows that you are active. Press Enter again to send it";

   scope as "warnWhere" = one_of Scope {
      *Servers "Only in server channels",
      Everywhere "In servers and DMs",
   },
      "Warn where",
      "Where the warning before your first message applies";
}

#[derive(Clone, Copy)]
struct Settings {
   hide_typing: bool,
   warn_first:  bool,
   scope:       Scope,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   Proto,
   Sessions,
   ChannelCreate,
   Typing,
   Send,
   Restore,
   Channels,
}

struct Held {
   text:    String,
   channel: u64,
   at:      u64,
}

#[derive(Default)]
struct State {
   proto_status:   Option<String>,
   session_status: Option<String>,
   dms:            HashSet<u64>,
   held:           Option<Held>,
   restore:        Option<String>,
   confirmed:      bool,
   settings:       Option<Settings>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn settings_from(options: &Options) -> Settings {
   Settings {
      hide_typing: options.hide_typing,
      warn_first:  options.warn_first,
      scope:       options.scope,
   }
}

fn settings() -> Settings {
   if let Some(known) = STATE.with_borrow(|state| state.settings) {
      return known;
   }
   let fresh = settings_from(&Options::load());
   STATE.with_borrow_mut(|state| state.settings = Some(fresh));
   fresh
}

fn invisible() -> bool {
   STATE.with_borrow(|state| {
      state
         .proto_status
         .as_deref()
         .or(state.session_status.as_deref())
         == Some("invisible")
   })
}

fn set_proto_status(status: String) {
   STATE.with_borrow_mut(|state| {
      if status != "invisible" {
         state.confirmed = false;
         state.held = None;
      }
      state.proto_status = Some(status);
   });
}

fn learn_proto(json: &Tree) {
   if let Some(status) = status::after_change(json) {
      set_proto_status(status);
   }
}

fn learn_ready(json: &Tree) {
   if let Some(status) = status::at_start(json) {
      set_proto_status(status);
   }
}

fn learn_sessions(json: &Tree) {
   if json.sort() != data::Kind::List {
      return;
   }
   let status = json
      .items()
      .iter()
      .find(|session| session.text("session_id").as_deref() == Some("all"))
      .and_then(|session| session.text("status"))
      .filter(|status| !status.is_empty());
   if let Some(status) = status {
      STATE.with_borrow_mut(|state| {
         if state.proto_status.is_none() && status != "invisible" {
            state.confirmed = false;
         }
         state.session_status = Some(status);
      });
   }
}

async fn fetch_status() {
   if STATE.with_borrow(|state| state.proto_status.is_some()) {
      return;
   }
   if let Some(status) = status::current().await
      && STATE.with_borrow(|state| state.proto_status.is_none())
   {
      set_proto_status(status);
   }
}

async fn load_dms() {
   let rows = match past::ask("SELECT k FROM channels WHERE k LIKE ?".to_owned(), vec![
      format!("{ZERO_GUILD}:%"),
   ])
   .await
   {
      Ok(rows) => rows,
      Err(err) => {
         app::note(&format!("invisible-guard: no DM list: {err}"));
         return;
      },
   };
   let found = rows
      .rows
      .iter()
      .filter_map(|row| row.any_text(0)?.split_once(':')?.1.parse::<u64>().ok())
      .collect::<Vec<_>>();
   STATE.with_borrow_mut(|state| state.dms.extend(found));
}

fn learn_channel(json: &Tree) {
   let in_guild = json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing);
   if in_guild {
      return;
   }
   if let Some(channel) = json.id("id") {
      STATE.with_borrow_mut(|state| state.dms.insert(channel));
   }
}

fn before_it_is_sent(text: &str, place: &Spot) -> Verdict {
   let options = settings();
   if !options.warn_first || !invisible() || text.trim().is_empty() {
      return Verdict::Keep;
   }
   let Some(channel) = place.channel else {
      return Verdict::Keep;
   };
   let (is_dm, known) = STATE.with_borrow(|state| (state.dms.contains(&channel), state.confirmed));
   if known || (is_dm && options.scope == Scope::Servers) {
      return Verdict::Keep;
   }
   let at = app::clock();
   let again = STATE.with_borrow_mut(|state| {
      let again = state.held.as_ref().is_some_and(|held| {
         held.channel == channel && held.text == text && at.saturating_sub(held.at) < CONFIRM_MS
      });
      if again {
         state.held = None;
         state.confirmed = true;
      } else {
         state.held = Some(Held {
            text: text.to_owned(),
            channel,
            at,
         });
         state.restore = Some(text.to_owned());
      }
      again
   });
   if again {
      return Verdict::Keep;
   }
   if !is_dm {
      app::later(Hook::Channels, channel);
   }
   screen::toast("You are invisible. Sending shows you are active. Press Enter again to send");
   app::later(Hook::Restore, 0);
   Verdict::Drop
}

async fn restore() {
   app::sleep(WAIT_BEFORE_RESTORE).await;
   let Some(text) = STATE.with_borrow_mut(|state| state.restore.take()) else {
      return;
   };
   if let Err(err) = screen::write(&text) {
      app::note(&format!(
         "invisible-guard: could not put the text back: {}",
         err.name()
      ));
      screen::toast("Your message was not sent. Type it again and press Enter to send it");
   }
}

struct InvisibleGuard;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "While you are invisible, hides your typing and warns you before your first message gives you away",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for InvisibleGuard {
   async fn start() -> Result<(), String> {
      events::watch([
         (Hook::Ready, Event::Ready.name()),
         (Hook::Proto, Event::UserSettingsProtoUpdate.name()),
         (Hook::Sessions, "SESSIONS_REPLACE"),
         (Hook::ChannelCreate, Event::ChannelCreate.name()),
      ]);
      stay(rest::hold_requests(
         Hook::Typing,
         &Route::to(Endpoint::Typing).only(Method::Post),
      ));
      typing::follow(Hook::Send, Moment::Send).hold()?;
      STATE.with_borrow_mut(|state| {
         state.settings = Some(settings_from(&Options::load()));
      });
      load_dms().await;
      fetch_status().await;
      Ok(())
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Ready => learn_ready(&json),
         Hook::Proto => learn_proto(&json),
         Hook::Sessions => learn_sessions(&json),
         Hook::ChannelCreate => learn_channel(&json),
         _ => {},
      }
   }

   fn asked(_tag: Hook, _request: Request, _body: &Tree) -> Verdict {
      if settings().hide_typing && invisible() {
         Verdict::Drop
      } else {
         Verdict::Keep
      }
   }

   fn before_send(_tag: Hook, text: String, place: Spot) -> Verdict {
      before_it_is_sent(&text, &place)
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Restore {
         restore().await;
      } else {
         load_dms().await;
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.settings = Some(settings_from(&options)));
   }
}
