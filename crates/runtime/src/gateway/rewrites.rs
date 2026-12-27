use std::{
   borrow::Cow,
   cell::RefCell,
   rc::Rc,
};

use phoenix_sigs::GatewayEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObserverAction {
   Pass,
   Drop,
   Replace(Rc<str>),
}

struct Rewrite {
   name:   String,
   data:   *const u8,
   action: ObserverAction,
}

thread_local! {
   static LAST: RefCell<Option<Rewrite>> = const { RefCell::new(None) };
}

pub(super) fn forget() {
   LAST.set(None);
}

pub(super) fn record(name: &str, event: &GatewayEvent, action: ObserverAction) {
   LAST.set(Some(Rewrite {
      name: name.to_owned(),
      data: event.data.ptr,
      action,
   }));
}

#[must_use]
pub fn observer_action(name: &[u8], data: *const u8) -> ObserverAction {
   LAST.with_borrow(|last| {
      let same = |last: &&Rewrite| last.data.addr() == data.addr() && last.name.as_bytes() == name;
      let last = last.as_ref().filter(same);
      last.map_or(ObserverAction::Pass, |last| last.action.clone())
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
      REST_WORDS,
      RawStr,
   };

   use super::*;

   #[test]
   fn other_listeners_get_the_change_of_exactly_this_event() {
      let (name, data) = ("MESSAGE_CREATE", String::from("{}"));
      let raw = |text: &str| {
         RawStr {
            ptr: text.as_ptr(),
            len: text.len(),
         }
      };
      let event = GatewayEvent {
         name: raw(name),
         data: raw(&data),
         rest: [0; REST_WORDS],
      };
      let changed = ObserverAction::Replace("[]".into());
      let seen = |name: &str| observer_action(name.as_bytes(), data.as_ptr());
      assert_eq!(seen(name), ObserverAction::Pass);
      record(name, &event, changed.clone());
      assert_eq!(seen(name), changed);
      assert_eq!(seen("MESSAGE_UPDATE"), ObserverAction::Pass);
      assert_eq!(
         observer_action(name.as_bytes(), name.as_ptr()),
         ObserverAction::Pass
      );
      forget();
      assert_eq!(seen(name), ObserverAction::Pass);
   }
}
