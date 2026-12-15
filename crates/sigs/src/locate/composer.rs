use crate::{
   Found,
   index::{
      Index,
      Isa,
      LITERAL_REACH,
      Op,
      Reg,
      Value,
      flow::{
         Regs,
         Val,
         walk,
      },
   },
   locate::{
      CodePatch,
      clears,
   },
   one,
};

pub fn composer_buttons(ix: &Index<'_>) -> Found<usize> {
   ix.literal(b"gift-button.wrap")
      .one("composer buttons")
      .map(|func| func.start)
}

pub fn composer_emoji(ix: &Index<'_>, bar: usize) -> Found<Option<usize>> {
   let wrappers = ix.literal(b"emoji-tooltip");
   if wrappers.iter().any(|func| func.start == bar) {
      return Ok(None);
   }
   let labels = ix.funcs(
      ix.text(b"CHAT_INPUT_BUTTON_INSERT_EMOJI")
         .into_iter()
         .flat_map(|hit| ix.loads_of(hit.saturating_sub(LITERAL_REACH)..hit + 1))
         .map(|(site, _)| site),
   );
   wrappers
      .and(&labels)
      .one("composer emoji button")
      .map(|func| Some(func.start))
}

pub fn composer_gift(ix: &Index<'_>) -> Found<CodePatch> {
   const BLOCK: usize = 128;
   const SKIP: usize = 0x20;
   let ids = ix
      .text(b"gift-button.wrap")
      .into_iter()
      .flat_map(|text| ix.loads_of(text..text + 1))
      .map(|(site, _)| site)
      .collect::<Vec<_>>();
   let id = one("gift button id", &ids)?;
   let func = ix
      .function(id)
      .ok_or("gift button has no function bounds")?;
   let steps = func.steps();
   let mut regs = Vec::<Regs>::with_capacity(steps.len());
   walk(ix.isa, &steps, |_, _, before| regs.push(*before));
   let at = steps
      .iter()
      .position(|step| step.at == id)
      .ok_or("gift button id not decoded")?;
   let stores_one = |index: usize| {
      match steps[index].op {
         Op::Store {
            value: Value::Imm(1),
            size: 8,
            ..
         } => true,
         Op::Store {
            value: Value::Reg(reg),
            size: 8,
            ..
         } => regs[index][usize::from(reg)] == Val::Imm(1),
         _ => false,
      }
   };
   let slot_of = |index: usize, base: Reg, offset: isize| {
      match regs[index][usize::from(base)] {
         Val::Stack(slot) => Some(slot + offset),
         _ => None,
      }
   };
   let shown = (at..steps.len().min(at + BLOCK))
      .filter(|&index| stores_one(index))
      .filter_map(|index| {
         match steps[index].op {
            Op::Store { base, offset, .. } => slot_of(index, base, offset),
            _ => None,
         }
      })
      .collect::<Vec<isize>>();
   if shown.is_empty() {
      return Err("gift button stores no Some".to_owned());
   }
   let hidden = (0..steps.len())
      .filter(|&index| {
         let (base, offset, size) = match steps[index].op {
            Op::Store {
               value,
               base,
               offset,
               size,
            } if value == Value::Imm(0)
               || Some(value) == ix.isa.zero().map(Value::Reg)
               || matches!(value, Value::Reg(reg) if regs[index][usize::from(reg)] == Val::Imm(0)) =>
            {
               (base, offset, size)
            },
            _ => {
               let Some(clear) = clears(ix, &steps[index]) else {
                  return false;
               };
               clear
            },
         };
         size == 8 && slot_of(index, base, offset).is_some_and(|slot| shown.contains(&slot))
      })
      .map(|index| steps[index].at)
      .collect::<Vec<usize>>();
   let (site, target) = steps
      .iter()
      .take(at)
      .find_map(|step| {
         let Op::Branch(target) = step.op else {
            return None;
         };
         hidden
            .iter()
            .any(|&none| step.at < none && (none.saturating_sub(SKIP)..=none).contains(&target))
            .then_some((step.at, target))
      })
      .ok_or_else(|| format!("no branch skips the gift button to one of {hidden:x?}"))?;
   if let Isa::X86_64 { .. } = ix.isa {
      if ix.image.read(site, 2) != Some(&[0x0F, 0x85][..]) {
         return Err(format!("the gift button branch at {site:#x} is no jne"));
      }
      if site % 8 == 7 {
         let test = site - 2;
         return match ix.image.read(test, 2) {
            Some(&[0x84, regs]) if regs >= 0xC0 => CodePatch::at(ix, test, &[0x85, 0xE4]),
            _ => Err(format!("the gift button branch at {site:#x} crosses a word")),
         };
      }
      return CodePatch::at(ix, site, &[0x90, 0xE9]);
   }
   let delta = target.cast_signed() - site.cast_signed();
   if delta % 4 != 0 || !(-(1 << 27)..(1 << 27)).contains(&delta) {
      return Err(format!("gift button branch at {site:#x} out of B range"));
   }
   #[expect(
      clippy::cast_possible_truncation,
      clippy::cast_sign_loss,
      reason = "checked 26-bit signed word offset"
   )]
   let jump = 0x1400_0000 | (((delta >> 2) as u32) & 0x03FF_FFFF);
   CodePatch::at(ix, site, &jump.to_le_bytes())
}
