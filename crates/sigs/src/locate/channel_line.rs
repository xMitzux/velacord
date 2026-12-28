use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Reg,
      Step,
      Value,
      flow,
   },
   pick::Pick,
};

const LINE: &[u8] = b"ch-actions-line";
const BUTTONS: &[u8] = b"ch-actions";
const NEAR: usize = 8;
const TRACE: usize = 24;
const FIELDS: std::ops::Range<isize> = 0x20..0x400;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChannelLine {
   pub func:    usize,
   pub name:    usize,
   pub channel: usize,
   pub kind:    usize,
   pub muted:   usize,
   pub buttons: [usize; 2],
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChannelButtons {
   pub func:    usize,
   pub shown:   usize,
   pub channel: usize,
   pub filled:  usize,
   pub badge:   usize,
   pub size:    usize,
}

#[derive(Clone, Copy, Debug)]
struct Field {
   at:     usize,
   offset: usize,
   size:   u8,
}

pub fn channel_line(ix: &Index<'_>) -> Found<ChannelLine> {
   ix.literal(LINE)
      .into_iter()
      .decoded("channel line", |func| decode(ix, &func))
}

pub fn channel_buttons(ix: &Index<'_>) -> Found<ChannelButtons> {
   ix.literal(BUTTONS)
      .into_iter()
      .decoded("channel buttons", |func| decode_buttons(ix, &func))
}

fn decode_buttons(ix: &Index<'_>, func: &Func<'_>) -> Found<ChannelButtons> {
   let steps = func.steps();
   let data = ix
      .isa
      .slot_arg(1)
      .ok_or("no register for the captured values")?;
   let fields = fields(ix, &steps, data);
   let behind = |size: u8| {
      fields
         .iter()
         .copied()
         .find(|field| field.size == 8 && points_at(&steps, field.at) == Some(size))
   };
   let shown = behind(1).ok_or("the channel buttons read no flag")?;
   let channel = behind(8).ok_or("the channel buttons read no channel id")?;
   let named = steps[channel.at..].iter().take(NEAR).any(|step| {
      matches!(step.op, Op::Store { value: Value::Imm(len), size: 8, .. } if len == BUTTONS.len() as u64)
   });
   if !named || channel.at < shown.at {
      return Err(format!(
         "{:#x} does not name the channel buttons after its channel",
         func.start
      ));
   }
   let length = ix.isa.arg(2).ok_or("no third argument register")?;
   let held = holding(ix, &steps, data);
   let (filled, badge, size) = steps
      .iter()
      .enumerate()
      .find_map(|(at, step)| {
         let Op::CmpMem {
            base,
            offset: filled,
            size: 8,
            value: 1,
         } = step.op
         else {
            return None;
         };
         if held[at] & (1 << base) == 0 {
            return None;
         }
         let near = &steps[at + 1..steps.len().min(at + 1 + NEAR)];
         let badge = near.iter().find_map(|step| {
            match step.op {
               Op::Offset {
                  base: from, offset, ..
               } if from == base && offset > filled => Some(offset),
               _ => None,
            }
         })?;
         let size = near.iter().find_map(|step| {
            match step.op {
               Op::Imm { reg, value } if reg == length => usize::try_from(value).ok(),
               _ => None,
            }
         })?;
         Some((
            usize::try_from(filled).ok()?,
            usize::try_from(badge).ok()?,
            size,
         ))
      })
      .ok_or("the channel buttons take no badge")?;
   if badge + size > shown.offset {
      return Err(format!(
         "the badge at +{badge:#x} runs into the flag at +{:#x}",
         shown.offset
      ));
   }
   Ok(ChannelButtons {
      func: func.start,
      shown: shown.offset,
      channel: channel.offset,
      filled,
      badge,
      size,
   })
}

fn points_at(steps: &[Step], at: usize) -> Option<u8> {
   let Op::Load { reg: pointer, .. } = steps[at].op else {
      return None;
   };
   match steps.get(at + 1)?.op {
      Op::Load {
         base,
         offset: 0,
         size,
         ..
      } if base == pointer => Some(size),
      _ => None,
   }
}

fn decode(ix: &Index<'_>, func: &Func<'_>) -> Found<ChannelLine> {
   let steps = func.steps();
   let data = ix.isa.arg(0).ok_or("no first argument register")?;
   let fields = fields(ix, &steps, data);
   let first = |size: u8| fields.iter().copied().find(|field| field.size == size);
   let channel = first(8).ok_or("the channel line reads no channel id")?;
   let slot = kept(&steps, channel.at).ok_or("the channel id is not kept in the frame")?;
   let kind = first(2).ok_or("the channel line reads no channel type")?;
   let asked = next_call(&steps, kind.at + 1).ok_or("nothing is called after the channel type")?;
   let flag = |index: usize| {
      let reg = ix.isa.arg(index)?;
      let at = source(ix, &steps, asked.0, reg)?;
      fields
         .iter()
         .find(|field| field.at == at && field.size == 1)
   };
   let muted = flag(1).ok_or("the muted flag is not passed after the channel type")?;
   let selected = flag(2).ok_or("the selected flag is not passed after the channel type")?;
   if muted.offset == selected.offset || asked.0 - kind.at > NEAR {
      return Err(format!(
         "the flags at {:#x} do not follow the channel type",
         steps[asked.0].at
      ));
   }
   let id = ix.isa.arg(0).ok_or("no first argument register")?;
   let (named_at, name) = steps
      .iter()
      .enumerate()
      .skip(asked.0 + 1)
      .filter(|(_, step)| {
         matches!(step.op, Op::Load { reg, base, offset, size: 8 } if reg == id && (base, offset) == slot)
      })
      .find_map(|(at, _)| {
         let call = next_call(&steps, at + 1).filter(|call| call.0 - at <= NEAR)?;
         let told = fields
            .iter()
            .any(|field| field.size == 1 && field.at < call.0 && call.0 - field.at <= 2 * NEAR);
         told.then_some(call)
      })
      .ok_or("the channel name is never built")?;
   let after = fields
      .iter()
      .filter(|field| field.size == 1 && field.at > named_at)
      .copied()
      .collect::<Vec<_>>();
   let buttons = after
      .windows(2)
      .find(|pair| pair[1].offset == pair[0].offset + 1 && pair[1].at - pair[0].at <= NEAR)
      .map(|pair| [pair[0].offset, pair[1].offset])
      .ok_or("the channel line reads no button flags")?;
   Ok(ChannelLine {
      func: func.start,
      name,
      channel: channel.offset,
      kind: kind.offset,
      muted: muted.offset,
      buttons,
   })
}

fn fields(ix: &Index<'_>, steps: &[Step], data: Reg) -> Vec<Field> {
   holding(ix, steps, data)
      .into_iter()
      .zip(steps)
      .enumerate()
      .filter_map(|(at, (held, step))| {
         match step.op {
            Op::Load {
               base, offset, size, ..
            } if held & (1 << base) != 0 && FIELDS.contains(&offset) => {
               usize::try_from(offset)
                  .ok()
                  .map(|offset| Field { at, offset, size })
            },
            _ => None,
         }
      })
      .collect()
}

fn holding(ix: &Index<'_>, steps: &[Step], data: Reg) -> Vec<u64> {
   let mut held = 1_u64 << data;
   let mut spilled = Vec::new();
   let mut before = Vec::with_capacity(steps.len());
   for step in steps {
      before.push(held);
      if let Op::Store {
         value,
         base,
         offset,
         ..
      } = step.op
         && held & (1 << base) == 0
      {
         spilled.retain(|&slot| slot != (base, offset));
         if matches!(value, Value::Reg(reg) if held & (1 << reg) != 0) {
            spilled.push((base, offset));
         }
      }
      let copy = match step.op {
         Op::Move { dst, src } if held & (1 << src) != 0 => 1 << dst,
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } if spilled.contains(&(base, offset)) => 1 << reg,
         _ => 0,
      };
      held &= !u64::from(step.writes);
      if flow::calls(step) {
         held &= !u64::from(ix.isa.caller_saved());
      }
      held |= copy;
   }
   before
}

fn kept(steps: &[Step], at: usize) -> Option<(Reg, isize)> {
   let Op::Load { reg: loaded, .. } = steps[at].op else {
      return None;
   };
   steps[at + 1..].iter().take(NEAR).find_map(|step| {
      match step.op {
         Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 8,
         } if reg == loaded => Some((base, offset)),
         _ => None,
      }
   })
}

fn next_call(steps: &[Step], from: usize) -> Option<(usize, usize)> {
   steps.iter().enumerate().skip(from).find_map(|(at, step)| {
      match step.op {
         Op::Call(callee) => Some((at, callee)),
         _ => None,
      }
   })
}

fn source(ix: &Index<'_>, steps: &[Step], at: usize, reg: Reg) -> Option<usize> {
   let (mut at, mut reg) = (at, reg);
   for _ in 0..3 {
      let bit = 1 << reg;
      let set = (at.saturating_sub(TRACE)..at).rev().find_map(|before| {
         let step = &steps[before];
         if flow::calls(step) && ix.isa.caller_saved() & bit != 0 {
            return Some(None);
         }
         (step.writes & bit != 0).then_some(Some(before))
      })??;
      match steps[set].op {
         Op::Move { src, .. } => (at, reg) = (set, src),
         _ => return Some(set),
      }
   }
   None
}
