use std::sync::OnceLock;

use phoenix_sigs::{
   index::Isa,
   locate::reactions,
};

pub const MOST: u8 = 20;

static TAKE: OnceLock<usize> = OnceLock::new();

pub fn install(ix: &crate::located::LazyIndex<'_>) {
   match crate::located::get("reactions::quick_reaction_take", || {
      reactions::quick_reaction_take(ix)
   }) {
      Ok(at) => {
         let _ = TAKE.set(at);
      },
      Err(err) => {
         log::warn!(
            "quick reactions: {err}, the hover bar keeps {}",
            reactions::SHIPPED
         );
      },
   }
}

pub fn ready() -> bool {
   TAKE.get().is_some()
}

pub fn set(count: Option<u8>) -> bool {
   let (Some(&at), Some(state)) = (TAKE.get(), phoenix_runtime::state()) else {
      return false;
   };
   let count = count.unwrap_or(reactions::SHIPPED).clamp(1, MOST);
   let code = state
      .image
      .read(at, 4)
      .and_then(|code| <[u8; 4]>::try_from(code).ok());
   let held = code.and_then(|code| reactions::count(Isa::HOST, code));
   let (Some(code), Some(held)) = (code, held.filter(|held| (1..=MOST).contains(held))) else {
      log::error!("quick reactions: {at:#x} no longer holds a take count");
      return false;
   };
   if held == count {
      return true;
   }
   match unsafe {
      state
         .image
         .write_code(at, &reactions::with_count(Isa::HOST, code, count))
   } {
      Ok(()) => true,
      Err(err) => {
         log::error!("quick reactions: {err}");
         false
      },
   }
}
