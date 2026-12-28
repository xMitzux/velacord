use std::{
   cell::{
      Cell,
      LazyCell,
   },
   ffi::c_void,
   slice,
   str,
};

use phoenix_sigs::{
   GatewayEvent,
   GatewayHandler,
   HandlerResult,
   REST_WORDS,
   RawStr,
   registry::EventId,
};

use super::{
   accounts,
   gateway,
   handler_at,
   plugins::{
      Before,
      Heard,
      guarded,
   },
   queue,
   rewrites::{
      self,
      ObserverAction,
   },
};
use crate::{
   own_voice,
   remote,
   wasm::events::{
      keep,
      keeps,
      may_keep,
   },
};

thread_local! {
   static ACTIVE: Cell<bool> = const { Cell::new(false) };
   static CURRENT: Cell<Option<Call>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
pub(super) struct Call {
   pub(super) store: *mut c_void,
   ctx:              *mut c_void,
   rest:             [u64; REST_WORDS],
}

const fn raw(text: &str) -> RawStr {
   RawStr {
      ptr: text.as_ptr(),
      len: text.len(),
   }
}

unsafe fn text<'a>(raw: RawStr) -> Option<&'a str> {
   if raw.ptr.is_null() {
      return None;
   }
   let bytes = unsafe { slice::from_raw_parts(raw.ptr, raw.len) };
   str::from_utf8(bytes).ok()
}

impl Call {
   pub(super) fn deliver(self, event: EventId, data: &str) -> bool {
      let gateway = gateway();
      let made = GatewayEvent {
         name: raw(gateway.name(event)),
         data: raw(data),
         rest: self.rest,
      };
      let original = gateway.original(event);
      let result = unsafe { original(self.store, &raw const made, self.ctx) };
      result.is(gateway.ok)
   }
}

pub fn dispatch(event: EventId, data: &str) -> Option<bool> {
   let call = CURRENT.get()?;
   Some(call.deliver(event, data))
}

pub(super) fn active() -> bool {
   ACTIVE.get()
}

pub(super) fn entry() -> usize {
   entered as *const () as usize
}

#[must_use]
pub fn entry_detour_with_fallback() -> usize {
   entered_with_fallback as *const () as usize
}

unsafe extern "C" fn entered(
   store: *mut c_void,
   event: *const GatewayEvent,
   ctx: *mut c_void,
) -> HandlerResult {
   unsafe { entered_with_fallback(store, event, ctx, 0) }
}

unsafe extern "C" fn entered_with_fallback(
   store: *mut c_void,
   event: *const GatewayEvent,
   ctx: *mut c_void,
   fallback: usize,
) -> HandlerResult {
   let event = unsafe { &*event };
   let fallback = (fallback != 0).then(|| unsafe { handler_at(fallback) });
   let call = Call {
      store,
      ctx,
      rest: event.rest,
   };
   let outer = ACTIVE.replace(true);
   let result = unsafe { receive(call, event, fallback) };
   ACTIVE.set(outer);
   result
}

unsafe fn receive(
   call: Call,
   event: &GatewayEvent,
   fallback: Option<GatewayHandler>,
) -> HandlerResult {
   rewrites::forget();
   if let Some(platform) = crate::platform() {
      platform.gateway(call.store);
   }
   queue::flush(call);

   let gateway = gateway();
   let name = unsafe { text(event.name) }.unwrap_or_default();
   let data = LazyCell::new(|| unsafe { text(event.data) });
   let id = gateway.registry.id(name);
   let original = fallback.or_else(|| Some(gateway.original(id?)));
   let Some(original) = original else {
      log::error!("gateway event without a registry entry, dropped");
      return HandlerResult::ok(gateway.ok);
   };
   let pass_on = |event: &GatewayEvent| unsafe { original(call.store, event, call.ctx) };
   let Some(id) = id else {
      log::warn!("gateway event without a registry entry, forwarding to original handler");
      return pass_on(event);
   };

   if remote::enabled() {
      let bytes = data.map_or(0, str::len);
      remote::record(&remote::Trace::Gateway { event: name, bytes });
   }
   if name == "VOICE_STATE_UPDATE"
      && let Some(data) = *data
   {
      guarded(|| own_voice::seen(data));
   }
   let heard_or_kept = gateway.is_heard(id) || may_keep(name);
   if heard_or_kept && !accounts::on_screen(call.store, name) {
      return pass_on(event);
   }
   let Some(heard) = Heard::now(id) else {
      if may_keep(name)
         && let Some(data) = data.filter(|data| keeps(name, data))
      {
         guarded(|| keep(id, name, data));
      }
      return pass_on(event);
   };
   let Some(data) = *data else {
      return pass_on(event);
   };

   CURRENT.set(Some(call));
   let (before, parsed) = heard.before(data);
   let (result, shown) = match &before {
      Before::Keep => (pass_on(event), data),
      Before::Drop => {
         rewrites::record(name, event, ObserverAction::Drop);
         CURRENT.set(None);
         return HandlerResult::ok(gateway.ok);
      },
      Before::Replace(json) => {
         rewrites::record(name, event, ObserverAction::Replace(json.as_str().into()));
         let mut changed = *event;
         changed.data = raw(json);
         let result = pass_on(&changed);
         if matches!(name, "MESSAGE_CREATE" | "MESSAGE_UPDATE") {
            rewrites::tell_original(data, json);
         }
         (result, json.as_str())
      },
   };
   heard.after(shown, parsed);
   CURRENT.set(None);
   result
}
