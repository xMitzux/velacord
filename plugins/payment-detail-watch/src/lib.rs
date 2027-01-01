mod friends;
mod pay;

use velacord_sdk::{
   Hold,
   Tree,
   app,
   data,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Place,
   },
   screen,
   screen::Note,
   store,
};

const RED: u32 = 0xFFF2_3F43;
const MOST_PER_PERSON: usize = 20;
#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Messages,
   Relations,
   Header,
}

velacord_sdk::options! {
   servers = switch(off),
      "Also in servers",
      "Watch payment details people post in servers too, not only in DMs and group chats";

   mark = switch(on),
      "Mark the message",
      "Put a warning in the header of the message with the changed details";
}

velacord_sdk::memory! {
   CHANGED: Notes<()>;
}

fn key(user: u64) -> String {
   format!("u:{user}")
}

fn seen(user: u64) -> Vec<String> {
   store::load::<Vec<String>>(&key(user)).unwrap_or_default()
}

fn store(user: u64, list: &[String]) {
   if let Err(err) = store::save(&key(user), list) {
      app::warn(&format!("payment-detail-watch: saving: {}", err.name()));
   }
}

fn its_name(author: &Tree) -> String {
   ["global_name", "username"]
      .into_iter()
      .find_map(|key| author.text(key).filter(|name| !name.trim().is_empty()))
      .unwrap_or_else(|| "Someone".to_owned())
}

fn check(json: &Tree) {
   let options = Options::load();
   let is_on_that_server = json
      .at("guild_id")
      .is_some_and(|guild| guild.sort() != data::Kind::Nothing);
   if is_on_that_server && !options.servers {
      return;
   }
   let Some(author) = json.at("author") else {
      return;
   };
   let Some(user) = author.id("id") else {
      return;
   };
   if Some(user) == app::me() {
      return;
   }
   let content = json.text("content").unwrap_or_default();
   let found = pay::details(&content);
   if found.is_empty() {
      return;
   }
   let mut known = seen(user);
   let mut changed = Vec::new();
   for detail in &found {
      let print = detail.fingerprint();
      if known.contains(&print) {
         continue;
      }
      if known.iter().any(|old| old.starts_with(detail.kind.code())) {
         changed.push(detail.clone());
      }
      known.push(print);
   }
   if known.len() > MOST_PER_PERSON {
      let extra = known.len() - MOST_PER_PERSON;
      known.drain(..extra);
   }
   store(user, &known);
   if changed.is_empty() {
      return;
   }
   if options.mark
      && let Some(id) = json.id("id")
   {
      CHANGED.with_borrow_mut(|notes| notes.set(id, Some(())));
   }
   let what = changed
      .iter()
      .map(|detail| format!("a new {} ({})", detail.kind.words(), detail.hint()))
      .collect::<Vec<_>>()
      .join(" and ");
   let friend = friends::is_friend(user);
   let advice = if friend {
      "If you pay them, confirm it with them another way first, their account may be hacked"
   } else {
      "Check with them another way before you send money"
   };
   screen::notify(
      &Note::new(
         "Payment details changed",
         &format!(
            "{} sent {what}, different from what they sent before. {advice}",
            its_name(&author)
         ),
      )
      .stay(),
   );
}

struct PaymentDetailWatch;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Remembers the bank accounts, wallet addresses and PayPal links people send you and warns you when someone suddenly sends different ones, a classic sign of fraud or a hacked friend",
   version: "1.0.2",
   author: "Velacord",
   warning: "Saves who sent you payment details and a fingerprint of each on this PC, not the details themselves",
   enabled: false,
)]
impl Plugin for PaymentDetailWatch {
   async fn start() -> Result<(), String> {
      let all = Only::ALL;
      events::listen(Hook::Messages, Event::MessageCreate, all).hold()?;
      events::watch(friends::EVENTS.map(|event| (Hook::Relations, event)));
      CHANGED
         .with_borrow_mut(|notes| notes.draws_at(Hook::Header, Place::MessageHeader, 0))
         .offer("the name stays without its mark");
      friends::load().await;
      Ok(())
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      CHANGED
         .with_borrow(|notes| notes.known(id).is_some())
         .then(|| Drawing::words("changed payment details", RED))
   }

   async fn heard(tag: Hook, payload: &Heard) {
      let json = payload;
      match tag {
         Hook::Messages => check(&json),
         Hook::Relations => friends::handle(&payload.name, &json),
         Hook::Header => {},
      }
   }

   async fn account(_user: u64) {
      friends::load().await;
   }
}
