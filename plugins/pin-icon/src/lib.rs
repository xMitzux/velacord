use velacord_sdk::{
   Hold,
   Tree,
   events,
   events::{
      Event,
      Heard,
      Only,
   },
   marks::{
      Drawing,
      Notes,
      Piece,
      Place,
      Symbol,
   },
   past,
   rest,
   rest::{
      Endpoint,
      Method,
      Request,
      Route,
      Target,
   },
   stay,
};

const PIN_NOTICE: u64 = 6;
const MUTED: u32 = 0xFF94_9BA4;
const PIN: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M15.1 2.3a1 1 0 0 1 1.4 0l5.2 5.2a1 1 0 0 1 0 1.4l-1 1a1 1 0 0 1-1.1.2l-3.4 3.4.3 3.6a1 1 0 0 1-.3.8l-1.1 1.1a1 1 0 0 1-1.4 0l-3.3-3.3-5.6 5.6a1 1 0 0 1-1.4-1.4l5.6-5.6-3.3-3.3a1 1 0 0 1 0-1.4l1.1-1.1a1 1 0 0 1 .8-.3l3.6.3 3.4-3.4a1 1 0 0 1 .2-1.1z"/></svg>"#;

velacord_sdk::options! {
   show_word = switch(off),
      "Show the word Pinned",
      "Write Pinned next to the pin";
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Header,
   Updated,
   Created,
   Pins,
   PinChange,
}

velacord_sdk::memory! {
   PINNED: Notes<()>;
}

fn note(id: u64, pinned: bool) {
   PINNED.with_borrow_mut(|notes| notes.set(id, pinned.then_some(())));
}

fn pinned_in(message: &Tree) -> Option<(u64, bool)> {
   message.id("id").zip(message.truth("pinned"))
}

fn pinned_by_notice(message: &Tree) -> Option<(u64, bool)> {
   (message.id("type")? == PIN_NOTICE)
      .then(|| message.id("message_reference/message_id"))?
      .map(|id| (id, true))
}

fn pin_change(request: &Request) -> Option<(u64, bool)> {
   let (_, after) = request.path.split_once("/pins/")?;
   let id = request.message.or_else(|| {
      after
         .split(['/', '?'])
         .next()
         .and_then(|id| id.parse().ok())
   })?;
   match request.method {
      Method::Put => Some((id, true)),
      Method::Delete => Some((id, false)),
      _ => None,
   }
}

fn every_channel(method: Method) -> Route {
   Route::to(Target::Path("/channels/".to_owned())).only(method)
}

struct PinIcon;

#[velacord_sdk::plugin(
   options: Options,
   tags: Hook,
   description: "Shows a pin next to pinned messages in chat so you can spot them without opening the pins list",
   version: "1.0.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for PinIcon {
   async fn start() -> Result<(), String> {
      PINNED.with_borrow_mut(|notes| notes.draws_at(Hook::Header, Place::MessageHeader, 10))?;
      let all = Only::ALL;
      events::listen(Hook::Updated, Event::MessageUpdate, all).needed("no message updates")?;
      events::listen(Hook::Created, Event::MessageCreate, all).needed("no new messages")?;
      stay(rest::follow(
         Hook::Pins,
         &Route::to(Endpoint::Pins).only(Method::Get),
      ));
      stay(rest::follow(Hook::PinChange, &every_channel(Method::Put)));
      stay(rest::follow(
         Hook::PinChange,
         &every_channel(Method::Delete),
      ));
      Ok(())
   }

   async fn heard(tag: Hook, message: &Heard) {
      let news = match tag {
         Hook::Created => pinned_by_notice(message),
         _ => pinned_in(message),
      };
      if let Some((id, pinned)) = news {
         note(id, pinned);
      }
   }

   async fn answered(tag: Hook, request: Request, status: u16, body: &Tree) {
      if status / 100 != 2 {
         return;
      }
      if tag == Hook::PinChange {
         if let Some((id, pinned)) = pin_change(&request) {
            note(id, pinned);
         }
      } else {
         for id in body
            .messages()
            .iter()
            .filter_map(|message| message.id("id"))
         {
            note(id, true);
         }
      }
   }

   fn draw(_tag: Hook, id: u64) -> Option<Drawing> {
      PINNED.with_borrow_mut(|notes| notes.of(id, Hook::Header).copied())?;
      let word = Options::load()
         .show_word
         .then(|| Piece::words("Pinned").tinted(MUTED));
      let icon = Piece::icons([Symbol::svg(PIN, MUTED)]);
      Some(Drawing::row([icon].into_iter().chain(word)))
   }

   async fn later(_tag: Hook, id: u64) {
      let message = past::message(id).await;
      note(
         id,
         message.and_then(|message| message.truth("pinned")) == Some(true),
      );
   }

   async fn changed(_key: OptionsKey, _options: Options) {
      PINNED.with_borrow(|notes| notes.redraw(None));
   }
}
