use std::{
   borrow::Cow,
   cell::RefCell,
   rc::Rc,
};

use phoenix_sigs::RawEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventVerdict {
   Pass,
   Drop,
   Replace(Rc<str>),
}

struct Rewrite {
   name:   String,
   data:   *const u8,
   action: EventVerdict,
}

thread_local! {
   static LAST: RefCell<Option<Rewrite>> = const { RefCell::new(None) };
}

pub(super) fn forget() {
   LAST.set(None);
}

pub(super) fn record(name: &str, event: &RawEvent, action: EventVerdict) {
   LAST.set(Some(Rewrite {
      name: name.to_owned(),
      data: event.data.ptr,
      action,
   }));
}

#[must_use]
pub fn event_verdict(name: &[u8], data: *const u8) -> EventVerdict {
   LAST.with_borrow(|last| {
      let same = |last: &&Rewrite| last.data.addr() == data.addr() && last.name.as_bytes() == name;
      let last = last.as_ref().filter(same);
      last.map_or(EventVerdict::Pass, |last| last.action.clone())
   })
}

pub(super) fn tell_original(before: &str, after: &str) {
   #[derive(serde::Deserialize)]
   struct Message<'a> {
      #[serde(borrow)]
      content: Option<Cow<'a, str>>,
   }

   fn content(json: &str) -> Option<Cow<'_, str>> {
      let message: Message<'_> = serde_json::from_str(json).ok()?;
      message.content
   }

   if let Some(original) = content(before)
      && let Some(shown) = content(after)
      && shown != original
      && !shown.trim().is_empty()
      && let Some(platform) = crate::platform()
   {
      platform.rewritten(original.into_owned(), shown.into_owned());
   }
}

#[cfg(test)]
mod tests {
   use phoenix_sigs::{
      REST_SPACE,
      RawText,
   };

   use super::*;

   #[test]
   fn other_listeners_get_the_change_of_exactly_this_event() {
      let (name, data) = ("MESSAGE_CREATE", String::from("{}"));
      let raw = |text: &str| {
         RawText {
            ptr: text.as_ptr(),
            len: text.len(),
         }
      };
      let event = RawEvent {
         name: raw(name),
         data: raw(&data),
         rest: [0; REST_SPACE],
      };
      let changed = EventVerdict::Replace("[]".into());
      let seen = |name: &str| event_verdict(name.as_bytes(), data.as_ptr());
      assert_eq!(seen(name), EventVerdict::Pass);
      record(name, &event, changed.clone());
      assert_eq!(seen(name), changed);
      assert_eq!(seen("MESSAGE_UPDATE"), EventVerdict::Pass);
      assert_eq!(
         event_verdict(name.as_bytes(), name.as_ptr()),
         EventVerdict::Pass
      );
      forget();
      assert_eq!(seen(name), EventVerdict::Pass);
   }
}
