use phoenix_runtime::{
   arguments::Input,
   discord::RequestVerdict,
   wasm::commands::offers_commands,
   wasm_intercepts_sends,
   wasm_on_send,
};
use serde_json::Value;

use crate::{
   commands::{
      self,
      Unknown,
   },
   held_send,
};

pub fn intercept(channel: &str, body: &[u8]) -> RequestVerdict {
   if !wasm_intercepts_sends() && !offers_commands() {
      return RequestVerdict::Pass;
   }
   let Ok(mut message) = serde_json::from_slice::<Value>(body) else {
      return RequestVerdict::Pass;
   };
   let Some(written) = message["content"].as_str().map(str::to_owned) else {
      return RequestVerdict::Pass;
   };
   let typed = commands::typed(&written).ok_or(Unknown);
   let answer =
      typed.and_then(|(name, arguments)| commands::run(name, Input::Typed(arguments), channel));
   let Some(text) = answer.unwrap_or_else(|Unknown| Some(written.clone())) else {
      return RequestVerdict::Drop;
   };
   let restored = held_send::restore(channel, &written, &mut message);
   let Some(text) = wasm_on_send(text, Some(channel)) else {
      held_send::remember(channel, &written, &message);
      return RequestVerdict::Drop;
   };
   if text == written && !restored {
      return RequestVerdict::Pass;
   }
   message["content"] = Value::String(text);
   serde_json::to_vec(&message).map_or(RequestVerdict::Pass, RequestVerdict::Replace)
}
