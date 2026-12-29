use iced_x86::Mnemonic;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   layout,
   pick::Pick,
};

const TOOLBAR_MEMBERS_ID: &[u8] = b"tb-members";
const STACK_ARGS: u64 = 0x80;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ChannelToolbar {
   pub button:  ToolbarButton,
   pub add:     usize,
   pub members: usize,
   pub bytes:   usize,
}

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ToolbarButton {
   pub make:       usize,
   pub bytes:      usize,
   pub click:      usize,
   pub takes_flag: bool,
}

pub fn channel_toolbar(ix: &CodeMap<'_>) -> Found<ChannelToolbar> {
   let ids = ix.text(TOOLBAR_MEMBERS_ID).into_iter();
   let loads = ids.flat_map(|id| ix.uses(id).map(move |site| (site, id)));
   let mut missed = None;
   let toolbars = loads.filter_map(|(site, id)| {
      let toolbar = toolbar_at(ix, site, id);
      toolbar.map_err(|err| missed = Some(err)).ok()
   });
   let toolbars = toolbars.settled();
   match missed {
      Some(err) if toolbars.is_empty() => Err(err),
      _ => toolbars.into_iter().single("members toolbar"),
   }
}

fn toolbar_at(ix: &CodeMap<'_>, load: usize, members_id: usize) -> Found<ChannelToolbar> {
   const CLOSURE: usize = 16;
   let toolbar = ix
      .function(load)
      .ok_or_else(|| format!("the members button id at {load:#x} is in no function"))?;
   let body = toolbar.flat_body();
   let loaded = body
      .find(load)
      .ok_or("the members button id is loaded in outlined code")?;
   let mut calls = body.calls().skip_while(|(line, _)| line.at < loaded);
   let (built, button) = calls
      .find(|(line, _)| line.after_slot(0) == Val::Addr(members_id))
      .ok_or("no button is built with the members id")?;
   let mut behind = body.after(built.at);
   let returned = behind
      .find(|line| line.op() == Op::Ret)
      .ok_or("the members toolbar never returns past its button")?;
   let behind = body
      .calls()
      .filter(|(line, _)| (built.at + 1..returned.at).contains(&line.at));
   let behind = behind.map(|(_, callee)| callee).collect::<Vec<_>>();
   let Some((&append, setters)) = behind.split_last() else {
      return Err("the members toolbar appends nothing behind its button".to_owned());
   };
   let appends = |&callee: &usize| {
      let func = ix.func(callee);
      callee == append || func.is_ok_and(|func| func.calls().contains(&append))
   };
   if append == button || setters.iter().any(appends) {
      return Err(format!(
         "the members toolbar appends with {append:#x} more than once"
      ));
   }
   let handlers = setters
      .iter()
      .filter_map(|&setter| handler_store(ix, setter));
   let (on_click, button_size) = handlers.single("members toolbar click handler")?;
   let toolbar_size = appended_size(ix, append)?;
   if on_click + CLOSURE > button_size {
      return Err(format!(
         "the click handler +{on_click:#x} sits past the {button_size:#x} bytes of its button"
      ));
   }
   if button_size.max(toolbar_size) > layout::SCRATCH_BYTES {
      return Err(format!(
         "a toolbar of {toolbar_size:#x} bytes with buttons of {button_size:#x} outgrows the \
          scratch buffers"
      ));
   }
   Ok(ChannelToolbar {
      button:  ToolbarButton {
         make:       button,
         bytes:      button_size,
         click:      on_click,
         takes_flag: takes_flag(ix, button)?,
      },
      add:     append,
      members: members_id,
      bytes:   toolbar_size,
   })
}

fn appended_size(ix: &CodeMap<'_>, append: usize) -> Found<usize> {
   let toolbar = ix.isa.takes_after_slot(0)?;
   let steps = ix.func(append)?.flat_steps();
   let copied = copies_from(ix, &steps, toolbar);
   if copied.is_empty()
      && let Some(size) = inline_move(ix, &steps, toolbar)
   {
      return Ok(size);
   }
   copied.into_iter().single("members toolbar append copy")
}

fn takes_flag(ix: &CodeMap<'_>, button: usize) -> Found<bool> {
   const WITHOUT: usize = 5;
   const WITH: usize = 6;
   match last_param(ix, button)? {
      WITHOUT => Ok(false),
      WITH => Ok(true),
      last => {
         Err(format!(
            "the toolbar button {button:#x} takes {} arguments",
            last + 1
         ))
      },
   }
}

fn last_param(ix: &CodeMap<'_>, func: usize) -> Found<usize> {
   let func = ix.func(func)?;
   let last = if let Isa::X86_64 { win64 } = ix.isa {
      last_on_stack(ix, &func, win64)?
   } else {
      last_in_register(&func)
   };
   last.ok_or_else(|| format!("{:#x} reads no argument", func.start))
}

fn last_on_stack(ix: &CodeMap<'_>, func: &Func<'_>, win64: bool) -> Found<Option<usize>> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      OpKind,
      Register,
   };
   let (registers, first) = if win64 { (4, 0x28) } else { (6, 8) };
   let code = ix
      .image
      .read(func.start, func.size())
      .ok_or_else(|| format!("{:#x} is unmapped", func.start))?;
   let mut depth = 0_u64;
   let (mut framed, mut last) = (None, None);
   for insn in &mut Decoder::with_ip(64, code, func.start as u64, DecoderOptions::NONE) {
      match insn.mnemonic() {
         Mnemonic::Call | Mnemonic::Jmp | Mnemonic::Ret => break,
         Mnemonic::Push => depth += 8,
         Mnemonic::Sub
            if insn.op0_register() == Register::RSP && insn.op1_kind() != OpKind::Register =>
         {
            depth += insn.immediate(1);
         },
         Mnemonic::Mov
            if insn.op0_register() == Register::RBP && insn.op1_register() == Register::RSP =>
         {
            framed = Some(depth);
         },
         _ => {},
      }
      if insn.mnemonic() == Mnemonic::Lea
         || insn.op0_kind() == OpKind::Memory
         || insn.memory_index() != Register::None
         || !(0..insn.op_count()).any(|op| insn.op_kind(op) == OpKind::Memory)
      {
         continue;
      }
      let below = match insn.memory_base() {
         Register::RSP => Some(depth),
         Register::RBP => framed,
         _ => None,
      };
      if let Some(entry) = below.and_then(|below| insn.memory_displacement64().checked_sub(below))
         && (first..first + STACK_ARGS).contains(&entry)
      {
         let index = registers + usize::try_from((entry - first) / 8).unwrap_or(0);
         last = last.max(Some(index - 1));
      }
   }
   Ok(last)
}

fn last_in_register(func: &Func<'_>) -> Option<usize> {
   let mut last = None;
   let mut written = 0_u32;
   for step in func.steps() {
      if flow::calls(&step) {
         break;
      }
      let read = match step.op {
         Op::Move { src, .. } => Some(src),
         Op::Store {
            value: Value::Reg(value),
            ..
         } => Some(value),
         _ => None,
      };
      if let Some(reg) = read.filter(|&reg| reg < 8 && written & 1 << reg == 0) {
         last = last.max(Some(usize::from(reg)));
      }
      written |= step.writes;
   }
   last
}

fn handler_store(ix: &CodeMap<'_>, setter: usize) -> Option<(usize, usize)> {
   let button = ix.isa.slot_arg(0)?;
   let body = ix.func(setter).ok()?.flat_body();
   let held = RegSet::along(ix.isa, &body.steps, button);
   let mut words = Vec::new();
   let mut vtables = Vec::new();
   for (line, held) in body.lines().zip(held) {
      let is_vtable = |value: Value| matches!(line.value(value), Val::Addr(_));
      match line.op() {
         Op::Store {
            value: value @ Value::Reg(_),
            base,
            disp,
            size: 8,
         } if held.has(base) => {
            words.push(disp);
            vtables.extend(is_vtable(value).then_some(disp - 8));
         },
         Op::StorePair {
            values: [_, value],
            base,
            disp,
            size: 8,
         } if held.has(base) && is_vtable(Value::Reg(value)) => {
            words.push(disp);
            vtables.push(disp);
         },
         _ => {},
      }
   }
   let on_clicks = vtables.into_iter().filter(|disp| words.contains(disp));
   let on_clicks = on_clicks.filter_map(|disp| usize::try_from(disp).ok());
   let on_click = on_clicks.settled().into_iter().lone()?;
   let size = copies_from(ix, &body.steps, button).into_iter().lone()?;
   Some((on_click, size))
}

fn copies_from(ix: &CodeMap<'_>, steps: &[Step], src: Reg) -> Vec<usize> {
   const RSI: Reg = 6;
   let (Some(from), Some(len)) = (ix.isa.arg(1), ix.isa.arg(2)) else {
      return Vec::new();
   };
   let body = Body::new(ix, steps.to_vec());
   let held = RegSet::along(ix.isa, steps, src);
   let sizes = body.lines().zip(held).filter_map(|(line, held)| {
      let (from, len, unit) = match line.step.native {
         Native::X86(Mnemonic::Movsb) => (RSI, 1, 1),
         Native::X86(Mnemonic::Movsq) => (RSI, 1, 8),
         _ if flow::calls(line.step) || matches!(line.op(), Op::Jump(_)) => (from, len, 1),
         _ => return None,
      };
      let Val::Imm(count) = line.reg(len) else {
         return None;
      };
      let count = usize::try_from(count).ok()?;
      held.has(from).then_some(count * unit)
   });
   sizes.settled()
}

pub fn inline_move(ix: &CodeMap<'_>, steps: &[Step], src: Reg) -> Option<usize> {
   let body = &steps[..steps.iter().position(|step| step.op == Op::Ret)?];
   let from = RegSet::along(ix.isa, body, src);
   let to = RegSet::along(ix.isa, body, ix.isa.slot()?);
   let mut read = Vec::new();
   let mut written = Vec::new();
   for (step, (from, to)) in body.iter().zip(from.into_iter().zip(to)) {
      let word = |place: Place, stores: bool| (place, usize::from(place.size), stores);
      let twice = |place: Place, stores: bool| (place, 2 * usize::from(place.size), stores);
      let (place, size, stores) = match step.op {
         Op::LoadPair { .. } => twice(step.op.loads().next()?.1, false),
         Op::StorePair { .. } => twice(step.op.stores().next()?.1, true),
         op => {
            if let Some((stores, count, place)) = op.vectors() {
               (place, usize::from(count) * usize::from(place.size), stores)
            } else if let Some((_, from)) = op.load() {
               word(from, false)
            } else if let Some((_, into)) = op.store() {
               word(into, true)
            } else {
               continue;
            }
         },
      };
      let (held, spans) = if stores {
         (to, &mut written)
      } else {
         (from, &mut read)
      };
      if held.has(place.base) {
         spans.push((place.field()?, size));
      }
   }
   written.sort_unstable();
   let end = written.iter().try_fold(0, |end, span| {
      (span.0 == end && read.contains(span)).then_some(end + span.1)
   })?;
   (end > 0).then_some(end)
}
