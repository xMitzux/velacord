mod clock;

use std::cell::{
   Cell as Flag,
   RefCell,
};

use velacord::plugin::{
   host::{
      local_offset,
      now,
   },
   ui::{
      Decorator,
      Piece,
      Rendered,
      decorate,
   },
};
use velacord_sdk::Decoration;

use crate::clock::{
   date,
   snowflake_ms,
   span,
};

const MUTED: u32 = 0xFF94_9BA4;
const DAY_MS: i64 = 86_400_000;

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum Shape {
   #[choice(value = "seconds", label = "Time with seconds, like 14:32:07")]
   Seconds,
   #[choice(value = "full", label = "Date and time, like 3 March 2025, 14:32:07")]
   Full,
   #[choice(value = "ago", label = "How long ago, like 3 hours ago")]
   Ago,
}

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(key = "shape", title = "Show", default = Shape::Seconds)]
   shape: Shape,
}

thread_local! {
   static SHAPE: Flag<Shape> = const { Flag::new(Shape::Seconds) };
   static DECORATOR: RefCell<Option<Decorator>> = const { RefCell::new(None) };
}

fn clock_time(at: u64) -> String {
   let offset = i64::from(local_offset(at).unwrap_or(0)) * 1000;
   let ms = (i64::try_from(at).unwrap_or(0) + offset).rem_euclid(DAY_MS);
   format!("{:02}:{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60)
}

fn label(id: u64) -> String {
   let at = snowflake_ms(id);
   match SHAPE.get() {
      Shape::Seconds => clock_time(at),
      Shape::Full => format!("{}, {}", date(at), clock_time(at)),
      Shape::Ago => {
         let gone = now().saturating_sub(at);
         if gone < 60_000 { "just now".to_owned() } else { format!("{} ago", span(gone)) }
      },
   }
}

struct ExactTimestamps;

#[velacord_sdk::plugin(
   grants: [],
   settings: Options,
   description: "Shows the exact time a message was sent, down to the second or with the full date, next to the author's name",
   version: "1.0.0",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for ExactTimestamps {
   async fn init() -> Result<(), String> {
      SHAPE.set(Options::load().shape);
      let decorator = decorate(0, Decoration::MessageHeader.name(), 4)
         .map_err(|_| "This Discord version has no room in message headers for plugins".to_owned())?;
      DECORATOR.set(Some(decorator));
      Ok(())
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      if id == 0 {
         return None;
      }
      Some(Rendered {
         pieces: vec![Piece {
            text:  label(id),
            color: Some(MUTED),
            icons: Vec::new(),
         }],
         tint:   None,
      })
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      SHAPE.set(options.shape);
      DECORATOR.with_borrow(|decorator| {
         if let Some(decorator) = decorator {
            decorator.invalidate(None);
         }
      });
   }
}
