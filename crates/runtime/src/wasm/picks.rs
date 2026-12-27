use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::plugin::messages::HostPickHook,
   calls::{
      Entry,
      Registry,
      Target,
   },
   next_id,
   places,
};
use crate::Picker;

static HOOKS: Registry<Picker> = Registry::new();

pub struct PickHook(u64);

fn watch(picker: Picker, on: bool) {
   if let Some(platform) = crate::platform() {
      platform.pickers(picker, on);
   }
}

impl Drop for PickHook {
   fn drop(&mut self) {
      let mut hooks = HOOKS.entries();
      let Some(at) = hooks.iter().position(|hook| hook.id == self.0) else {
         return;
      };
      let picker = hooks.remove(at).what;
      if !hooks.iter().any(|hook| hook.what == picker) {
         watch(picker, false);
      }
   }
}

impl Guest {
   pub(super) fn hook_picks(
      &mut self,
      picker: Picker,
      tag: u32,
   ) -> wasmtime::Result<Resource<PickHook>> {
      let id = next_id();
      let target = self.target(tag);
      let mut hooks = HOOKS.entries();
      if !hooks.iter().any(|hook| hook.what == picker) {
         watch(picker, true);
      }
      hooks.push(Entry {
         id,
         target,
         what: picker,
      });
      drop(hooks);
      Ok(self.table.push(PickHook(id))?)
   }
}

impl HostPickHook for Guest {
   fn drop(&mut self, hook: Resource<PickHook>) -> wasmtime::Result<()> {
      self.table.delete(hook)?;
      Ok(())
   }
}

fn hooked(picker: Picker) -> Vec<Target> {
   HOOKS.targets(|hooked| *hooked == picker)
}

#[must_use]
pub fn emoji(emoji: u64, channel: Option<u64>) -> Option<String> {
   let hooks = hooked(Picker::Emoji);
   let place = hooks.first().map(|_| places::of(channel))?;
   hooks
      .iter()
      .filter_map(Target::reach)
      .find_map(|(session, tag)| {
         let instead = session.blocking(async |accessor, exports| {
            match &exports.messages {
               Some(handler) => {
                  handler
                     .call_on_emoji_pick(accessor, tag, emoji, place)
                     .await
               },
               None => Ok(None),
            }
         });
         instead.flatten()
      })
}

#[must_use]
pub fn sticker(sticker: u64, channel: Option<u64>) -> bool {
   let hooks = hooked(Picker::Sticker);
   let Some(place) = hooks.first().map(|_| places::of(channel)) else {
      return false;
   };
   hooks
      .iter()
      .filter_map(Target::reach)
      .any(|(session, tag)| {
         let handled = session.blocking(async |accessor, exports| {
            match &exports.messages {
               Some(handler) => {
                  handler
                     .call_on_sticker_pick(accessor, tag, sticker, place)
                     .await
               },
               None => Ok(false),
            }
         });
         handled == Some(true)
      })
}
