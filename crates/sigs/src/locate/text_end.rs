use iced_x86::{
   Decoder,
   DecoderOptions,
   Mnemonic,
   OpKind,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Reg,
      Step,
      flow,
   },
   only,
};

const SOURCE: &str = "line_layout.rs";
const FEWEST_SITES: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TextEnd {
   pub position: usize,
   pub sites:    Vec<usize>,
   pub layout:   usize,
   pub width:    usize,
}

struct Read {
   made:   usize,
   holder: Reg,
   line:   Reg,
   field:  isize,
   len:    isize,
}

pub fn text_end(ix: &Index<'_>) -> Found<TextEnd> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("the end of a line of text is only read on x86-64".to_owned());
   }
   let found = ix
      .source(SOURCE)
      .iter()
      .filter_map(|func| asked(ix, func))
      .collect::<Vec<_>>();
   match &found[..] {
      [end] => Ok(end.clone()),
      _ => Err(format!("text end matched {} times", found.len())),
   }
}

fn asked(ix: &Index<'_>, position: &Func<'_>) -> Option<TextEnd> {
   let calls = position
      .flat_call_sites()
      .into_iter()
      .filter_map(|site| {
         let steps = ix.function(site)?.flat_steps();
         let at = steps.iter().position(|step| step.at == site)?;
         let read = read(ix.isa, &steps, at)?;
         let floats = floats(ix, steps[read.made].at, site, read.holder);
         let (base, inner) = pointed(ix.isa, &steps, at, ix.isa.slot_arg(0)?);
         let layout = (base == read.line).then(|| read.field - inner);
         Some((site, read, layout, floats))
      })
      .collect::<Vec<_>>();
   let sure = calls
      .iter()
      .filter_map(|(_, read, layout, _)| Some(((*layout)?, read.len)))
      .collect::<Vec<_>>();
   if sure.len() < FEWEST_SITES {
      return None;
   }
   let (layout, len) = only(sure, "text end fields").ok()?;
   let own = own_fields(ix.isa, &position.flat_steps(), layout)?;
   let ends = calls
      .iter()
      .filter(|(_, read, sure, _)| {
         read.len == len
            && (sure.is_some()
               || calls
                  .iter()
                  .any(|(_, other, sure, _)| sure.is_some() && other.field == read.field))
      })
      .collect::<Vec<_>>();
   let widths = ends
      .iter()
      .flat_map(|(.., floats)| floats.iter().copied())
      .filter(|field| own.contains(field))
      .collect::<Vec<_>>();
   Some(TextEnd {
      position: position.start,
      sites:    ends.iter().map(|(site, ..)| *site).collect(),
      layout:   usize::try_from(layout).ok()?,
      width:    usize::try_from(only(widths, "text width field").ok()?).ok()?,
   })
}

fn read(isa: Isa, steps: &[Step], at: usize) -> Option<Read> {
   let (from, holder, len) = loaded(isa, steps, at, isa.slot_arg(1)?)?;
   let (made, line, field) = loaded(isa, steps, from, holder)?;
   let Op::Load { reg: holder, .. } = steps[made].op else {
      return None;
   };
   Some(Read {
      made,
      holder,
      line,
      field,
      len,
   })
}

fn floats(ix: &Index<'_>, start: usize, end: usize, holder: Reg) -> Vec<isize> {
   let Some(code) = ix.image.read(start, end.saturating_sub(start)) else {
      return Vec::new();
   };
   Decoder::with_ip(64, code, start as u64, DecoderOptions::NONE)
      .into_iter()
      .filter(|insn| {
         insn.mnemonic() == Mnemonic::Movss
            && insn.op_kind(1) == OpKind::Memory
            && insn.memory_base().is_gpr64()
            && insn.memory_base().number() == usize::from(holder)
      })
      .filter_map(|insn| isize::try_from(insn.memory_displacement64().cast_signed()).ok())
      .collect()
}

fn loaded(isa: Isa, steps: &[Step], at: usize, mut reg: Reg) -> Option<(usize, Reg, isize)> {
   for (index, step) in steps[..at].iter().enumerate().rev() {
      if flow::calls(step) && isa.caller_saved() & 1 << reg != 0 {
         return None;
      }
      if step.writes & 1 << reg == 0 {
         continue;
      }
      match step.op {
         Op::Move { dst, src } if dst == reg => reg = src,
         Op::Load {
            reg: into,
            base,
            offset,
            size: 8,
         } if into == reg => return Some((index, base, offset)),
         _ => return None,
      }
   }
   None
}

fn pointed(isa: Isa, steps: &[Step], at: usize, mut reg: Reg) -> (Reg, isize) {
   for step in steps[..at].iter().rev() {
      if flow::calls(step) && isa.caller_saved() & 1 << reg != 0 {
         break;
      }
      if step.writes & 1 << reg == 0 {
         continue;
      }
      match step.op {
         Op::Move { dst, src } if dst == reg => reg = src,
         Op::Offset {
            reg: into,
            base,
            offset,
         } if into == reg => return (base, offset),
         _ => break,
      }
   }
   (reg, 0)
}

fn own_fields(isa: Isa, steps: &[Step], layout: isize) -> Option<Vec<isize>> {
   let mut held = None;
   let mut seen = 0;
   flow::follow(isa, steps, isa.slot_arg(0)?, |step, holds| {
      seen += 1;
      if let Op::Load {
         reg,
         base,
         offset,
         size: 8,
      } = step.op
         && offset == layout
         && holds(base)
      {
         held.get_or_insert((seen, reg));
      }
   });
   let (after, reg) = held?;
   let mut fields = Vec::new();
   flow::follow(isa, &steps[after..], reg, |step, holds| {
      if let Op::Offset { base, offset, .. } = step.op
         && holds(base)
      {
         fields.push(offset);
      }
   });
   Some(fields)
}
