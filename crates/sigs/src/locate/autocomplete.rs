use std::collections::{
   BTreeSet,
   HashMap,
};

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
      Func,
      Index,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      arg_offset,
      copies,
      regs_of,
      seeded_steps,
      serde_layout,
   },
   one,
   only,
};

const STRING: usize = 3 * size_of::<u64>();
pub const BUILD_ARGS: usize = 14;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Autocomplete {
   pub build:      usize,
   pub state_size: usize,
   pub none:       u32,
   pub trigger:    usize,
   pub query:      usize,
   pub items:      usize,
   pub item_size:  usize,
   pub label:      usize,
   pub insert:     usize,
   pub absent:     Vec<usize>,
}

fn ranges(size: usize, fields: &mut [(usize, usize)]) -> Found<()> {
   fields.sort_unstable();
   let mut end = 0;
   for &(at, len) in fields.iter() {
      if at < end || at.checked_add(len).is_none_or(|next| next > size) {
         return Err(format!(
            "autocomplete: invalid {len}-byte field at {at} in {size} bytes"
         ));
      }
      end = at + len;
   }
   Ok(())
}

pub fn autocomplete(ix: &Index<'_>) -> Found<Autocomplete> {
   let func = builder(ix)?;
   let build = func.start;
   if !crate::locate::stack_arity(ix, &func).is_some_and(|args| args <= BUILD_ARGS) {
      return Err("autocomplete builder argument count changed".into());
   }
   let first = ix.isa.arg(0).ok_or("no return slot")?;
   let steps = seeded_steps(ix, func.flat_steps(), &[(first, 0)]);
   let regs = regs_of(ix, &steps);
   let saved_out = steps
      .iter()
      .zip(&regs)
      .filter_map(|(step, regs)| {
         let Op::Store {
            value: Value::Reg(src),
            base,
            offset,
            size: 8,
         } = step.op
         else {
            return None;
         };
         let Val::Stack(base) = regs[usize::from(base)] else {
            return None;
         };
         (arg_offset(regs[usize::from(src)]) == Some(0)).then_some(base + offset)
      })
      .collect::<BTreeSet<_>>();
   let (state_size, src) = only(
      copies(ix, &steps, &regs)
         .into_iter()
         .filter_map(|copy| {
            let Val::Stack(src) = copy.src else {
               return None;
            };
            let out = match copy.dest {
               Val::Spilled { slot, bias: 0 } => saved_out.contains(&slot),
               Val::Unknown => returned(ix, &steps, copy.step),
               _ => false,
            };
            out.then_some((copy.len, src))
         })
         .collect(),
      "autocomplete return copy",
   )?;
   let none = only(
      steps
         .iter()
         .zip(&regs)
         .filter_map(|(step, regs)| {
            let Op::CmpMem {
               base,
               offset,
               size: 4,
               value,
            } = step.op
            else {
               return None;
            };
            (regs[usize::from(base)] == Val::Stack(src.checked_sub(offset)?)).then_some(value)
         })
         .collect(),
      "autocomplete empty discriminant",
   )?;
   let callees = func.calls().into_iter().collect::<BTreeSet<_>>();
   let (trigger, query, items, item_size) = only(
      callees
         .into_iter()
         .filter_map(|at| selection(ix, &ix.func(at).ok()?))
         .collect(),
      "autocomplete selection",
   )?;
   ranges(state_size, &mut [
      (0, 4),
      (trigger, 4),
      (query, STRING),
      (items, STRING),
   ])?;
   let (label, insert, absent) = match mention(ix, item_size) {
      Ok(found) => {
         if !rewrites_mention(ix, &steps, found.1) {
            return Err("zero item is not a mention suggestion".into());
         }
         found
      },
      Err(serde) => {
         dropped(ix, &func, &steps, item_size).map_err(|drop| format!("{serde}; {drop}"))?
      },
   };
   Ok(Autocomplete {
      build,
      state_size,
      none: u32::try_from(none).map_err(|e| e.to_string())?,
      trigger,
      query,
      items,
      item_size,
      label,
      insert,
      absent,
   })
}

fn returned(ix: &Index<'_>, steps: &[Step], copy: usize) -> bool {
   const EPILOGUE: usize = 20;
   let Some(first) = ix.isa.arg(0) else {
      return false;
   };
   let Some(out) = steps[..copy]
      .iter()
      .rev()
      .find(|step| step.writes & 1 << first != 0)
      .and_then(|step| match step.op {
         Op::Move { dst, src } if dst == first => Some(src),
         _ => None,
      })
   else {
      return false;
   };
   let mut after = steps[copy + 1..].iter().take(EPILOGUE);
   after.next().is_some_and(|step| {
      step.op
         == Op::Move {
            dst: ix.isa.ret(),
            src: out,
         }
   }) && after
      .find(|step| {
         !matches!(
            step.native,
            Native::X86(Mnemonic::Add | Mnemonic::Pop | Mnemonic::Movaps | Mnemonic::Movdqa)
         )
      })
      .is_some_and(|step| step.op == Op::Ret)
}

fn builder<'a>(ix: &'a Index<'a>) -> Found<Func<'a>> {
   let candidates = ix
      .source("autocomplete_query.rs")
      .iter()
      .filter_map(|func| {
         let triggers: BTreeSet<_> = func
            .steps()
            .iter()
            .filter_map(|step| {
               match step.op {
                  Op::Cmp { value, .. } | Op::CmpMem { value, .. } => Some(value),
                  _ => None,
               }
            })
            .collect();
         b"#:@"
            .iter()
            .all(|&c| triggers.contains(&u64::from(c)))
            .then_some(func.start)
      })
      .collect::<Vec<_>>();
   ix.func(one("autocomplete builder", &candidates)?)
}

fn selection(ix: &Index<'_>, func: &Func<'_>) -> Option<(usize, usize, usize, usize)> {
   let (prev, trigger) = (ix.isa.arg(0)?, ix.isa.arg(1)?);
   let steps = seeded_steps(ix, func.head(48), &[(prev, 0)]);
   let regs = regs_of(ix, &steps);
   let field = |i: usize, base: Reg, offset: isize| {
      usize::try_from(arg_offset(regs[i][usize::from(base)])?.checked_add(offset)?).ok()
   };
   let loads = |before: &[Step], at: usize| {
      before.iter().enumerate().any(|(j, step)| {
         matches!(step.op,
         Op::Load {base, offset, size: 8, ..} if field(j, base, offset) == Some(at))
      })
   };
   let mut trigger_field = None;
   let mut compared: Option<usize> = None;
   let mut query = None;
   for (i, step) in steps.iter().enumerate().skip(1) {
      if trigger_field.is_some() && query.is_none() && flow::calls(step) {
         query = field(i, prev, 0).or_else(|| {
            let len = compared?;
            let ptr = len.checked_sub(8)?;
            loads(&steps[..i], ptr).then_some(ptr.checked_sub(8)?)
         });
         query?;
      } else if matches!(step.native, Native::X86(Mnemonic::Cmp | Mnemonic::Imul)) {
         let code = ix.image.read(step.at, usize::from(step.len))?;
         let ins = Decoder::new(64, code, DecoderOptions::NONE).decode();
         if ins.mnemonic() == Mnemonic::Cmp
            && ins.op0_kind() == OpKind::Memory
            && ins.memory_index() == Register::None
            && ins.op1_kind() == OpKind::Register
            && query.is_none()
         {
            let read = field(
               i,
               Reg::try_from(ins.memory_base().number()).ok()?,
               isize::try_from(ins.memory_displacement64().cast_signed()).ok()?,
            );
            let with = ins.op1_register();
            if with.is_gpr32() && with.number() == usize::from(trigger) {
               trigger_field = read;
            } else if with.is_gpr64() && trigger_field.is_some() {
               compared = read;
            }
         } else if ins.mnemonic() == Mnemonic::Imul
            && query.is_some()
            && ins.op_count() == 3
            && ins.op1_kind() == OpKind::Register
            && ins.op1_register().is_gpr64()
         {
            let Val::Spilled { slot, bias: 0 } = regs[i][ins.op1_register().number()] else {
               return None;
            };
            let len = usize::try_from(arg_offset(Val::Stack(slot))?).ok()?;
            let ptr = len.checked_sub(8)?;
            if !loads(&steps[..i], ptr) {
               return None;
            }
            return Some((
               trigger_field?,
               query?,
               ptr.checked_sub(8)?,
               usize::try_from(ins.immediate(2)).ok()?,
            ));
         }
      }
   }
   None
}

fn mention(ix: &Index<'_>, size: usize) -> Found<(usize, usize, Vec<usize>)> {
   const OPTIONS: [&[u8]; 8] = [
      b"secondary",
      b"avatar",
      b"surrogate",
      b"section",
      b"mention",
      b"discriminator",
      b"static_route",
      b"avatar_discriminator",
   ];
   let func = serde_layout::serializer(ix, b"AutocompleteItem", &[b"name", b"insert"])?;
   let steps = func.steps();
   let offset = |name| serde_layout::offset(ix, &steps, name);
   let ser = |name| serde_layout::field_serializer(ix, &steps, name);
   let (label, insert) = (offset(b"name")?, offset(b"insert")?);
   let string = ser(b"name")?;
   if string != ser(b"insert")? || !serde_layout::serializes_string(ix, string)? {
      return Err("autocomplete name or insert String changed".into());
   }
   let option = ser(b"secondary")?;
   let compared = |serializer, disp, width, imm| -> Found<()> {
      let value = ix.isa.arg(3).ok_or("no serde value register")?;
      let steps = seeded_steps(ix, ix.func(serializer)?.steps(), &[(value, 0)]);
      if steps.iter().zip(regs_of(ix, &steps)).any(|(step, regs)| matches!(step.op,
         Op::CmpMem {base, offset, size, value}
         if size == width && value == imm && arg_offset(regs[usize::from(base)]).and_then(|base| base.checked_add(offset)) == Some(disp))) {
         Ok(())
      } else { Err("autocomplete optional field niche changed".into()) }
   };
   compared(option, 0, 8, u64::MAX)?;
   compared(ser(b"id")?, 0, 4, 1)?;
   compared(ser(b"color")?, 0, 4, 1)?;
   compared(ser(b"bot")?, 0, 1, 2)?;
   let kind = ix
      .func(ser(b"kind")?)?
      .calls()
      .into_iter()
      .filter_map(|at| ix.func(at).ok())
      .any(|kind| serde_layout::variant(ix, kind, b"user") == Ok(0));
   if !kind {
      return Err("autocomplete user kind changed".into());
   }
   let id = offset(b"id")?;
   let mut fields = vec![
      (id, 16),
      (label, STRING),
      (insert, STRING),
      (offset(b"color")?, 8),
      (offset(b"animated")?, 1),
      (offset(b"bot")?, 1),
      (offset(b"kind")?, 1),
   ];
   let mut absent = Vec::new();
   for key in OPTIONS {
      if ser(key)? != option {
         return Err("autocomplete optional String changed".into());
      }
      let at = offset(key)?;
      fields.push((at, STRING));
      absent.push(at);
   }
   if let Ok(server) = offset(b"server_avatar") {
      compared(ser(b"server_avatar")?, 8, 8, u64::MAX)?;
      fields.push((server, 32));
      absent.push(server.checked_add(8).ok_or("invalid server avatar")?);
   }
   let count = ix.isa.arg(3).ok_or("no serde field count")?;
   let regs = regs_of(ix, &steps);
   let declared = steps
      .iter()
      .position(flow::calls)
      .ok_or("no struct serialization")?;
   if id != 0 || regs[declared][usize::from(count)] != Val::Imm(fields.len() as u64) {
      return Err("autocomplete item has an unknown field or ID niche".into());
   }
   ranges(size, &mut fields)?;
   if !size.is_multiple_of(8)
      || fields.windows(2).any(|f| f[0].0 + f[0].1 != f[1].0)
      || fields
         .last()
         .is_none_or(|&(at, len)| size - (at + len) >= 8)
   {
      return Err("autocomplete item contains unaccounted storage".into());
   }
   Ok((label, insert, absent))
}

const GPR: [Register; 16] = [
   Register::RAX,
   Register::RCX,
   Register::RDX,
   Register::RBX,
   Register::RSP,
   Register::RBP,
   Register::RSI,
   Register::RDI,
   Register::R8,
   Register::R9,
   Register::R10,
   Register::R11,
   Register::R12,
   Register::R13,
   Register::R14,
   Register::R15,
];
const VOLATILE: [Register; 7] = [
   Register::RAX,
   Register::RCX,
   Register::RDX,
   Register::R8,
   Register::R9,
   Register::R10,
   Register::R11,
];
const SERVER_AVATAR: usize = 32;
const MAX_DROP: usize = 0x400;

fn code_of(ix: &Index<'_>, start: usize, max: usize) -> Option<Vec<Instruction>> {
   let func = ix.function(start)?;
   if func.start != start || func.size() > max {
      return None;
   }
   let bytes = ix.image.read(func.start, func.size())?;
   Some(
      Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
         .into_iter()
         .collect(),
   )
}

fn target_of(insn: &Instruction) -> Option<usize> {
   (insn.op0_kind() == OpKind::NearBranch64)
      .then(|| usize::try_from(insn.near_branch_target()).ok())
      .flatten()
}

fn first_arg(ix: &Index<'_>) -> Option<Register> {
   GPR.get(usize::from(ix.isa.arg(0)?)).copied()
}

struct Passed {
   at:      isize,
   target:  usize,
   guarded: bool,
}

fn guard(
   code: &[Instruction],
   index: usize,
   regs: &HashMap<Register, isize>,
) -> Option<(isize, usize)> {
   let cmp = code.get(index.checked_sub(1)?)?;
   let base = cmp.memory_base();
   let skipped = compares_niche(cmp, base, cmp.memory_displacement64());
   let field = isize::try_from(cmp.memory_displacement64().cast_signed()).ok()?;
   let at = regs.get(&base)?.checked_add(field)?;
   let target = target_of(&code[index])?;
   let forward = code[index + 1..]
      .iter()
      .any(|insn| insn.ip() == target as u64);
   (skipped && forward && code[index].mnemonic() == Mnemonic::Je).then_some((at, target))
}

fn passed(ix: &Index<'_>, start: usize, arg: Register) -> Option<Vec<Passed>> {
   let code = code_of(ix, start, MAX_DROP)?;
   let end = start + ix.function(start)?.size();
   let mut regs = HashMap::from([(arg, 0isize)]);
   let mut slots = HashMap::<(Register, u64), isize>::new();
   let mut out = Vec::new();
   let mut open = None::<(isize, usize)>;
   for (index, insn) in code.iter().enumerate() {
      if open.is_some_and(|(_, until)| insn.ip() == until as u64) {
         open = None;
      }
      let full = |reg: Register| reg.full_register();
      let dst = (insn.op_count() > 0 && insn.op0_kind() == OpKind::Register)
         .then(|| full(insn.op0_register()));
      let simple_mem = insn.memory_index() == Register::None && !insn.is_ip_rel_memory_operand();
      match insn.mnemonic() {
         Mnemonic::Nop | Mnemonic::Int3 => {},
         Mnemonic::Ret => return Some(out),
         Mnemonic::Call | Mnemonic::Jmp => {
            let target = target_of(insn)?;
            if (start..end).contains(&target) {
               return None;
            }
            if let Some(&at) = regs.get(&arg) {
               let guarded = match open {
                  Some((field, _)) if field == at => true,
                  Some(_) => return None,
                  None => false,
               };
               out.push(Passed {
                  at,
                  target,
                  guarded,
               });
            }
            if insn.mnemonic() == Mnemonic::Jmp && open.is_none() {
               return Some(out);
            }
            for reg in VOLATILE {
               regs.remove(&reg);
            }
         },
         Mnemonic::Mov
            if insn.op0_kind() == OpKind::Memory
               && insn.op1_kind() == OpKind::Register
               && simple_mem =>
         {
            let key = (insn.memory_base(), insn.memory_displacement64());
            let value = insn
               .op1_register()
               .is_gpr64()
               .then(|| regs.get(&full(insn.op1_register())).copied())
               .flatten();
            match value {
               Some(value) => slots.insert(key, value),
               None => slots.remove(&key),
            };
         },
         Mnemonic::Cmp if insn.op0_kind() == OpKind::Memory => {},
         Mnemonic::Je if open.is_none() => open = Some(guard(&code, index, &regs)?),
         _ if insn.op0_kind() == OpKind::Memory => {
            if simple_mem {
               slots.remove(&(insn.memory_base(), insn.memory_displacement64()));
            }
         },
         Mnemonic::Mov
            if dst.is_some()
               && insn.op0_register().is_gpr64()
               && insn.op1_kind() == OpKind::Memory
               && simple_mem =>
         {
            let dst = dst?;
            match slots
               .get(&(insn.memory_base(), insn.memory_displacement64()))
               .copied()
            {
               Some(value) => regs.insert(dst, value),
               None => regs.remove(&dst),
            };
         },
         Mnemonic::Mov
            if dst.is_some()
               && insn.op0_register().is_gpr64()
               && insn.op1_kind() == OpKind::Register =>
         {
            let dst = dst?;
            match regs.get(&full(insn.op1_register())).copied() {
               Some(value) => regs.insert(dst, value),
               None => regs.remove(&dst),
            };
         },
         Mnemonic::Lea if dst.is_some() && insn.op0_register().is_gpr64() && simple_mem => {
            let dst = dst?;
            let disp = isize::try_from(insn.memory_displacement64().cast_signed()).ok()?;
            match regs.get(&insn.memory_base()).copied() {
               Some(value) => regs.insert(dst, value.checked_add(disp)?),
               None => regs.remove(&dst),
            };
         },
         Mnemonic::Add
            if dst.is_some()
               && insn.op0_register().is_gpr64()
               && matches!(
                  insn.op1_kind(),
                  OpKind::Immediate32to64 | OpKind::Immediate8to64
               ) =>
         {
            let dst = dst?;
            let imm = isize::try_from(insn.immediate(1).cast_signed()).ok()?;
            if let Some(value) = regs.get(&dst).copied() {
               regs.insert(dst, value.checked_add(imm)?);
            }
         },
         _ if insn.flow_control() != iced_x86::FlowControl::Next => return None,
         _ => {
            if let Some(dst) = dst {
               regs.remove(&dst);
            }
         },
      }
   }
   None
}

fn compares_niche(insn: &Instruction, arg: Register, disp: u64) -> bool {
   insn.mnemonic() == Mnemonic::Cmp
      && insn.op0_kind() == OpKind::Memory
      && insn.memory_base() == arg
      && insn.memory_index() == Register::None
      && insn.memory_displacement64() == disp
      && insn.memory_size() == iced_x86::MemorySize::UInt64
      && matches!(
         insn.op1_kind(),
         OpKind::Immediate8to64 | OpKind::Immediate32to64
      )
      && insn.immediate(1) == u64::MAX
}

fn option_drop(ix: &Index<'_>, start: usize, arg: Register) -> Option<usize> {
   let code = code_of(ix, start, 0x40)?;
   let [cmp, jne, ret, ..] = code.as_slice() else {
      return None;
   };
   (compares_niche(cmp, arg, 0)
      && jne.mnemonic() == Mnemonic::Jne
      && ret.mnemonic() == Mnemonic::Ret)
      .then(|| target_of(jne))
      .flatten()
}

fn nested_drop(ix: &Index<'_>, start: usize, arg: Register) -> Option<usize> {
   let code = code_of(ix, start, 0x40)?;
   let [cmp, je, add, jmp, ..] = code.as_slice() else {
      return None;
   };
   let skips = je.mnemonic() == Mnemonic::Je
      && target_of(je)
         .and_then(|at| code.iter().find(|insn| insn.ip() == at as u64))
         .is_some_and(|insn| insn.mnemonic() == Mnemonic::Ret);
   let moves = add.mnemonic() == Mnemonic::Add
      && add.op0_kind() == OpKind::Register
      && add.op0_register() == arg
      && matches!(
         add.op1_kind(),
         OpKind::Immediate8to64 | OpKind::Immediate32to64
      )
      && add.immediate(1) == 8;
   (compares_niche(cmp, arg, 8) && skips && moves && jmp.mnemonic() == Mnemonic::Jmp)
      .then(|| target_of(jmp))
      .flatten()
}

struct Dropped {
   strings: Vec<usize>,
   options: Vec<usize>,
   nested:  Option<usize>,
}

fn item_layout(ix: &Index<'_>, drop: usize, arg: Register, size: usize) -> Option<Dropped> {
   const NESTED_TAG: usize = size_of::<u64>();
   let calls = passed(ix, drop, arg)?;
   let mut strings = Vec::new();
   let mut options = Vec::new();
   let mut nested = Vec::new();
   let mut string = None;
   let mut same = |found: usize| *string.get_or_insert(found) == found;
   for call in &calls {
      let inner = if call.guarded {
         Some(call.target)
      } else {
         option_drop(ix, call.target, arg).or_else(|| nested_drop(ix, call.target, arg))
      };
      if inner.is_some_and(|inner| !same(inner)) {
         return None;
      }
   }
   let string = string?;
   let mut guarded = Vec::new();
   for call in calls {
      let at = usize::try_from(call.at).ok()?;
      let target = call.target;
      if target == string && call.guarded {
         guarded.push(at);
      } else if target == string {
         strings.push(at);
      } else if option_drop(ix, target, arg) == Some(string) {
         options.push(at);
      } else if nested_drop(ix, target, arg) == Some(string) {
         nested.push(at);
      } else {
         return None;
      }
   }
   guarded.sort_unstable();
   for at in guarded {
      let follows = strings.iter().chain(&options).any(|&known| known + STRING == at);
      if follows {
         options.push(at);
      } else {
         nested.push(at.checked_sub(NESTED_TAG)?);
      }
   }
   if strings.len() != 2 || options.is_empty() || nested.len() > 1 {
      return None;
   }
   let mut fields = strings
      .iter()
      .chain(&options)
      .map(|&at| (at, STRING))
      .chain(nested.iter().map(|&at| (at, SERVER_AVATAR)))
      .collect::<Vec<_>>();
   ranges(size, &mut fields).ok()?;
   let end = fields.last().map(|&(at, len)| at + len)?;
   let contiguous = fields.windows(2).all(|f| f[0].0 + f[0].1 == f[1].0);
   (fields.first()?.0 == 2 * size_of::<u64>()
      && contiguous
      && (size_of::<u64>()..=2 * size_of::<u64>()).contains(&(size - end)))
   .then_some(Dropped {
      strings,
      options,
      nested: nested.first().copied(),
   })
}

fn item_drop(ix: &Index<'_>, build: &Func<'_>, arg: Register, size: usize) -> Found<Dropped> {
   let mut seen = BTreeSet::from([build.start]);
   let mut layer = vec![build.start];
   let mut strided = BTreeSet::new();
   for _ in 0..3 {
      let mut next = Vec::new();
      for func in layer.iter().filter_map(|&at| ix.function(at)) {
         if let Some(code) = code_of(ix, func.start, MAX_DROP) {
            let steps_over = code.iter().any(|insn| {
               match insn.mnemonic() {
                  Mnemonic::Lea => {
                     insn.memory_index() == Register::None
                        && usize::try_from(insn.memory_displacement64()).ok() == Some(size)
                  },
                  Mnemonic::Add => {
                     insn.op1_kind() == OpKind::Immediate32to64
                        && usize::try_from(insn.immediate(1)).ok() == Some(size)
                  },
                  _ => false,
               }
            });
            if steps_over {
               strided.extend(
                  code
                     .iter()
                     .filter(|insn| insn.mnemonic() == Mnemonic::Call)
                     .filter_map(target_of),
               );
            }
         }
         for callee in func.calls() {
            if seen.insert(callee) {
               next.push(callee);
            }
         }
      }
      layer = next;
   }
   let mut found = strided
      .into_iter()
      .filter_map(|drop| item_layout(ix, drop, arg, size).map(|layout| (drop, layout)))
      .collect::<Vec<_>>();
   match found.len() {
      1 => Ok(found.remove(0).1),
      n => Err(format!("{n} AutocompleteItem drops")),
   }
}

fn dropped(
   ix: &Index<'_>,
   build: &Func<'_>,
   steps: &[crate::index::Step],
   size: usize,
) -> Found<(usize, usize, Vec<usize>)> {
   let arg = first_arg(ix).ok_or("no first argument register")?;
   let layout = item_drop(ix, build, arg, size)?;
   let inserts = layout
      .strings
      .iter()
      .copied()
      .filter(|&at| rewrites_mention(ix, steps, at))
      .collect::<Vec<_>>();
   let insert = crate::one("mention insert Strings", &inserts)?;
   let label = layout
      .strings
      .iter()
      .copied()
      .find(|&at| at != insert)
      .ok_or("no autocomplete label String")?;
   let mut absent = layout.options;
   absent.extend(layout.nested.map(|at| at + size_of::<u64>()));
   Ok((label, insert, absent))
}

fn rewrites_mention(ix: &Index<'_>, steps: &[crate::index::Step], insert: usize) -> bool {
   let Some(first) = ix.isa.arg(0) else {
      return false;
   };
   (0..steps.len()).any(|je| {
      let Some(target) = tag_arm(ix, steps, je) else {
         return false;
      };
      let Ok(start) = steps.binary_search_by_key(&target, |step| step.at) else {
         return false;
      };
      steps[start..].iter().take(36).enumerate().any(|(n, step)| {
         let Some(reg) = insert_address(ix, step, insert) else {
            return false;
         };
         let mut arg = reg == first;
         for next in steps.iter().skip(start + n + 1).take(5) {
            if flow::calls(next) {
               return arg;
            }
            if next.writes & (1 << first) != 0 {
               arg = matches!(next.op, Op::Move {dst, src} if dst == first && src == reg);
            }
         }
         false
      })
   })
}

fn tag_arm(ix: &Index<'_>, steps: &[crate::index::Step], je: usize) -> Option<usize> {
   let Op::Branch(target) = steps[je].op else {
      return None;
   };
   if !matches!(steps[je].native, Native::X86(Mnemonic::Je)) {
      return None;
   }
   let decode = |step: &crate::index::Step| {
      let code = ix.image.read(step.at, usize::from(step.len))?;
      Some(Decoder::new(64, code, DecoderOptions::NONE).decode())
   };
   let loads = |at: usize, tag: Reg| {
      matches!(steps[at].op,
         Op::Load { reg, offset: 0, size: 8, .. } | Op::LoadIndexed { reg, offset: 0, size: 8, .. }
         if reg == tag)
   };
   let reg = |r: Register| Reg::try_from(r.number()).ok();
   let prev = je.checked_sub(1)?;
   let last = decode(&steps[prev])?;
   if last.mnemonic() == Mnemonic::Adc {
      let tag = reg(last.op0_register())?;
      let cmp = prev.checked_sub(1)?;
      let load = cmp.checked_sub(1)?;
      return (last.op1_kind() == OpKind::Immediate8to64
         && last.immediate(1) == u64::MAX
         && matches!(steps[cmp].op, Op::Cmp { reg, value: 1 } if reg == tag)
         && loads(load, tag))
      .then_some(target);
   }
   if last.mnemonic() != Mnemonic::Test
      || last.op0_kind() != OpKind::Register
      || last.op0_register() != last.op1_register()
   {
      return None;
   }
   let folded = reg(last.op0_register())?;
   let window = prev.saturating_sub(4)..prev;
   let cmov = window.clone().rev().find(|&at| {
      decode(&steps[at]).is_some_and(|ins| {
         matches!(ins.mnemonic(), Mnemonic::Cmovae | Mnemonic::Cmovb)
            && reg(ins.op0_register()) == Some(folded)
      })
   })?;
   (window.start..cmov)
      .any(|at| {
         decode(&steps[at]).is_some_and(|ins| {
            let Some(tag) = reg(ins.op0_register()) else {
               return false;
            };
            ins.mnemonic() == Mnemonic::Sub
               && ins.op1_kind() == OpKind::Immediate8to64
               && ins.immediate(1) == 1
               && at > 0
               && loads(at - 1, tag)
         })
      })
      .then_some(target)
}

fn insert_address(ix: &Index<'_>, step: &crate::index::Step, insert: usize) -> Option<Reg> {
   if let Op::Offset { reg, base, offset } = step.op {
      return (reg == base && usize::try_from(offset) == Ok(insert)).then_some(reg);
   }
   if !matches!(step.native, Native::X86(Mnemonic::Lea)) {
      return None;
   }
   let bytes = ix.image.read(step.at, usize::from(step.len))?;
   let lea = Decoder::new(64, bytes, DecoderOptions::NONE).decode();
   if lea.memory_index() == Register::None
      || lea.memory_displacement64() != u64::try_from(insert).ok()?
   {
      return None;
   }
   Reg::try_from(lea.op0_register().full_register().number()).ok()
}

#[cfg(test)]
mod tests {
   use super::ranges;

   #[test]
   fn complete_fields_fit_without_aliasing() {
      assert!(ranges(32, &mut [(8, 24), (0, 4)]).is_ok());
      assert!(ranges(3, &mut [(0, 4)]).is_err());
      assert!(ranges(32, &mut [(9, 24)]).is_err());
      assert!(ranges(64, &mut [(8, 24), (16, 24)]).is_err());
      assert!(ranges(usize::MAX, &mut [(usize::MAX - 1, 24)]).is_err());
   }
}
