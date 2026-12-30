use iced_x86::{
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
   },
};

const CARD_BUTTON: &[u8] = b"activity-button";
const NOBODY: u32 = 2;
const MODEL_SLOT: u64 = 0x20;
const JUMP_BYTES: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OwnCheck {
   pub site:      usize,
   pub displaced: usize,
   pub len:       usize,
   pub others:    usize,
   pub model:     i32,
   pub loaded:    bool,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct OwnButtons {
   pub card:    OwnCheck,
   pub profile: OwnCheck,
   pub count:   i32,
}

struct Check {
   compare: Instruction,
   branch:  Instruction,
}

pub fn own_buttons(ix: &CodeMap<'_>) -> Found<OwnButtons> {
   let named = ix.literal(CARD_BUTTON);
   let mut cards = named
      .iter()
      .filter_map(|card| Some((card, decided(ix, card)?)))
      .collect::<Vec<_>>();
   if cards.len() != 1 {
      return Err(format!(
         "{} activity cards pick their buttons after an own user check",
         cards.len()
      ));
   }
   let (card, (check, wrapper, decide)) = cards.pop().ok_or("no activity card")?;
   let count = button_count(ix, decide)?;
   let card_check = own_check(ix, card, &check, wrapper)?;

   let others = ix
      .call_sites(decide)
      .into_iter()
      .filter_map(|site| ix.function(site))
      .map(|func| func.start)
      .filter(|&start| start != wrapper)
      .collect::<Vec<_>>();
   let [list_wrapper] = others[..] else {
      return Err(format!(
         "{} other functions pick the activity buttons",
         others.len()
      ));
   };
   let list = ix
      .func(list_wrapper)?
      .callers()
      .one("activity button list")?;
   let checks = checks(ix, &list);
   let [check] = &checks[..] else {
      return Err(format!("{} own user checks in {list:?}", checks.len()));
   };
   let profile = own_check(ix, &list, check, list_wrapper)?;
   Ok(OwnButtons {
      card: card_check,
      profile,
      count,
   })
}

fn decided(ix: &CodeMap<'_>, card: &Func<'_>) -> Option<(Check, usize, usize)> {
   checks(ix, card).into_iter().find_map(|check| {
      let others = usize::try_from(check.branch.near_branch_target()).ok()?;
      let (_, wrapper) = calls_after(card, others).nth(1)?;
      let (_, decide) = ix.function(wrapper)?.calls_near().last().copied()?;
      button_count(ix, decide).ok()?;
      Some((check, wrapper, decide))
   })
}

fn calls_after(func: &Func<'_>, from: usize) -> impl Iterator<Item = (usize, usize)> {
   func
      .calls_near()
      .into_iter()
      .filter(move |&(site, _)| site >= from)
}

fn checks(ix: &CodeMap<'_>, func: &Func<'_>) -> Vec<Check> {
   let code = decode(ix, func.start, func.end);
   code
      .iter()
      .enumerate()
      .filter_map(|(at, has_login)| {
         let state = has_login.memory_base();
         if has_login.mnemonic() != Mnemonic::Cmp
            || has_login.op0_kind() != OpKind::Memory
            || has_login.immediate32() != NOBODY
            || has_login.memory_displacement64() < 0x1000
         {
            return None;
         }
         let [nobody, rest @ ..] = code.get(at + 1..at + 5)? else {
            return None;
         };
         if nobody.mnemonic() != Mnemonic::Je {
            return None;
         }
         let near = |insn: &Instruction| {
            insn.memory_base() == state
               && insn.memory_displacement64() > has_login.memory_displacement64()
               && insn.memory_displacement64() < has_login.memory_displacement64() + 0x100
         };
         let (compare, branch) = match rest {
            [compare, branch, _] if compare.mnemonic() == Mnemonic::Cmp && near(compare) => {
               (compare, branch)
            },
            [load, compare, branch]
               if load.mnemonic() == Mnemonic::Mov
                  && near(load)
                  && compare.mnemonic() == Mnemonic::Cmp =>
            {
               (compare, branch)
            },
            _ => return None,
         };
         (branch.mnemonic() == Mnemonic::Jne
            && branch.near_branch_target() == nobody.near_branch_target())
         .then_some(Check {
            compare: *compare,
            branch:  *branch,
         })
      })
      .collect()
}

fn own_check(ix: &CodeMap<'_>, func: &Func<'_>, check: &Check, wrapper: usize) -> Found<OwnCheck> {
   let others = check.branch.near_branch_target() as usize;
   let (call, _) = calls_after(func, others)
      .find(|&(_, callee)| callee == wrapper)
      .ok_or_else(|| format!("{func:?} never picks buttons after its own user check"))?;
   let (model, loaded) = model(&decode(ix, others, call))
      .ok_or_else(|| format!("no activity is passed at {call:#x}"))?;
   let branch = check.branch.ip() as usize;
   let after = check.branch.next_ip() as usize;
   let (site, displaced) = if check.branch.len() >= JUMP_BYTES {
      (branch, 0)
   } else {
      (check.compare.ip() as usize, check.compare.len())
   };
   if displaced > 0 && check.compare.is_ip_rel_memory_operand() {
      return Err(format!("the own user check at {site:#x} can't be moved"));
   }
   let entered = decode(ix, func.start, func.end).iter().any(|insn| {
      let target = insn.near_branch_target() as usize;
      target > site && target < after
   });
   if entered || after - site < JUMP_BYTES {
      return Err(format!("no room for a jump at {site:#x}"));
   }
   Ok(OwnCheck {
      site,
      displaced,
      len: after - site,
      others,
      model,
      loaded,
   })
}

fn model(code: &[Instruction]) -> Option<(i32, bool)> {
   let at = code.iter().rposition(|insn| {
      insn.mnemonic() == Mnemonic::Mov
         && insn.op0_kind() == OpKind::Memory
         && insn.memory_base() == Register::RSP
         && insn.memory_index() == Register::None
         && insn.memory_displacement64() == MODEL_SLOT
         && insn.op1_kind() == OpKind::Register
   })?;
   let passed = code.get(at)?.op1_register();
   let from = code[..at]
      .iter()
      .rfind(|insn| insn.op0_kind() == OpKind::Register && insn.op0_register() == passed)?;
   if from.memory_base() != Register::RBP || from.memory_index() != Register::None {
      return None;
   }
   let frame = i32::try_from(from.memory_displacement64() as i64).ok()?;
   match from.mnemonic() {
      Mnemonic::Lea => Some((frame, false)),
      Mnemonic::Mov => Some((frame, true)),
      _ => None,
   }
}

fn button_count(ix: &CodeMap<'_>, decide: usize) -> Found<i32> {
   let func = ix.func(decide)?;
   let code = decode(ix, func.start, func.end);
   let head = code.get(..30).unwrap_or(&code);
   let activity = head
      .iter()
      .find(|insn| {
         insn.mnemonic() == Mnemonic::Mov
            && insn.op1_kind() == OpKind::Register
            && insn.op1_register() == Register::R8
            && insn.op0_kind() == OpKind::Register
      })
      .map(Instruction::op0_register)
      .ok_or_else(|| format!("{func:?} keeps no activity"))?;
   head
      .iter()
      .find(|insn| {
         insn.mnemonic() == Mnemonic::Cmp
            && insn.op0_kind() == OpKind::Memory
            && insn.memory_base() == activity
            && insn.memory_size().size() == 8
            && insn.immediate8() == 0
      })
      .and_then(|insn| i32::try_from(insn.memory_displacement64()).ok())
      .filter(|&at| at > 0)
      .ok_or_else(|| format!("{func:?} never counts the buttons"))
}

fn decode(ix: &CodeMap<'_>, start: usize, end: usize) -> Vec<Instruction> {
   let Some(code) = end
      .checked_sub(start)
      .and_then(|len| ix.image.read(start, len))
   else {
      return Vec::new();
   };
   Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect()
}
