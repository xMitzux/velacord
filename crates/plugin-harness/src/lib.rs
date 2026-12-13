mod app;
mod cache;
mod calls;
mod discord;
mod live;
mod probe;
mod recorder;
mod server;
mod session;

pub use app::{
   Action,
   Api,
   App,
   Banner,
   Button,
   Change,
   Channel,
   Draft,
   Event,
   Message,
   Method,
   Panel,
   Posted,
   Read,
   Received,
   Routine,
   Server,
   User,
   UserAction,
   run,
};
pub use discord::{
   Device,
   Reply,
};
pub use live::Live;
pub use probe::{
   Report,
   buttons,
   canary,
   probe,
   read_all,
   read_state,
};
pub use recorder::Host;
pub use server::{
   serve,
   sign_in,
};
pub use session::{
   Error,
   Paths,
   Session,
};

#[macro_export]
macro_rules! scenario {
   ($name:ident, | $app:ident | $body:block) => {
      #[test]
      fn $name() {
         $crate::run(
            concat!(module_path!(), "::", stringify!($name)),
            |$app: &$crate::App| $body,
         );
      }
   };
}
