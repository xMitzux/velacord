use std::collections::BTreeMap;

use serde_json::value::RawValue;
use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::velacord::api::{
      base::Verdict,
      wire::{
         Host,
         HostWatch,
         State,
      },
   },
   trouble::Trouble,
};
use crate::gateway::{
   SendVerdict,
   WasmSend,
};

pub struct Watch(u64);

impl Drop for Watch {
   fn drop(&mut self) {
      crate::gateway::unregister_send_hook(self.0);
   }
}

impl Host for Guest {
   fn follow(&mut self, tag: u32, op: u32) -> Result<Resource<Watch>, Trouble> {
      let session = self.session.clone();
      let id = crate::gateway::register_send_hook(&self.plugin.name, op, session, tag);
      self.keep(Watch(id.ok_or(Trouble::NotAllowed)?))
   }

   fn repeat(&mut self, state: State) -> Result<(), Trouble> {
      let sent = crate::platform().is_some_and(|platform| {
         match state {
            State::Presence => platform.resend_presence(),
            State::Voice => platform.resend_voice_state(),
         }
      });
      if sent {
         Ok(())
      } else {
         Err(Trouble::NotAllowed)
      }
   }
}

impl HostWatch for Guest {
   fn drop(&mut self, watch: Resource<Watch>) -> wasmtime::Result<()> {
      self.table.delete(watch)?;
      Ok(())
   }
}

#[must_use]
pub(crate) fn rewrite_send(hooks: &[WasmSend], op: u32, frame: &str) -> SendVerdict {
   let Ok(mut fields) = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(frame) else {
      return SendVerdict::Pass;
   };
   let mut changed = false;
   let listening = hooks.iter().filter_map(|hook| {
      let session = hook.session.upgrade()?;
      crate::gateway::send_hook_registered(hook.id).then_some((hook, session))
   });
   for (hook, session) in listening {
      let data = fields.get("d").map_or("null", |data| data.get()).to_owned();
      let verdict = session.blocking(async |accessor, exports| {
         match &exports.wire {
            Some(handler) => handler.call_leaving(accessor, hook.tag, op, data).await,
            None => Ok(Verdict::Keep),
         }
      });
      let new = match verdict {
         Some(Verdict::Drop) => return SendVerdict::Drop,
         Some(Verdict::Swap(new)) => new,
         Some(Verdict::Keep) | None => continue,
      };
      let Ok(new) = RawValue::from_string(new) else {
         log::warn!(
            "[{}] a gateway send hook's `d` is not JSON, frame kept",
            hook.plugin
         );
         continue;
      };
      changed |= fields.get("d").map(|data| data.get()) != Some(new.get());
      fields.insert("d".to_owned(), new);
   }
   if !changed {
      return SendVerdict::Pass;
   }
   serde_json::to_string(&fields).map_or(SendVerdict::Pass, SendVerdict::Replace)
}
