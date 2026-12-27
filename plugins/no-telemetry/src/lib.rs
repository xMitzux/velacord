use std::cell::RefCell;

use exports::velacord::plugin::discord_write_handler::RequestVerdict;
use velacord::plugin::{
   discord::{
      Endpoint,
      Interceptor,
      Method,
      Pattern,
      Request,
      Route,
   },
   discord_write::{
      intercept_requests,
      respond_locally,
   },
   entities::Body,
};

const NO_CONTENT: u16 = 204;

thread_local! {
   static GATES: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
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

   fn gate(self) -> Interceptor {
      intercept_requests(self.into(), &Route {
         method:   Some(Method::Post),
         endpoint: Endpoint::Path(Pattern {
            prefix: self.path().to_owned(),
            suffix: None,
         }),
      })
   }
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "science",
      title = "Block analytics events",
      description = "Reports about what you click and open in Discord",
      default = true
   )]
   science: bool,
   #[setting(
      key = "metrics",
      title = "Block client metrics",
      description = "Reports about how fast Discord runs and which errors it had",
      default = true
   )]
   metrics: bool,
}

struct NoTelemetry;

#[velacord_sdk::plugin(
   tags: Hook,
   settings: Options,
   grants: [discord_write],
   description: "Keeps Discord's reports about how you use the app and how it runs on your PC. Everything else is still sent",
   version: "0.1.2",
   author: "Velacord",
)]
impl Plugin for NoTelemetry {
   async fn init() -> Result<(), String> {
      GATES.set(vec![Hook::Events.gate(), Hook::Counters.gate()]);
      Ok(())
   }

   fn discord_request(tag: Hook, _request: Request, _body: &Body) -> RequestVerdict {
      if !tag.blocked() {
         return RequestVerdict::Keep;
      }
      respond_locally(NO_CONTENT, "");
      RequestVerdict::Drop
   }
}
