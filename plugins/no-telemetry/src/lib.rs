use std::cell::RefCell;

use velacord_sdk::{
   Tree,
   Verdict,
   rest::{
      self,
      Method,
      Request,
      Route,
      Target,
   },
};

const NO_CONTENT: u16 = 204;

thread_local! {
   static GATES: RefCell<Vec<rest::Watch>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Tag)]
enum Hook {
   Events,
   Counters,
}

impl Hook {
   const fn path(self) -> &'static str {
      match self {
         Self::Events => "/science",
         Self::Counters => "/metrics",
      }
   }

   fn blocked(self) -> bool {
      let options = Options::load();
      match self {
         Self::Events => options.science,
         Self::Counters => options.metrics,
      }
   }

   fn gate(self) -> rest::Watch {
      rest::hold_requests(
         self,
         &Route::to(Target::Path(self.path().to_owned())).only(Method::Post),
      )
   }
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "science",
      title = "Block analytics events",
      about = "Reports about what you click and open in Discord",
      usual = true
   )]
   science: bool,
   #[option(
      key = "metrics",
      title = "Block client metrics",
      about = "Reports about how fast Discord runs and which errors it had",
      usual = true
   )]
   metrics: bool,
}

struct NoTelemetry;

#[velacord_sdk::plugin(
   tags: Hook,
   options: Options,
   description: "Keeps Discord's reports about how you use the app and how it runs on your PC. Everything else is still sent",
   version: "0.1.2",
   author: "Velacord",
)]
impl Plugin for NoTelemetry {
   async fn start() -> Result<(), String> {
      GATES.set(vec![Hook::Events.gate(), Hook::Counters.gate()]);
      Ok(())
   }

   fn asked(tag: Hook, _request: Request, _body: &Tree) -> Verdict {
      if !tag.blocked() {
         return Verdict::Keep;
      }
      rest::answer_instead(NO_CONTENT, "");
      Verdict::Drop
   }
}
