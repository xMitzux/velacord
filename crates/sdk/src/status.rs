use crate::{
   Tree,
   app,
   coding,
   proto::{
      self,
      Draft,
      Proto,
   },
   rest::{
      self,
      Method,
   },
};

const TRIES: u8 = 4;
const BLOCK: u64 = 11;
const STATUS: u64 = 1;
const CUSTOM: u64 = 2;
const ENDS_AT: u64 = 4;
const SET_AT: u64 = 5;
const USUAL: &str = "online";

pub enum Custom {
   Keep,
   Put(Vec<u8>),
   Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
   Sending,
   Waiting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
   Set,
   Stopped,
   Unread,
   Refused,
   Offline,
}

#[must_use]
pub fn label(status: &str) -> &str {
   match status {
      "online" => "Online",
      "idle" => "Idle",
      "dnd" => "Do Not Disturb",
      "invisible" => "Invisible",
      other => other,
   }
}

fn chosen(settings: &str) -> Option<Option<String>> {
   proto::open(settings, |settings| {
      let status = settings.part(BLOCK)?.part(STATUS)?.text(1)?;
      Some(status).filter(|status| !status.is_empty())
   })
}

#[must_use]
pub fn of(settings: &str) -> Option<String> {
   Some(chosen(settings)?.unwrap_or_else(|| USUAL.to_owned()))
}

#[must_use]
pub fn custom_of(settings: &str) -> Option<Vec<u8>> {
   proto::open(settings, |settings| {
      let custom = settings.part(BLOCK)?.bytes(CUSTOM)?;
      Some(custom.to_vec())
   })
   .map(Option::unwrap_or_default)
}

#[must_use]
pub fn at_start(ready: &Tree) -> Option<String> {
   of(&ready.text("user_settings_proto")?)
}

#[must_use]
pub fn after_change(update: &Tree) -> Option<String> {
   if update.id("settings/type") != Some(1) {
      return None;
   }
   chosen(&update.text("settings/proto")?)?
      .or_else(|| (!update.yes("partial")).then(|| USUAL.to_owned()))
}

pub async fn current() -> Option<String> {
   of(&proto::my_settings_text().await?)
}

fn changed(settings: &str, status: &str, custom: Option<&[u8]>, now: u64) -> Option<Vec<u8>> {
   let settings = coding::from_base64(settings)?;
   let settings = Proto::read(&settings)?;
   let old = Proto::read(settings.bytes(BLOCK).unwrap_or_default())?;
   let mut new = Draft::default().bytes(STATUS, Draft::default().bytes(1, status));
   if let Some(custom) = custom.filter(|custom| !custom.is_empty()) {
      new = new.bytes(CUSTOM, custom);
   }
   let new = new
      .rest(&old, |field| {
         !matches!(field, STATUS | ENDS_AT | SET_AT) && (field != CUSTOM || custom.is_none())
      })
      .bytes(SET_AT, Draft::default().number(1, now));
   Some(Draft::default().bytes(BLOCK, new).done())
}

pub async fn set(
   status: &str,
   custom: impl Fn(&str) -> Custom,
   mut goes_on: impl FnMut(Moment) -> bool,
) -> Outcome {
   let account = app::me();
   for _ in 0..TRIES {
      let new = proto::my_settings_text().await.and_then(|old| {
         let custom = match custom(&old) {
            Custom::Keep => None,
            Custom::Put(custom) => Some(custom),
            Custom::Stop => return None,
         };
         changed(&old, status, custom.as_deref(), app::clock())
      });
      let Some(new) = new else {
         app::warn("your settings could not be read, your status stays as it is");
         return Outcome::Unread;
      };
      if app::me() != account || !goes_on(Moment::Sending) {
         return Outcome::Stopped;
      }
      let body = format!(r#"{{"settings":"{}"}}"#, coding::base64(&new));
      let sent = rest::send(Method::Patch, proto::MY_SETTINGS.to_owned(), Some(body)).await;
      match sent {
         Ok(answer) if answer.went_well() => return Outcome::Set,
         Ok(answer) if answer.status == 429 => {
            if !goes_on(Moment::Waiting) {
               return Outcome::Stopped;
            }
            app::sleep(answer.wait()).await;
         },
         Ok(answer) => {
            app::warn(&format!(
               "setting your status: Discord answered {}",
               answer.status
            ));
            return Outcome::Refused;
         },
         Err(trouble) => {
            app::warn(&format!("setting your status: {}", trouble.name()));
            return Outcome::Offline;
         },
      }
   }
   app::warn("setting your status: Discord kept asking to wait");
   Outcome::Refused
}

#[cfg(test)]
mod tests {
   use super::*;

   const NOW: u64 = 1_800_000_000_123;

   fn block() -> Draft {
      Draft::default()
         .bytes(STATUS, Draft::default().bytes(1, "idle"))
         .bytes(CUSTOM, Draft::default().bytes(1, "back at 8"))
         .bytes(3, [])
         .fixed(ENDS_AT, 77)
         .bytes(SET_AT, Draft::default().number(1, 5))
         .number(12, 9)
   }

   fn settings(block: Draft) -> String {
      let all = Draft::default()
         .bytes(2, "something else")
         .bytes(BLOCK, block);
      coding::base64(all.as_ref())
   }

   fn after(custom: Option<&[u8]>) -> (Vec<u8>, String) {
      let new = changed(&settings(block()), "dnd", custom, NOW).expect("a change");
      let letters = coding::base64(&new);
      let block = Proto::read(&new).and_then(|new| Some(new.bytes(BLOCK)?.to_vec()));
      (block.expect("the block"), letters)
   }

   #[test]
   fn only_the_status_and_its_times_change() {
      let (block, letters) = after(None);
      let block = Proto::read(&block).expect("a whole message");
      assert_eq!(of(&letters).as_deref(), Some("dnd"));
      assert_eq!(custom_of(&letters), custom_of(&settings(self::block())));
      assert_eq!(block.part_number(SET_AT), Some(NOW));
      assert_eq!((block.bytes(3), block.number(12)), (Some(&[][..]), Some(9)));
      assert_eq!(block.number(ENDS_AT), None);
   }

   #[test]
   fn a_custom_status_is_replaced_or_cleared() {
      let new = Draft::default().bytes(1, "busy").done();
      assert_eq!(custom_of(&after(Some(&new)).1), Some(new));
      assert_eq!(custom_of(&after(Some(&[])).1), Some(Vec::new()));
   }

   #[test]
   fn nothing_is_sent_for_settings_that_make_no_sense() {
      assert!(changed("?", "dnd", None, NOW).is_none());
      assert!(changed("Wv8=", "dnd", None, NOW).is_none());
      let first = changed("", "dnd", None, NOW).map(|new| coding::base64(&new));
      assert_eq!(first.and_then(|new| of(&new)).as_deref(), Some("dnd"));
      assert_eq!(of("").as_deref(), Some(USUAL));
      assert_eq!(of("?"), None);
   }
}
