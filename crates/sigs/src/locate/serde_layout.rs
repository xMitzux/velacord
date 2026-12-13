use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         Regs,
         Val,
      },
   },
   locate,
};

#[derive(Clone, Copy)]
struct Abi {
   isa:     Isa,
   root:    Reg,
   key:     Reg,
   key_len: Reg,
   value:   Reg,
}

impl Abi {
   const fn of(isa: Isa) -> Option<Self> {
      let (Some(root), Some(key), Some(key_len), Some(value)) =
         (isa.slot_arg(0), isa.arg(1), isa.arg(2), isa.arg(3))
      else {
         return None;
      };
      Some(Self {
         isa,
         root,
         key,
         key_len,
         value,
      })
   }
}

fn abi(ix: &Index<'_>) -> Found<Abi> {
   Abi::of(ix.isa).ok_or_else(|| format!("no serde ABI for {:?}", ix.isa))
}

pub fn serializers<'a>(ix: &'a Index<'a>, name: &[u8], fields: &[&[u8]]) -> Found<Vec<Func<'a>>> {
   let abi = abi(ix)?;
   let mut funcs = ix
      .text(name)
      .into_iter()
      .flat_map(|hit| ix.loaders(hit..hit + 1))
      .filter(|func| {
         let steps = func.steps();
         names(&steps, abi, |at, len| ix.image.read(at, len) == Some(name))
            && fields.iter().all(|field| offset(ix, &steps, field).is_ok())
      })
      .collect::<Vec<_>>();
   funcs.sort_unstable_by_key(|f| f.start);
   funcs.dedup_by_key(|f| f.start);
   Ok(funcs)
}

pub fn struct_serializer<'a>(ix: &'a Index<'a>, name: &[u8], fields: &[&[u8]]) -> Found<Func<'a>> {
   let mut funcs = ix
      .text(name)
      .into_iter()
      .flat_map(|hit| ix.flat_loaders(hit..hit + 1))
      .filter(|func| {
         let steps = func.flat_steps();
         fields.iter().all(|field| offset(ix, &steps, field).is_ok())
      })
      .collect::<Vec<_>>();
   funcs.sort_unstable_by_key(|f| f.start);
   funcs.dedup_by_key(|f| f.start);
   match funcs[..] {
      [one] => Ok(one),
      ref many => {
         Err(format!(
            "{} {} serializers",
            many.len(),
            String::from_utf8_lossy(name)
         ))
      },
   }
}

pub fn serializer<'a>(ix: &'a Index<'a>, name: &[u8], fields: &[&[u8]]) -> Found<Func<'a>> {
   match serializers(ix, name, fields)?[..] {
      [one] => Ok(one),
      ref many => {
         Err(format!(
            "{} {} serializers",
            many.len(),
            String::from_utf8_lossy(name)
         ))
      },
   }
}

pub fn offset(ix: &Index<'_>, steps: &[Step], name: &[u8]) -> Found<usize> {
   let abi = abi(ix)?;
   offset_in(ix, steps, abi, |at, len| {
      ix.image.read(at, len) == Some(name)
   })
   .ok_or_else(|| format!("field {} was not serialized", String::from_utf8_lossy(name)))
}

pub fn field_serializer(ix: &Index<'_>, steps: &[Step], name: &[u8]) -> Found<usize> {
   let abi = abi(ix)?;
   keyed_calls(steps, abi, |at, len| ix.image.read(at, len) == Some(name))
      .next()
      .map(|(call, _)| call)
      .ok_or_else(|| format!("no serializer call for {}", String::from_utf8_lossy(name)))
}

pub fn variant(ix: &Index<'_>, func: Func<'_>, name: &[u8]) -> Found<u64> {
   let abi = abi(ix)?;
   if ix.isa == (Isa::X86_64 { win64: false }) {
      return sysv_variant(ix, func, name);
   }
   variant_in(&func.steps(), abi, |at, len| {
      ix.image.read(at, len) == Some(name)
   })
   .ok_or_else(|| {
      format!(
         "no discriminant for variant {}",
         String::from_utf8_lossy(name)
      )
   })
}

fn sysv_variant(ix: &Index<'_>, func: Func<'_>, name: &[u8]) -> Found<u64> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      FlowControl,
      Mnemonic,
      OpKind,
      Register,
   };

   let bytes = ix
      .image
      .read(func.start, func.size())
      .ok_or("unit-variant serializer is unreadable")?;
   let code = Decoder::with_ip(64, bytes, func.start as u64, DecoderOptions::NONE)
      .into_iter()
      .collect::<Vec<_>>();
   let follow = |mut at: usize| -> Option<u64> {
      let mut regs = std::collections::HashMap::new();
      let mut stack = Vec::new();
      for _ in 0..64 {
         let insn = code.get(at)?;
         match insn.flow_control() {
            FlowControl::Call | FlowControl::IndirectCall => {
               let len = u64::try_from(name.len()).ok()?;
               return (regs.get(&Register::R9) == Some(&len))
                  .then(|| regs.get(&Register::RCX).copied())
                  .flatten();
            },
            FlowControl::UnconditionalBranch => {
               let target = insn.near_branch_target();
               at = code.iter().position(|i| i.ip() == target)?;
               continue;
            },
            FlowControl::Next => {},
            _ => return None,
         }
         let reg = insn.op0_register().full_register();
         let imm = !matches!(insn.op1_kind(), OpKind::Register | OpKind::Memory);
         match insn.mnemonic() {
            Mnemonic::Push => {
               stack.push(
                  (insn.op0_kind() != OpKind::Register && insn.op0_kind() != OpKind::Memory)
                     .then(|| insn.immediate(0)),
               );
            },
            Mnemonic::Pop => {
               match stack.pop().flatten() {
                  Some(value) => regs.insert(reg, value),
                  None => regs.remove(&reg),
               };
            },
            Mnemonic::Mov if insn.op0_kind() == OpKind::Register && imm => {
               regs.insert(reg, insn.immediate(1));
            },
            Mnemonic::Xor
               if insn.op0_kind() == OpKind::Register
                  && insn.op1_kind() == OpKind::Register
                  && insn.op0_register() == insn.op1_register() =>
            {
               regs.insert(reg, 0);
            },
            _ if insn.op0_kind() == OpKind::Register => {
               regs.remove(&reg);
            },
            _ => {},
         }
         at += 1;
      }
      None
   };
   let mut found = code
      .iter()
      .enumerate()
      .filter(|(_, insn)| {
         insn.mnemonic() == Mnemonic::Lea
            && insn.op0_register() == Register::R8
            && insn.is_ip_rel_memory_operand()
            && usize::try_from(insn.ip_rel_memory_address())
               .is_ok_and(|at| ix.image.read(at, name.len()) == Some(name))
      })
      .filter_map(|(at, _)| follow(at))
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   crate::one(
      &format!(
         "discriminants for variant {}",
         String::from_utf8_lossy(name)
      ),
      &found,
   )
}

pub fn serializes_string(ix: &Index<'_>, func: usize) -> Found<bool> {
   let abi = abi(ix)?;
   let steps = ix
      .function(func)
      .ok_or("String serializer is not a function")?
      .steps();
   Ok(steps.windows(2).any(|pair| {
      matches!((pair[0].op, pair[1].op),
         (Op::Load { reg: ptr, base, offset: 8, size: 8 },
          Op::Load { reg: len, base: other, offset: 16, size: 8 })
         if base == other && ptr == abi.key && len == abi.key_len)
   }))
}

fn keyed_calls<'s>(
   steps: &'s [Step],
   abi: Abi,
   is_name: impl Fn(usize, usize) -> bool + 's,
) -> impl Iterator<Item = (usize, &'s [Step])> + 's {
   let mut from = 0;
   steps.iter().enumerate().filter_map(move |(at, step)| {
      let Op::Call(callee) = step.op else {
         return None;
      };
      let window = &steps[from..at];
      from = at + 1;
      named(window, abi, &is_name).then_some((callee, &steps[..at]))
   })
}

fn named(window: &[Step], abi: Abi, is_name: impl Fn(usize, usize) -> bool) -> bool {
   let target = window.iter().rev().find_map(|s| {
      match s.op {
         Op::Addr { reg, target } if reg == abi.key => Some(target),
         _ => None,
      }
   });
   let mut len_reg = abi.key_len;
   let len = window.iter().rev().find_map(|s| {
      match s.op {
         Op::Imm { reg, value } if reg == len_reg => Some(usize::try_from(value).ok()),
         Op::Move { dst, src } if dst == len_reg => {
            len_reg = src;
            None
         },
         _ => None,
      }
   });
   let len = len.flatten();
   matches!((target, len), (Some(target), Some(len)) if is_name(target, len))
}

fn names(steps: &[Step], abi: Abi, is_name: impl Fn(usize, usize) -> bool) -> bool {
   keyed_calls(steps, abi, is_name).next().is_some()
}

fn offset_in(
   ix: &Index<'_>,
   steps: &[Step],
   abi: Abi,
   is_name: impl Fn(usize, usize) -> bool,
) -> Option<usize> {
   let (_, before) = keyed_calls(steps, abi, is_name).next()?;
   let seeded = locate::seeded_steps(ix, steps[..=before.len()].to_vec(), &[(abi.root, 0)]);
   let regs = locate::regs_of(ix, &seeded);
   let value = match regs.last()?[usize::from(abi.value)] {
      Val::Spilled { slot, bias } => {
         match spilled(&seeded, &regs, slot)? {
            Val::Stack(at) => Val::Stack(at + bias),
            _ => return None,
         }
      },
      value => value,
   };
   usize::try_from(locate::arg_offset(value)?).ok()
}

fn spilled(steps: &[Step], regs: &[Regs], slot: isize) -> Option<Val> {
   let mut found = None;
   for (step, before) in steps.iter().zip(regs) {
      let stored = |base: Reg, offset: isize, values: &[Reg]| {
         let Val::Stack(at) = before[usize::from(base)] else {
            return None;
         };
         values
            .iter()
            .zip((0..).map(|word: isize| at + offset + word * 8))
            .find(|&(_, to)| to == slot)
            .map(|(&reg, _)| before[usize::from(reg)])
      };
      let value = match step.op {
         Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 8,
         } => stored(base, offset, &[reg]),
         Op::StorePair {
            values,
            base,
            offset,
            size: 8,
         } => stored(base, offset, &values),
         _ => None,
      };
      if value.is_some() {
         found = value;
      }
   }
   found
}

fn variant_in(steps: &[Step], abi: Abi, is_name: impl Fn(usize, usize) -> bool) -> Option<u64> {
   let (ptr, len) = (abi.isa.arg(4), abi.isa.arg(5));
   let sp = abi.isa.sp();
   let (mut from, mut call_from) = (0, 0);
   for (at, step) in steps.iter().enumerate() {
      let jump = matches!(step.op, Op::Jump(_));
      if !jump && !matches!(step.op, Op::Call(_)) {
         continue;
      }
      let window = &steps[from..at];
      let targets = window.iter().filter_map(|s| {
         match s.op {
            Op::Addr { reg, target } if Some(reg) == ptr || ptr.is_none() => Some(target),
            _ => None,
         }
      });
      let lens = window
         .iter()
         .filter_map(|s| {
            match s.op {
               Op::Imm { reg, value } if Some(reg) == len => Some(value),
               Op::Store {
                  value: Value::Imm(value),
                  base,
                  ..
               } if base == sp && len.is_none() => Some(value),
               _ => None,
            }
         })
         .collect::<Vec<_>>();
      let exact = targets.into_iter().any(|target| {
         lens
            .iter()
            .any(|&n| usize::try_from(n).is_ok_and(|n| is_name(target, n)))
      });
      let value = |window: &[Step]| {
         window.iter().rev().find_map(|s| {
            match s.op {
               Op::Imm { reg, value } if reg == abi.value => Some(value),
               _ => None,
            }
         })
      };
      match (exact, jump) {
         (true, true) if value(window).is_none() => {},
         (true, _) => return value(window).or_else(|| value(&steps[call_from..at])),
         (false, true) => from = at + 1,
         (false, false) => (from, call_from) = (at + 1, at + 1),
      }
   }
   None
}
