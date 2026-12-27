use std::{
   collections::BTreeMap,
   time::Instant,
};

use serde_json::value::RawValue;
use wasmtime::component::Resource;

use super::{
   Guest,
   bindings::{
      exports::velacord::plugin::{
         gateway_send_handler::Verdict as FrameVerdict,
         messages_handler::Verdict,
      },
      velacord::plugin::{
         gateway_send::{
            self,
            SendError,
         },
         messages,
      },
   },
   calls::Registry,
   next_id,
   picks::PickHook,
   places,
};
use crate::{
   Picker,
   Platform,
   delays::{
      self,
      Step,
   },
   gateway::{
      SendAction,
      WasmSend,
   },
   permissions::Links,
};

static SENDS: Registry<()> = Registry::new();

pub struct SendHook(u64);

impl Drop for SendHook {
   fn drop(&mut self) {
      SENDS.remove(self.0);
   }
}

impl messages::Host for Guest {
   fn hook_send(&mut self, tag: u32) -> wasmtime::Result<Resource<SendHook>> {
      let id = next_id();
      SENDS.add(id, self.target(tag), ());
      Ok(self.table.push(SendHook(id))?)
   }

   fn hook_emoji_picks(&mut self, tag: u32) -> wasmtime::Result<Resource<PickHook>> {
      self.hook_picks(Picker::Emoji, tag)
   }

   fn hook_sticker_picks(&mut self, tag: u32) -> wasmtime::Result<Resource<PickHook>> {
      self.hook_picks(Picker::Sticker, tag)
   }
}

impl messages::HostSendHook for Guest {
   fn drop(&mut self, hook: Resource<SendHook>) -> wasmtime::Result<()> {
      self.table.delete(hook)?;
      Ok(())
   }
}

#[must_use]
pub fn intercepts_sends() -> bool {
   SENDS.has(|()| true)
}

#[must_use]
pub fn on_send(mut text: String, channel: Option<&str>) -> Option<String> {
   let targets = SENDS.targets(|()| true);
   if targets.is_empty() {
      return Some(text);
   }
   let place = places::of(channel.and_then(|channel| channel.parse().ok()));
   for (session, tag) in targets.iter().filter_map(super::calls::Target::reach) {
      let plugin = &session.shared;
      let written = text.clone();
      let started = Instant::now();
      let verdict = session.blocking(async |accessor, exports| {
         match &exports.messages {
            Some(handler) => handler.call_on_send(accessor, tag, written, place).await,
            None => Ok(Verdict::Keep),
         }
      });
      delays::note(Step::Sending, &plugin.name, started.elapsed());
      let new = match verdict {
         Some(Verdict::Drop) => return None,
         Some(Verdict::Replace(new)) => new,
         Some(Verdict::Keep) | None => continue,
      };
      let stranger = plugin
         .permissions
         .added(&Links::scan(&text), &Links::scan(&new), |_| false);
      if let Some(host) = stranger {
         log::warn!("[{}] dropped a send rewrite adding {host:?}", plugin.name);
      } else {
         text = new;
      }
   }
   Some(text)
}

pub struct GatewaySendHook(u64);

impl Drop for GatewaySendHook {
   fn drop(&mut self) {
      crate::gateway::unregister_send_hook(self.0);
   }
}

fn resend(resend: impl FnOnce(&dyn Platform) -> bool) -> Result<(), SendError> {
   let sent = crate::platform().is_some_and(|platform| resend(platform));
   if sent {
      Ok(())
   } else {
      Err(SendError::Refused)
   }
}

impl gateway_send::Host for Guest {
   fn intercept(
      &mut self,
      tag: u32,
      op: u32,
   ) -> wasmtime::Result<Result<Resource<GatewaySendHook>, SendError>> {
      let session = self.session.clone();
      match crate::gateway::register_send_hook(&self.plugin.name, op, session, tag) {
         Some(id) => Ok(Ok(self.table.push(GatewaySendHook(id))?)),
         None => Ok(Err(SendError::Refused)),
      }
   }

   fn resend_voice_state(&mut self) -> Result<(), SendError> {
      resend(|platform| platform.resend_voice_state())
   }

   fn resend_presence(&mut self) -> Result<(), SendError> {
      resend(|platform| platform.resend_presence())
   }
}

impl gateway_send::HostSendHook for Guest {
   fn drop(&mut self, hook: Resource<GatewaySendHook>) -> wasmtime::Result<()> {
      self.table.delete(hook)?;
      Ok(())
   }
}

#[must_use]
pub(crate) fn intercept_gateway_send(hooks: &[WasmSend], op: u32, frame: &str) -> SendAction {
   let Ok(mut fields) = serde_json::from_str::<BTreeMap<String, Box<RawValue>>>(frame) else {
      return SendAction::Pass;
   };
   let mut changed = false;
   for hook in hooks {
      let Some(session) = hook.session.upgrade() else {
         continue;
      };
      if !crate::gateway::send_hook_registered(hook.id) {
         continue;
      }
      let data = fields.get("d").map_or("null", |data| data.get()).to_owned();
      let verdict = session.blocking(async |accessor, exports| {
         match &exports.gateway_send {
            Some(handler) => handler.call_on_send(accessor, hook.tag, op, data).await,
            None => Ok(FrameVerdict::Keep),
         }
      });
      let new = match verdict {
         Some(FrameVerdict::Drop) => return SendAction::Drop,
         Some(FrameVerdict::Replace(new)) => new,
         Some(FrameVerdict::Keep) | None => continue,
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
      return SendAction::Pass;
   }
   serde_json::to_string(&fields).map_or(SendAction::Pass, SendAction::Replace)
}
