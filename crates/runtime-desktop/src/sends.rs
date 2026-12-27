use phoenix_runtime::{
   arguments::Input,
   discord::RequestAction,
   wasm::commands::has_commands,
   wasm_intercepts_sends,
   wasm_on_send,
};
use serde_json::Value;

use crate::{
   commands::{
      self,
      Outcome,
   },
   held_send,
};

pub fn intercept(channel: &str, body: &[u8]) -> RequestAction {
   if !wasm_intercepts_sends() && !has_commands() {
      return RequestAction::Pass;
   }
   let Ok(mut message) = serde_json::from_slice::<Value>(body) else {
      return RequestAction::Pass;
   };
   let Some(written) = message["content"].as_str().map(str::to_owned) else {
      return RequestAction::Pass;
   };
   let outcome = commands::typed(&written).map_or(Outcome::Unknown, |(name, arguments)| {
      commands::run(name, Input::Typed(arguments), channel)
   });
   let text = match outcome {
      Outcome::Unknown => written.clone(),
      Outcome::Send(text) => text,
      Outcome::Nothing => return RequestAction::Drop,
   };
   let restored = held_send::restore(channel, &written, &mut message);
   let Some(text) = wasm_on_send(text, Some(channel)) else {
      held_send::remember(channel, &written, &message);
      return RequestAction::Drop;
   };
   if text == written && !restored {
      return RequestAction::Pass;
   }
   message["content"] = Value::String(text);
   serde_json::to_vec(&message).map_or(RequestAction::Pass, RequestAction::Replace)
}
