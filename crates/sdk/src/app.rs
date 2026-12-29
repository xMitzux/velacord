pub use crate::raw::velacord::api::app::{
   Level,
   Os,
   SlowMoment,
   SlowPart,
   clock,
   log,
   me,
   sleep,
   slow_moments,
   system,
   utc_offset,
   version,
};
use crate::{
   Id,
   raw::velacord::api::app,
};

pub fn later(tag: impl Into<u32>, about: Id) {
   app::later(tag.into(), about);
}

pub fn note(line: &str) {
   log(Level::Info, line);
}

pub fn warn(line: &str) {
   log(Level::Warn, line);
}

pub fn alarm(line: &str) {
   log(Level::Error, line);
}
