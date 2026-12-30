use std::collections::BTreeSet;

use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Native,
      Op,
      Reg,
   },
   pick::Pick,
};

pub const FEATURES_OF_STREAM: [u8; 2] = [0x0D, 0x0E];

const QUALITY_ROW: usize = 16;
const QUALITY_ROWS: usize = 18;
const FIRST_FRAME_RATES: [u8; 3] = [60, 30, 15];
const PERK_FLAGS: [u64; 2] = [0x00A0_0000, 0x4000_0000];

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum HdCheck {
   Check(usize),
   Feature(usize),
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct QualityGates {
   pub hd:          HdCheck,
   pub perks:       usize,
   pub stream_mid:  u8,
   pub stream_high: u8,
}

struct Tier {
   check: usize,
   mid:   u8,
   high:  u8,
}

pub fn stream_quality(ix: &CodeMap<'_>) -> Found<QualityGates> {
   let users = quality_table_users(ix);
   let tier = users
      .iter()
      .filter_map(|&at| tier_check(ix, ix.func(at).ok()?))
      .single("checking how good a stream may be")?;
   Ok(QualityGates {
      hd:          gate_for_hd(ix)?,
      perks:       perks_builder(ix, &users, tier.check)?,
      stream_mid:  tier.mid,
      stream_high: tier.high,
   })
}

pub(super) fn uses_numbers(func: Func<'_>, imms: &[u64]) -> bool {
   let steps = func.steps();
   let set = steps
      .iter()
      .filter_map(|step| step.op.constant())
      .map(|(_, value)| value);
   imms
      .iter()
      .all(|imm| set.clone().any(|value| value == *imm))
}

fn gate_for_hd(ix: &CodeMap<'_>) -> Found<HdCheck> {
   const FIRST_CALLS: usize = 3;
   const DEPTH: usize = 4;
   let banner = ix
      .literal(b"Stream in HD resolution")
      .one("banner about HD streams")?;
   let feature = ix.isa.takes(1)?;
   let inside = |near: &BTreeSet<usize>| {
      let funcs = near.iter().filter_map(|&at| ix.func(at).ok());
      funcs.flat_map(|func| func.calls()).collect::<Vec<_>>()
   };
   let mut near = banner
      .calls()
      .into_iter()
      .take(FIRST_CALLS)
      .collect::<BTreeSet<_>>();
   near.extend(inside(&near));
   for _ in 1..DEPTH {
      near.extend(inside(&near));
      let funcs = || near.iter().filter_map(|&at| ix.func(at).ok());
      let checks = funcs()
         .filter(|func| checks_both_features(func) || moves_feature(func, feature))
         .collect::<Vec<_>>();
      if !checks.is_empty() {
         let check = checks.into_iter().single("checking for HD streams")?;
         return Ok(HdCheck::Check(check.start));
      }
      let asks = funcs()
         .filter_map(|func| asks_for_high(&func, feature))
         .settled();
      if !asks.is_empty() {
         let ask = asks.into_iter().single("checking a feature for streams")?;
         return Ok(HdCheck::Feature(ask));
      }
   }
   Err(format!(
      "no stream feature check within {DEPTH} calls of the HD banner"
   ))
}

fn checks_both_features(func: &Func<'_>) -> bool {
   let mut calls = func.calls();
   calls.sort_unstable();
   calls.windows(2).any(|pair| pair[0] == pair[1])
      && uses_numbers(*func, &FEATURES_OF_STREAM.map(u64::from))
}

fn moves_feature(func: &Func<'_>, arg: Reg) -> bool {
   let [mid, _] = FEATURES_OF_STREAM;
   let (mut passes_feature, mut holds_mid) = (false, None);
   for step in func.steps() {
      match step.op {
         Op::Call(_) if passes_feature => return true,
         Op::Offset { reg, disp, .. } if reg == arg => passes_feature = disp == mid.into(),
         Op::Imm { reg, value } if value == u64::from(mid) => holds_mid = Some(reg),
         _ => {
            if let Native::Arm64(Insn::Csinc { rd, rn, rm, .. }) = step.native
               && rd == arg
            {
               passes_feature = rn == rm && holds_mid == Some(rn);
            }
         },
      }
   }
   false
}

fn asks_for_high(func: &Func<'_>, arg: Reg) -> Option<usize> {
   let high = u64::from(FEATURES_OF_STREAM[1]);
   let mut passes_high = false;
   func.steps().iter().find_map(|step| {
      match step.op {
         Op::Imm { reg, value } if reg == arg => passes_high = value == high,
         Op::Call(callee) => return std::mem::take(&mut passes_high).then_some(callee),
         _ => {},
      }
      None
   })
}

fn quality_table_users(ix: &CodeMap<'_>) -> Vec<usize> {
   let mut head = [0; QUALITY_ROW * FIRST_FRAME_RATES.len()];
   for (row, rate) in head.chunks_mut(QUALITY_ROW).zip(FIRST_FRAME_RATES) {
      (row[4], row[8], row[11]) = (rate, 0xFF, 1);
   }
   let tables = ix.text(&head).into_iter();
   let sites = tables.flat_map(|at| ix.each_load(at..at + QUALITY_ROW * QUALITY_ROWS));
   ix.funcs(sites.map(|(site, _)| site)).starts()
}

fn tier_check(ix: &CodeMap<'_>, func: Func<'_>) -> Option<Tier> {
   const HEAD: usize = 12;
   let perks = ix.isa.arg(0)?;
   let mut flags = Vec::<u8>::new();
   for step in func.head(HEAD) {
      let (Op::Load {
         base,
         disp,
         size: 1,
         ..
      }
      | Op::CmpMem {
         base,
         disp,
         size: 1,
         ..
      }
      | Op::TestMem {
         base,
         disp,
         size: 1,
         ..
      }) = step.op
      else {
         continue;
      };
      let flag = u8::try_from(disp)
         .ok()
         .filter(|flag| base == perks && !flags.contains(flag));
      flags.extend(flag);
   }
   let [mid, high] = flags[..] else {
      return None;
   };
   Some(Tier {
      check: func.start,
      mid,
      high,
   })
}

fn perks_builder(ix: &CodeMap<'_>, users: &[usize], check: usize) -> Found<usize> {
   let askers = ix.funcs(
      ix.call_sites(check)
         .into_iter()
         .chain(users.iter().copied()),
   );
   let mut builders = askers
      .into_iter()
      .flat_map(|func| func.calls())
      .settled()
      .into_iter()
      .filter(|&at| {
         ix.func(at)
            .is_ok_and(|func| uses_numbers(func, &PERK_FLAGS))
      })
      .map(|at| (ix.call_sites(at).len(), at))
      .collect::<Vec<_>>();
   builders.sort_unstable();
   match builders[..] {
      [.., (next, _), (most, _)] if most == next => {
         Err(format!(
            "{} perks builders are used {most} times",
            builders.len()
         ))
      },
      [.., (_, builder)] => Ok(builder),
      [] => Err("nothing builds the stream perks".to_owned()),
   }
}
