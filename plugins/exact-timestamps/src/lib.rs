use velacord_sdk::{
   app,
   clock,
   marks,
   marks::{
      Drawing,
      Marker,
      Place,
   },
};

const MUTED: u32 = 0xFF94_9BA4;
velacord_sdk::options! {
   shape = one_of Shape {
      *Seconds "Time with seconds, like 14:32:07",
      Full "Date and time, like 3 March 2025, 14:32:07",
      Ago "How long ago, like 3 hours ago",
   },
      "Show";
}

velacord_sdk::memory! {
   SHAPE: Cell<Shape> = Shape::Seconds;
   DECORATOR: Option<Marker>;
}

fn label(id: u64) -> String {
   let at = clock::made(id);
   match SHAPE.get() {
      Shape::Seconds => clock::seconds(at),
      Shape::Full => format!("{}, {}", clock::long_date(at), clock::seconds(at)),
      Shape::Ago => {
         let gone = app::clock().saturating_sub(at);
         if gone < 60_000 {
            "just now".to_owned()
         } else {
            format!("{} ago", clock::words(gone))
         }
      },
   }
}

struct ExactTimestamps;

#[velacord_sdk::plugin(
   options: Options,
   description: "Shows the exact time a message was sent, down to the second or with the full date, next to the author's name",
   version: "1.0.2",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ExactTimestamps {
   async fn start() -> Result<(), String> {
      SHAPE.set(Options::load().shape);
      let decorator = marks::add(0u32, Place::MessageHeader, 4).map_err(|_| {
         "This Discord version has no room in message headers for plugins".to_owned()
      })?;
      DECORATOR.set(Some(decorator));
      Ok(())
   }

   fn draw(_tag: u32, id: u64) -> Option<Drawing> {
      if id == 0 {
         return None;
      }
      Some(Drawing::words(label(id), MUTED))
   }

   async fn changed(_key: OptionsKey, options: Options) {
      SHAPE.set(options.shape);
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.refresh(None);
         }
      });
   }
}
