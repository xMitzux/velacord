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
   stay,
};

const NO_CONTENT: u16 = 204;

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

velacord_sdk::options! {
   science = switch(on),
      "No reports about your clicks",
      "Reports about what you click and open in Discord";

   metrics = switch(on),
      "No reports about speed and errors",
      "Reports about how fast Discord runs and which errors it had";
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
      stay([Hook::Events, Hook::Counters].map(Hook::gate));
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
