mod account;
mod detect;
mod label;

use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use velacord::plugin::{
   host::{
      defer,
      now,
      sleep,
   },
   log::{
      Level,
      write,
   },
   messages::{
      SendHook,
      hook_send,
   },
   types::Place,
   ui::{
      copy,
      insert_composer,
      toast,
   },
};

use crate::detect::{
   Families,
   find_secret,
};

const SEND: u32 = 1;
const RESTORE: u32 = 2;
const GRACE_MS: u64 = 15_000;
const SETTLE_MS: u32 = 150;

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "discord",
      title = "Discord tokens and webhooks",
      description = "Hold back account tokens and webhook links, which let anyone post or log in as you",
      default = true
   )]
   discord:      bool,
   #[setting(
      key = "developer",
      title = "Tokens and keys",
      description = "Hold back keys for services like GitHub, Google, AWS, Stripe, OpenAI or Telegram, login tokens, and lines like token: … or api key=…",
      default = true
   )]
   developer:    bool,
   #[setting(
      key = "privateKeys",
      title = "Private keys",
      description = "Hold back private key blocks such as SSH or certificate keys",
      default = true
   )]
   private_keys: bool,
   #[setting(
      key = "passwords",
      title = "Passwords",
      description = "Hold back lines like password=…, pw: …, pin: … or backup codes",
      default = true
   )]
   passwords:    bool,
   #[setting(
      key = "contact",
      title = "Email addresses and PayPal",
      description = "Hold back any email address, and lines like email: …, PP: … or PayPal links",
      default = true
   )]
   contact:      bool,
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
   hook:     Option<SendHook>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn fingerprint(text: &str, place: &Place) -> u64 {
   let mut hash = 0xcbf2_9ce4_8422_2325u64;
   let channel = place.channel.unwrap_or(0).to_le_bytes();
   for byte in text.bytes().chain(channel) {
      hash ^= u64::from(byte);
      hash = hash.wrapping_mul(0x0100_0000_01b3);
   }
   hash
}

fn families() -> Families {
   STATE.with_borrow_mut(|state| *state.families.get_or_insert_with(|| Options::load().families()))
}

struct SecretLeakGuard;

#[velacord_sdk::plugin(
   grants: [messages],
   settings: Options,
   description: "Holds back a message that contains a password, token, key, email address or PayPal account and asks you to press Enter again if you really meant to send it",
   version: "1.1.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for SecretLeakGuard {
   async fn init() -> Result<(), String> {
      let hook = hook_send(SEND);
      STATE.with_borrow_mut(|state| {
         state.families = Some(Options::load().families());
         state.hook = Some(hook);
      });
      Ok(())
   }

   fn send(_tag: u32, text: String, place: Place) -> Verdict {
      let Some(secret) = find_secret(&text, families()) else {
         return Verdict::Keep;
      };
      let print = fingerprint(&text, &place);
      let at = now();
      let confirmed = STATE.with_borrow_mut(|state| {
         let again = state
            .held
            .as_ref()
            .is_some_and(|held| held.fingerprint == print && at.saturating_sub(held.at) <= GRACE_MS);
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
         write(Level::Info, &format!("secret-leak-guard: sent {} after confirmation", secret.noun()));
         return Verdict::Keep;
      }
      write(Level::Info, &format!("secret-leak-guard: held back {}", secret.noun()));
      toast(&format!(
         "That looks like {}. Press Enter again within 15 seconds to send it anyway.",
         secret.noun()
      ));
      defer(RESTORE, 0);
      Verdict::Drop
   }

   async fn deferred(tag: u32, _id: u64) {
      if tag != RESTORE {
         return;
      }
      sleep(SETTLE_MS).await;
      let Some(text) = STATE.with_borrow_mut(|state| state.restore.take()) else {
         return;
      };
      if let Err(err) = insert_composer(&text) {
         write(Level::Info, &format!("secret-leak-guard: could not put the text back: {}", err.name()));
         copy(&text);
         toast("Your message was not sent. It is on your clipboard if you still want to send it.");
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| {
         state.families = Some(options.families());
         state.held = None;
      });
      toast("Saved");
   }
}
