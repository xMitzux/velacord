use std::sync::{
   Mutex,
   PoisonError,
};

static PLACED: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());

#[derive(serde::Deserialize)]
struct State<'a> {
   #[serde(borrow)]
   user_id:    Option<&'a str>,
   #[serde(borrow)]
   channel_id: Option<&'a str>,
}

pub fn seen(data: &str) {
   let Some(me) = crate::account::person_signed_in() else {
      return;
   };
   learn(me, data);
}

fn learn(me: u64, data: &str) {
   let Ok(state) = serde_json::from_str::<State<'_>>(data) else {
      return;
   };
   if state.user_id.and_then(|id| id.parse::<u64>().ok()) != Some(me) {
      return;
   }
   let channel = state.channel_id.and_then(|id| id.parse::<u64>().ok());
   let mut placed = PLACED.lock().unwrap_or_else(PoisonError::into_inner);
   placed.retain(|&(user, _)| user != me);
   if let Some(channel) = channel {
      placed.push((me, channel));
   }
}

#[must_use]
pub fn placed_in(channel: u64) -> bool {
   PLACED
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .iter()
      .any(|&(_, placed)| placed == channel)
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn follows_only_my_own_voice_state() {
      learn(7, r#"{"user_id":"8","channel_id":"100"}"#);
      assert!(!placed_in(100));
      learn(
         7,
         r#"{"user_id":"7","channel_id":"200","member":{"nick":"x"}}"#,
      );
      assert!(placed_in(200));
      learn(7, r#"{"user_id":"7","channel_id":"300"}"#);
      assert!(!placed_in(200));
      assert!(placed_in(300));
      learn(7, r#"{"user_id":"7","channel_id":null}"#);
      assert!(!placed_in(300));
      learn(7, "not json");
      assert!(!placed_in(300));
   }
}
