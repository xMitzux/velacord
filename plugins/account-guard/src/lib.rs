use velacord_sdk::{
   Tree,
   app,
   data::Kind,
   events,
   events::{
      Event,
      Heard,
   },
   past,
   rest,
   rest::{
      Method,
      Request,
      Route,
      Target,
   },
   screen,
   screen::Note,
   stay,
   store,
};

const SNAPSHOT: &str = "account:";
const OWN_CHANGE_MS: u64 = 120_000;
const UNTIL_ACCOUNT_IS_THERE: u32 = 10_000;
const OWN_RESPONSE_WAIT_MS: u32 = 3_000;
const SPAMMER: u64 = 1 << 20;
const QUARANTINED: u64 = 1 << 44;
const RESET_HINT: &str = "If you didn't do this, reset your password with \"Forgot your password?\" on the login screen right away and contact Discord support.";

velacord_sdk::options! {
   username = switch(on),
      "Username changes",
      "Tell you when your username changes";

   standing = switch(on),
      "Account limits",
      "Tell you when Discord marks your account as spam or limits it";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Ready,
   UserUpdate,
   OwnChange,
   Learn,
}

#[derive(Clone, Default, PartialEq, Eq, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Snapshot {
   username: Option<String>,
   email:    Option<String>,
   phone:    Option<String>,
   mfa:      Option<bool>,
   flags:    Option<u64>,
}

#[derive(Default)]
struct State {
   own_change: u64,
}

velacord_sdk::memory! {
   STATE: State;
   LEARNED: Cell<bool>;
}

fn fingerprint(text: &str) -> String {
   let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
   for byte in text.trim().to_lowercase().bytes() {
      hash ^= u64::from(byte);
      hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
   }
   format!("{hash:016x}")
}

fn field_with_text(user: &Tree, key: &str) -> Option<Option<String>> {
   let field = user.field(key)?;
   match field.sort() {
      Kind::Nothing => Some(None),
      Kind::Text => Some(field.as_text().filter(|text| !text.trim().is_empty())),
      _ => None,
   }
}

fn snapshot_of(user: &Tree) -> Snapshot {
   Snapshot {
      username: field_with_text(user, "username").flatten(),
      email:    field_with_text(user, "email")
         .map(|email| email.map_or_else(String::new, |email| fingerprint(&email))),
      phone:    field_with_text(user, "phone")
         .map(|phone| phone.map_or_else(String::new, |phone| fingerprint(&phone))),
      mfa:      user.truth("mfa_enabled"),
      flags:    user.id("flags"),
   }
}

fn user_id(user: &Tree) -> Option<u64> {
   user.id("id")
}

fn key_for(user: u64) -> String {
   format!("{SNAPSHOT}{user}")
}

fn stored(user: u64) -> Option<Snapshot> {
   store::load::<Snapshot>(&key_for(user))
}

fn merged(old: Option<Snapshot>, fresh: &Snapshot) -> Snapshot {
   let old = old.unwrap_or_default();
   Snapshot {
      username: fresh.username.clone().or(old.username),
      email:    fresh.email.clone().or(old.email),
      phone:    fresh.phone.clone().or(old.phone),
      mfa:      fresh.mfa.or(old.mfa),
      flags:    fresh.flags.or(old.flags),
   }
}

fn save(user: u64, snapshot: &Snapshot) {
   if let Err(err) = store::save(&key_for(user), snapshot) {
      app::warn(&format!("account-guard: saving: {err:?}"));
   }
}

fn changed_here_recently() -> bool {
   let last = STATE.with_borrow(|state| state.own_change);
   last != 0 && app::clock().saturating_sub(last) < OWN_CHANGE_MS
}

fn compare(before: &Snapshot, after: &Snapshot, offline: bool) {
   let options = Options::load();
   let own = changed_here_recently();
   let when = if offline {
      " while your Discord wasn't open"
   } else {
      ""
   };
   if !own
      && let (Some(old), Some(new)) = (&before.email, &after.email)
      && old != new
   {
      let title = if new.is_empty() {
         "The email was removed from your account"
      } else if old.is_empty() {
         "An email address was added to your account"
      } else {
         "Your account email was changed"
      };
      screen::notify(&Note::new(title, &format!("This happened{when}. {RESET_HINT}")).stay());
   }
   if !own
      && let (Some(old), Some(new)) = (&before.phone, &after.phone)
      && old != new
   {
      let title = if new.is_empty() {
         "The phone number was removed from your account"
      } else if old.is_empty() {
         "A phone number was added to your account"
      } else {
         "Your account phone number was changed"
      };
      screen::notify(&Note::new(title, &format!("This happened{when}. {RESET_HINT}")).stay());
   }
   if let (Some(old), Some(new)) = (before.mfa, after.mfa)
      && old != new
      && !own
   {
      if new {
         screen::notify(&Note::new(
            "Two-factor authentication is now on",
            "Your account is better protected. If you didn't turn it on, check your account security.",
         ));
      } else {
         screen::notify(
            &Note::new(
               "Two-factor authentication was turned off",
               &format!("Your account is now easier to take over. {RESET_HINT}"),
            )
            .stay(),
         );
      }
   }
   if options.username
      && !own
      && let (Some(old), Some(new)) = (&before.username, &after.username)
      && old != new
   {
      screen::notify(&Note::new(
         "Your username was changed",
         &format!(
            "It is now {new} (it was {old}). If you didn't change it, someone else may be using your account."
         ),
      ));
   }
   if options.standing
      && let (Some(old), Some(new)) = (before.flags, after.flags)
   {
      if new & SPAMMER != 0 && old & SPAMMER == 0 {
         screen::notify(
            &Note::new("Discord marked your account as likely spam", "Your messages may be hidden from others. Check Settings, Privacy and Safety, Account Standing.").stay());
      }
      if new & QUARANTINED != 0 && old & QUARANTINED == 0 {
         screen::notify(
            &Note::new("Discord limited your account", "Some features are locked for now. Check Settings, Privacy and Safety, Account Standing.").stay());
      }
   }
}

fn observed(user: &Tree, offline: bool) {
   let Some(me) = app::me() else {
      return;
   };
   if user_id(user) != Some(me) {
      return;
   }
   let fresh = snapshot_of(user);
   let before = stored(me);
   if let Some(before) = &before {
      compare(before, &fresh, offline);
   }
   save(me, &merged(before, &fresh));
}

async fn learn_silently() {
   loop {
      if let Some(me) = app::me() {
         if stored(me).is_some() {
            return;
         }
         let rows = past::ask(
            "SELECT CAST(v AS TEXT) FROM meta WHERE k = 'me' LIMIT 1".to_owned(),
            Vec::new(),
         )
         .await;
         let user = rows
            .ok()
            .and_then(|rows| rows.rows.first()?.any_text(0))
            .and_then(|text| Tree::parse(&text));
         if let Some(user) = user
            && user_id(&user) == Some(me)
         {
            if stored(me).is_none() {
               save(me, &snapshot_of(&user));
            }
            return;
         }
      }
      app::sleep(UNTIL_ACCOUNT_IS_THERE).await;
   }
}

fn own_route(prefix: &str, method: Method) -> Route {
   Route::to(Target::Path(prefix.to_owned())).only(method)
}

struct AccountGuard;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Warns you when your account email, phone, two-factor login or username changes, or Discord limits your account",
   warning: "Saves your username and a fingerprint of your email and phone number on this PC to notice changes. The fingerprint is not encryption: someone with access to your PC could work out the number or email by trying many",
   version: "1.0.2",
   author: "Velacord",
)]
impl Plugin for AccountGuard {
   async fn start() -> Result<(), String> {
      if !events::watch([
         (Hook::Ready, Event::Ready),
         (Hook::UserUpdate, Event::UserUpdate),
      ]) {
         return Err("no account events".to_owned());
      }
      for (prefix, method) in [
         ("/users/@me", Method::Patch),
         ("/users/@me/mfa", Method::Post),
         ("/users/@me/phone", Method::Post),
         ("/users/@me/phone", Method::Delete),
      ] {
         stay(rest::follow(Hook::OwnChange, &own_route(prefix, method)));
      }
      app::later(Hook::Learn, 0);
      Ok(())
   }

   async fn later(tag: Hook, _id: u64) {
      if tag == Hook::Learn && !LEARNED.replace(true) {
         learn_silently().await;
      }
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Ready => {
            if let Some(user) = json.at("user") {
               observed(&user, true);
            }
         },
         Hook::UserUpdate => {
            app::sleep(OWN_RESPONSE_WAIT_MS).await;
            let user = json.at("user").filter(|user| user.sort() == Kind::Object);
            observed(user.as_ref().unwrap_or(json), false);
         },
         _ => {},
      }
   }

   async fn answered(tag: Hook, _request: Request, status: u16, _body: &Tree) {
      if tag == Hook::OwnChange && (200..300).contains(&status) {
         STATE.with_borrow_mut(|state| state.own_change = app::clock());
      }
   }
}
