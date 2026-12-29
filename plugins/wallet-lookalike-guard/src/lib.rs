use velacord_sdk::ToJson as _;
mod pay;

use std::cell::RefCell;

use velacord_sdk::{
   Spot,
   Verdict,
   app,
   screen,
   store,
   typing::{
      self,
      Moment,
   },
};

const KNOWN: &str = "known";
const MOST_KNOWN: usize = 500;
const CONFIRM_MS: u64 = 60_000;
const RESTORE: u32 = 1;
const RESTORE_DELAY_MS: u32 = 300;

#[derive(Clone, velacord_sdk::FromJson, velacord_sdk::ToJson)]
struct Known {
   head: String,
   tail: String,
   hash: String,
}

struct Held {
   text:    String,
   channel: Option<u64>,
   at:      u64,
}

#[derive(Default)]
struct State {
   known:     Vec<Known>,
   held:      Option<Held>,
   restoring: Option<String>,
   send:      Option<typing::Watch>,
   paste:     Option<typing::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn load_known() -> Vec<Known> {
   store::load::<Vec<Known>>(KNOWN).unwrap_or_default()
}

fn wallets(text: &str) -> Vec<pay::Detail> {
   pay::details(text)
      .into_iter()
      .filter(|detail| detail.kind == pay::Kind::Wallet)
      .collect()
}

fn lookalike(detail: &pay::Detail) -> bool {
   let (head, tail) = detail.ends();
   let hash = detail.fingerprint();
   STATE.with_borrow(|state| {
      state
         .known
         .iter()
         .any(|known| known.head == head && known.tail == tail && known.hash != hash)
   })
}

fn learn(found: &[pay::Detail]) {
   if found.is_empty() {
      return;
   }
   let text = STATE.with_borrow_mut(|state| {
      for detail in found {
         let hash = detail.fingerprint();
         if state.known.iter().any(|known| known.hash == hash) {
            continue;
         }
         let (head, tail) = detail.ends();
         state.known.push(Known { head, tail, hash });
      }
      if state.known.len() > MOST_KNOWN {
         let extra = state.known.len() - MOST_KNOWN;
         state.known.drain(..extra);
      }
      state.known.to_json()
   });
   if let Err(err) = store::write(KNOWN, &text) {
      app::warn(&format!("wallet-lookalike-guard: saving: {}", err.name()));
   }
}

fn confirmed(text: &str, channel: Option<u64>) -> bool {
   STATE.with_borrow_mut(|state| {
      let again = state.held.as_ref().is_some_and(|held| {
         held.text == text
            && held.channel == channel
            && app::clock().saturating_sub(held.at) < CONFIRM_MS
      });
      if again {
         state.held = None;
      }
      again
   })
}

struct WalletLookalikeGuard;

#[velacord_sdk::plugin(
   description: "Stops you from sending a crypto wallet address that starts and ends like one you used before but differs in the middle, the trick behind address poisoning and clipboard stealers",
   warning: "Saves the first and last characters and a fingerprint of up to 500 wallet addresses you sent, on this PC. Nothing is sent anywhere",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for WalletLookalikeGuard {
   async fn start() -> Result<(), String> {
      let paste = match typing::follow(0u32, Moment::Paste) {
         Ok(hook) => Some(hook),
         Err(err) => {
            app::note(&format!(
               "wallet-lookalike-guard: no paste hook: {}",
               err.name()
            ));
            None
         },
      };
      let hook = typing::follow(0u32, Moment::Send)?;
      STATE.with_borrow_mut(|state| {
         state.known = load_known();
         state.send = Some(hook);
         state.paste = paste;
      });
      Ok(())
   }

   fn before_send(_tag: u32, text: String, place: Spot) -> Verdict {
      let found = wallets(&text);
      if found.is_empty() {
         return Verdict::Keep;
      }
      if confirmed(&text, place.channel) || !found.iter().any(lookalike) {
         learn(&found);
         return Verdict::Keep;
      }
      STATE.with_borrow_mut(|state| {
         state.held = Some(Held {
            text:    text.clone(),
            channel: place.channel,
            at:      app::clock(),
         });
         state.restoring = Some(text);
      });
      app::later(RESTORE, 0);
      screen::toast(
         "Not sent: this wallet address looks like one you used before but is a different one. Check every character, then press Enter again",
      );
      Verdict::Drop
   }

   fn before_paste(_tag: u32, text: String, _place: Spot) -> Verdict {
      if wallets(&text).iter().any(lookalike) {
         screen::toast(
            "Careful: the pasted wallet address only looks like one you used before. Something may have swapped it",
         );
      }
      Verdict::Keep
   }

   async fn later(tag: u32, _id: u64) {
      if tag != RESTORE {
         return;
      }
      app::sleep(RESTORE_DELAY_MS).await;
      let Some(text) = STATE.with_borrow_mut(|state| state.restoring.take()) else {
         return;
      };
      if let Err(err) = screen::write(&text) {
         app::warn(&format!(
            "wallet-lookalike-guard: putting the text back: {}",
            err.name()
         ));
         screen::toast("Your message was held back. Type it again to send it anyway");
      }
   }
}
