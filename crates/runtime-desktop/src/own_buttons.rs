use std::sync::atomic::{
   AtomicBool,
   Ordering,
};

use phoenix_hook::image::Image;
use phoenix_sigs::locate::own_buttons::{
   OwnCheck,
   own_buttons,
};

static SHOWN: AtomicBool = AtomicBool::new(false);

pub fn set(shown: bool) {
   SHOWN.store(shown, Ordering::Release);
}

pub fn install(image: &Image<'static>, ix: &crate::located::LazyMap<'_>) {
   let found = match crate::located::get("own_buttons::own_buttons", || own_buttons(ix)) {
      Ok(found) => found,
      Err(err) => {
         log::warn!("own activity buttons: {err}");
         return;
      },
   };
   for (place, check) in [("card", found.card), ("profile", found.profile)] {
      if let Err(err) = open(image, &check, found.count) {
         log::warn!("own activity buttons on the {place}: {err}");
      }
   }
}

fn open(image: &Image<'static>, check: &OwnCheck, count: i32) -> Result<(), String> {
   let displaced = image
      .read(check.site, check.displaced)
      .ok_or_else(|| format!("{:#x} is unmapped", check.site))?;
   let (code, exits) = branch(displaced, check, count, SHOWN.as_ptr() as usize)
      .ok_or("the activity is out of the frame")?;
   unsafe { image.hook_branch(check.site, check.len, &code, &exits) }.map_err(|err| err.to_string())
}

type Exits = Vec<(usize, usize)>;

fn branch(displaced: &[u8], check: &OwnCheck, count: i32, flag: usize) -> Option<(Vec<u8>, Exits)> {
   const JNE: [u8; 2] = [0x0F, 0x85];
   const JE: [u8; 2] = [0x0F, 0x84];
   const LOAD_FLAG: [u8; 2] = [0x48, 0xB8];
   const FLAG_OFF: [u8; 3] = [0x80, 0x38, 0x00];
   const LOAD_ACTIVITY: [u8; 3] = [0x48, 0x8B, 0x85];
   const COUNT_BEHIND: [u8; 3] = [0x48, 0x83, 0xB8];
   const COUNT_IN_FRAME: [u8; 3] = [0x48, 0x83, 0xBD];
   const JUMP: u8 = 0xE9;

   let own = check.site + check.len;
   let mut code = displaced.to_vec();
   let mut exits = Vec::new();
   let exit = |code: &mut Vec<u8>, exits: &mut Exits, op: &[u8], to: usize| {
      code.extend(op);
      exits.push((code.len(), to));
      code.extend([0; 4]);
   };
   exit(&mut code, &mut exits, &JNE, check.others);
   code.extend(LOAD_FLAG);
   code.extend(flag.to_le_bytes());
   code.extend(FLAG_OFF);
   exit(&mut code, &mut exits, &JE, own);
   if check.loaded {
      code.extend(LOAD_ACTIVITY);
      code.extend(check.model.to_le_bytes());
      code.extend(COUNT_BEHIND);
      code.extend(count.to_le_bytes());
   } else {
      code.extend(COUNT_IN_FRAME);
      code.extend(check.model.checked_add(count)?.to_le_bytes());
   }
   code.push(0);
   exit(&mut code, &mut exits, &JNE, check.others);
   exit(&mut code, &mut exits, &[JUMP], own);
   Some((code, exits))
}

#[cfg(test)]
mod tests {
   use super::*;

   const CARD: OwnCheck = OwnCheck {
      site:      0x1000,
      displaced: 0,
      len:       6,
      others:    0x2000,
      model:     0x60,
      loaded:    false,
   };

   #[test]
   fn every_way_out_leads_back_to_discord() {
      let (code, exits) = branch(&[], &CARD, 0x110, 0x1234).unwrap();
      assert_eq!(exits.iter().map(|&(_, to)| to).collect::<Vec<_>>(), [
         0x2000, 0x1006, 0x2000, 0x1006
      ]);
      assert_eq!(exits.last().unwrap().0 + 4, code.len());
      assert!(exits.iter().all(|&(at, _)| code[at..at + 4] == [0; 4]));
   }

   #[test]
   fn a_moved_compare_comes_first() {
      let check = OwnCheck {
         displaced: 7,
         loaded: true,
         ..CARD
      };
      let compare = [0x48, 0x39, 0xB8, 0xA8, 0x38, 0, 0];
      let (code, _) = branch(&compare, &check, 0x110, 0x1234).unwrap();
      assert_eq!(code[..7], compare);
      assert_eq!(code[7..9], [0x0F, 0x85]);
   }
}
