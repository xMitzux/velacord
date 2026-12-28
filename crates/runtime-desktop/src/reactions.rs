use std::sync::OnceLock;

use phoenix_sigs::{
   index::Isa,
   locate::reactions::{
      self,
      SHIPPED,
   },
};

use crate::located::{
   self,
   LazyIndex,
};

pub const MOST: u8 = 20;

static SHOWN: OnceLock<usize> = OnceLock::new();

pub fn install(ix: &LazyIndex<'_>) {
   match located::get("reactions::quick_reaction_take", || {
      reactions::quick_reaction_take(ix)
   }) {
      Ok(place) => {
         SHOWN.get_or_init(|| place);
      },
      Err(err) => log::warn!("quick reactions: {err}, there are always {SHIPPED}"),
   }
}

pub fn ready() -> bool {
   SHOWN.get().is_some()
}

pub fn set(count: Option<u8>) -> bool {
   let wanted = count.map_or(SHIPPED, |count| count.clamp(1, MOST));
   match write(wanted) {
      Ok(()) => true,
      Err(err) => {
         log::error!("quick reactions: {err}");
         false
      },
   }
}

fn write(wanted: u8) -> Result<(), String> {
   let place = *SHOWN.get().ok_or("Discord's count was not found")?;
   let image = &phoenix_runtime::state()
      .ok_or("Velacord has not started yet")?
      .image;
   let code = image
      .read(place, 4)
      .and_then(|code| <[u8; 4]>::try_from(code).ok());
   let current = code.and_then(|code| Some((code, reactions::count(Isa::HOST, code)?)));
   match current {
      Some((_, count)) if count == wanted => Ok(()),
      Some((code, 1..=MOST)) => {
         let code = reactions::with_count(Isa::HOST, code, wanted);
         unsafe { image.write_code(place, &code) }.map_err(|err| err.to_string())
      },
      _ => Err(format!("{place:#x} holds something else than a count")),
   }
}
