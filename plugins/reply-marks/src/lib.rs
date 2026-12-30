use velacord_sdk::{
   Hold,
   Tree,
   Trouble,
   app,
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
   past,
   recent::Recent,
};

const HEADER: u32 = 1;
const BODY: u32 = 2;
const CREATED: u32 = 3;
const LOOKUP: u32 = 4;
const REPLY: u64 = 19;
const AUTHORS_KEPT: usize = 4096;

impl Shade {
   const fn rgb(self) -> u32 {
      match self {
         Self::Blue => 0x5DADEC,
         Self::Green => 0x57F287,
         Self::Pink => 0xEB459E,
         Self::Gold => 0xF0B232,
         Self::Purple => 0xB18CFF,
      }
   }
}

velacord_sdk::options! {
   shade = one_of Shade {
      *Blue "Blue",
      Green "Green",
      Pink "Pink",
      Gold "Gold",
      Purple "Purple",
   },
      "Color",
      "The color of the mark";

   tint = switch(off),
      "Color the message text too",
      "Gives the text of replies to you a light shade of the same color";

   pinged = switch(off),
      "Also mark replies that pinged you",
      "Discord already highlights those, so they are left alone unless you turn this on";
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ping {
   Loud,
   Silent,
}

#[derive(Default)]
struct State {
   replies: Notes<Ping>,
   color:   u32,
   tint:    bool,
   pinged:  bool,
}

velacord_sdk::memory! {
   STATE: State;
   AUTHORS: Recent<u64> = Recent::new(AUTHORS_KEPT);
}

fn apply(options: &Options) {
   STATE.with_borrow_mut(|state| {
      state.color = options.shade.rgb();
      state.tint = options.tint;
      state.pinged = options.pinged;
      state.replies.redraw(None);
   });
}

fn note(id: u64, reply: Option<Ping>) {
   STATE.with_borrow_mut(|state| state.replies.set(id, reply));
}

async fn who_wrote(message: u64) -> Option<u64> {
   let known = AUTHORS.with_borrow(|authors| authors.get(message).copied());
   match known {
      Some(author) => Some(author),
      None => past::message(message).await?.id("author/id"),
   }
}

async fn reply_to_me(message: &Tree) -> Option<Ping> {
   let me = app::me()?;
   if message.id("type")? != REPLY || message.author() == Some(me) {
      return None;
   }
   let original = message.id("message_reference/message_id")?;
   let answered = match message.id("referenced_message/author/id") {
      Some(author) => author,
      None => who_wrote(original).await?,
   };
   (answered == me).then(|| {
      if message.ids("mentions/*/id").contains(&me) {
         Ping::Loud
      } else {
         Ping::Silent
      }
   })
}

struct ReplyMarks;

#[velacord_sdk::plugin(
   options: Options,
   description: "Marks replies to your messages in a color of your choice, also the ones that didn't ping you",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ReplyMarks {
   async fn start() -> Result<(), String> {
      STATE.with_borrow_mut(|state| {
         state.replies.draws_at(HEADER, Place::MessageHeader, 4)?;
         if let Err(err) = state.replies.draws_at(BODY, Place::MessageText, 0) {
            app::note(&format!("the text stays without its color: {}", err.name()));
         }
         Ok::<_, Trouble>(())
      })?;
      let all = Only::ALL;
      events::listen(CREATED, Event::MessageCreate, all).offer("no new messages");
      apply(&Options::load());
      Ok(())
   }

   fn draw(tag: u32, id: u64) -> Option<Drawing> {
      STATE.with_borrow_mut(|state| {
         let ping = *state.replies.of(id, LOOKUP)?;
         if ping == Ping::Loud && !state.pinged {
            None
         } else if tag == BODY {
            state.tint.then(|| Drawing::wash(0x6600_0000 | state.color))
         } else {
            Some(Drawing::words("replied to you", 0xFF00_0000 | state.color))
         }
      })
   }

   async fn later(_tag: u32, id: u64) {
      if let Some(message) = past::message(id).await {
         note(id, reply_to_me(&message).await);
      }
   }

   async fn heard(_tag: u32, message: &Heard) {
      let Some(id) = message.id("id") else {
         return;
      };
      if let Some(author) = message.author() {
         AUTHORS.with_borrow_mut(|authors| authors.keep(id, author));
      }
      note(id, reply_to_me(message).await);
   }

   async fn changed(_key: OptionsKey, options: Options) {
      apply(&options);
   }
}
