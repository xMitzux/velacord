mod account;
mod detect;
mod label;

use velacord_sdk::{
   Hold,
   Spot,
   Verdict,
   app,
   screen,
   typing::{
      self,
      Moment,
   },
};

use crate::detect::{
   Families,
   find_secret,
};

const SEND: u32 = 1;
const RESTORE: u32 = 2;
const GRACE_MS: u64 = 15_000;
const CALM_DOWN: u32 = 150;

velacord_sdk::options! {
   discord = switch(on),
      "Discord tokens and webhooks",
      "Hold back account tokens and webhook links, which let anyone post or log in as you";

   developer = switch(on),
      "Tokens and keys",
      "Hold back keys for services like GitHub, Google, AWS, Stripe, OpenAI or Telegram, login tokens, and lines like token: … or api key=…";

   private_keys = switch(on),
      "Private keys",
      "Hold back private key blocks such as SSH or certificate keys";

   passwords = switch(on),
      "Passwords",
      "Hold back lines like password=…, pw: …, pin: … or backup codes";

   contact = switch(on),
      "Email addresses and PayPal",
      "Hold back any email address, and lines like email: …, PP: … or PayPal links";
}

impl Options {
   const fn families(&self) -> Families {
      Families {
         discord:      self.discord,
         developer:    self.developer,
         private_keys: self.private_keys,
         passwords:    self.passwords,
         contact:      self.contact,
      }
   }
}

struct Held {
   fingerprint: u64,
   at:          u64,
}

#[derive(Default)]
struct State {
   families: Option<Families>,
   held:     Option<Held>,
   restore:  Option<String>,
}

velacord_sdk::memory! {
   STATE: State;
}

fn fingerprint(text: &str, place: &Spot) -> u64 {
   let mut hash = 0xcbf2_9ce4_8422_2325u64;
   let channel = place.channel.unwrap_or(0).to_le_bytes();
   for byte in text.bytes().chain(channel) {
      hash ^= u64::from(byte);
      hash = hash.wrapping_mul(0x0100_0000_01b3);
   }
   hash
}

fn families() -> Families {
   STATE.with_borrow_mut(|state| {
      *state
         .families
         .get_or_insert_with(|| Options::load().families())
   })
}

struct SecretLeakGuard;

#[velacord_sdk::plugin(
   options: Options,
   description: "Holds back a message that contains a password, token, key, email address or PayPal account and asks you to press Enter again if you really meant to send it",
   version: "1.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SecretLeakGuard {
   async fn start() -> Result<(), String> {
      typing::follow(SEND, Moment::Send).hold()?;
      STATE.with_borrow_mut(|state| {
         state.families = Some(Options::load().families());
      });
      Ok(())
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      let Some(secret) = find_secret(&text, families()) else {
         return Verdict::Keep;
      };
      let print = fingerprint(&text, &place);
      let at = app::clock();
      let confirmed = STATE.with_borrow_mut(|state| {
         let again = state.held.as_ref().is_some_and(|held| {
            held.fingerprint == print && at.saturating_sub(held.at) <= GRACE_MS
         });
         if !again {
            state.held = Some(Held {
               fingerprint: print,
               at,
            });
            state.restore = Some(text);
         }
         again
      });
      if confirmed {
         app::note(&format!(
            "secret-leak-guard: sent {} after confirmation",
            secret.noun()
         ));
         return Verdict::Keep;
      }
      app::note(&format!("secret-leak-guard: held back {}", secret.noun()));
      screen::toast(&format!(
         "That looks like {}. Press Enter again within 15 seconds to send it anyway.",
         secret.noun()
      ));
      app::later(RESTORE, 0);
      Verdict::Drop
   }

   async fn later(tag: u32, _id: u64) {
      if tag != RESTORE {
         return;
      }
      app::sleep(CALM_DOWN).await;
      let Some(text) = STATE.with_borrow_mut(|state| state.restore.take()) else {
         return;
      };
      if let Err(err) = screen::write(&text) {
         app::note(&format!(
            "secret-leak-guard: could not put the text back: {}",
            err.name()
         ));
         screen::copy(&text);
         screen::toast(
            "Your message was not sent. It is on your clipboard if you still want to send it.",
         );
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.families = Some(options.families());
         state.held = None;
      });
      screen::toast("Saved");
   }
}
