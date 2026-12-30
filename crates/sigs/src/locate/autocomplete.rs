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
      Body,
      CodeMap,
      Func,
      Line,
      Native,
      Op,
      Reg,
      Step,
      flow::{
         self,
         Val,
      },
      newest_write,
   },
   locate::{
      arguments_on_stack,
      serde_shape,
      terms::gpr,
   },
   pick::Pick,
};

const STRING: usize = 3 * size_of::<u64>();
pub const BUILD_ARGS: usize = 14;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Autocomplete {
   pub build: usize,
   pub state: ShapeOfState,
   pub item:  ItemLayout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShapeOfState {
   pub none:      u32,
   pub opened_by: usize,
   pub query:     usize,
   pub items:     usize,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ItemLayout {
   pub bytes:    usize,
   pub name:     usize,
   pub insert:   usize,
   pub optional: Vec<usize>,
}

fn ranges(size: usize, fields: &mut [(usize, usize)]) -> Found<()> {
   fields.sort_unstable();
   let mut fields = fields.iter();
   let last = fields.try_fold(0, |free, &(at, len)| {
      let end = at.checked_add(len);
      let end = end.filter(|&end| free <= at && end <= size);
      end.ok_or_else(|| format!("{len} bytes at {at} have no room in {size} bytes"))
   });
   last.map(drop)
}

pub fn autocomplete(ix: &CodeMap<'_>) -> Found<Autocomplete> {
   let func = builder(ix)?;
   if arguments_on_stack(ix, &func).is_none_or(|args| args > BUILD_ARGS) {
      return Err("the autocomplete builder takes other arguments".to_owned());
   }
   let body = Body::given(ix, func.plain_steps(), &[(ix.isa.takes(0)?, 0)]);
   let (state_size, state) = returned_state(ix, &body)?;
   let empty = body.lines().filter_map(|line| {
      let (place, value) = line.op().compares()?;
      (place.size == 4 && line.on_stack(place) == Some(state)).then_some(value)
   });
   let none = empty.agreed("autocomplete state without a selection")?;
   let callees = func.calls().into_iter().settled().into_iter();
   let selection = callees
      .filter_map(|callee| Selection::read(ix, &ix.func(callee).ok()?))
      .agreed("autocomplete selection")?;
   let Selection {
      opened_by,
      query,
      items,
      item_size,
   } = selection;
   ranges(state_size, &mut [
      (0, 4),
      (opened_by, 4),
      (query, STRING),
      (items, STRING),
   ])?;
   let item = match mention(ix, item_size) {
      Ok(item) if changes_mention(ix, &body.steps, item.insert) => item,
      Ok(_) => return Err("no suggestion that mentions a user is rewritten".to_owned()),
      Err(serde) => {
         dropped(ix, &func, &body.steps, item_size).map_err(|drop| format!("{serde}; {drop}"))?
      },
   };
   let none = u32::try_from(none).map_err(|err| format!("empty state {none:#x}: {err}"))?;
   Ok(Autocomplete {
      build: func.start,
      state: ShapeOfState {
         none,
         opened_by,
         query,
         items,
      },
      item,
   })
}

fn returned_state(ix: &CodeMap<'_>, body: &Body) -> Found<(usize, isize)> {
   let spills = body.lines().filter_map(|line| {
      let (value, into) = line.op().store()?;
      let is_out = into.size == 8 && line.value(value).given() == Some(0);
      line.on_stack(into).filter(|_| is_out)
   });
   let spills = spills.collect::<BTreeSet<_>>();
   let copies = body.copies(ix).filter_map(|copy| {
      let goes_out = match copy.to {
         Val::Parked { slot, shift_by: 0 } => spills.contains(&slot),
         Val::Unknown => returned(ix, &body.steps, copy.at),
         _ => false,
      };
      match copy.from {
         Val::Stack(from) if goes_out => Some((copy.len, from)),
         _ => None,
      }
   });
   copies.agreed("autocomplete state copied out")
}

fn returned(ix: &CodeMap<'_>, steps: &[Step], copy: usize) -> bool {
   const EPILOGUE: usize = 20;
   let Some(first) = ix.isa.arg(0) else {
      return false;
   };
   let Some(out) = steps[..copy]
      .iter()
      .rev()
      .find(|step| step.writes & 1 << first != 0)
      .and_then(|step| {
         match step.op {
            Op::Move { dst, src } if dst == first => Some(src),
            _ => None,
         }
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

fn builder<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   const TRIGGERS: &[u8] = b"#:@";
   let knows_triggers = |func: &Func<'_>| {
      let steps = func.steps();
      let compared = steps.iter().filter_map(|step| {
         match step.op {
            Op::Cmp { value, .. } | Op::CmpMem { value, .. } => Some(value),
            _ => None,
         }
      });
      let compared = compared.collect::<BTreeSet<_>>();
      TRIGGERS
         .iter()
         .all(|&opened_by| compared.contains(&u64::from(opened_by)))
   };
   ix.source("autocomplete_query.rs")
      .filter(knows_triggers)
      .one("autocomplete builder")
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Selection {
   opened_by: usize,
   query:     usize,
   items:     usize,
   item_size: usize,
}

impl Selection {
   fn read(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Self> {
      const HEAD: usize = 48;
      let (state, chosen) = (ix.isa.arg(0)?, ix.isa.arg(1)?);
      let body = Body::given(ix, func.head(HEAD), &[(state, 0)]);
      let (mut opened_by, mut query, mut query_len) = (None, None, None);
      for line in body.lines().skip(1) {
         if opened_by.is_some() && query.is_none() && flow::calls(line.step) {
            let passed = line.reg(state).given().map(usize::try_from);
            query = match passed {
               Some(Ok(at)) => Some(at),
               _ => Some(string_with_len(&body, line, query_len?)?),
            };
            continue;
         }
         match line.step.native {
            Native::X86(Mnemonic::Cmp) if query.is_none() => {
               let insn = ix.x86(line.step)?;
               let with = insn.op1_register();
               let Some(place) = ix.changed(line.step) else {
                  continue;
               };
               let field = line.in_given(place).and_then(|at| usize::try_from(at).ok());
               if with.is_gpr32() && gpr(with) == Some(chosen) {
                  opened_by = field;
               } else if with.is_gpr64() && opened_by.is_some() {
                  query_len = field;
               }
            },
            Native::X86(Mnemonic::Imul) if query.is_some() => {
               let insn = ix.x86(line.step)?;
               let count = insn.op1_register();
               if insn.op_count() != 3 || !count.is_gpr64() {
                  continue;
               }
               let (len, 0) = line.reg(gpr(count)?).read_from_given()? else {
                  return None;
               };
               return Some(Self {
                  opened_by: opened_by?,
                  query:     query?,
                  items:     string_with_len(&body, line, usize::try_from(len).ok()?)?,
                  item_size: usize::try_from(insn.immediate(2)).ok()?,
               });
            },
            _ => {},
         }
      }
      None
   }
}

fn string_with_len(body: &Body, before: Line<'_>, len: usize) -> Option<usize> {
   let ptr = len.checked_sub(size_of::<u64>())?;
   let reads_ptr = |line: Line<'_>| {
      let from = line.op().load().map(|(_, from)| from);
      let at = from
         .filter(|from| from.size == 8)
         .and_then(|from| line.in_given(from));
      at.is_some_and(|at| usize::try_from(at) == Ok(ptr))
   };
   let mut lines = body.lines().take(before.at);
   lines
      .any(reads_ptr)
      .then(|| ptr.checked_sub(size_of::<u64>()))
      .flatten()
}

fn mention(ix: &CodeMap<'_>, size: usize) -> Found<ItemLayout> {
   const WORD: usize = size_of::<u64>();
   const PLAIN: [(&[u8], usize); 7] = [
      (b"id", 16),
      (b"name", STRING),
      (b"insert", STRING),
      (b"color", 8),
      (b"animated", 1),
      (b"bot", 1),
      (b"kind", 1),
   ];
   const OPTIONS: [&[u8]; 8] = [
      b"avatar",
      b"avatar_discriminator",
      b"discriminator",
      b"mention",
      b"secondary",
      b"section",
      b"static_route",
      b"surrogate",
   ];
   let item = serde_shape::serializer(ix, b"AutocompleteItem", &[b"name", b"insert"])?;
   let shows = |key: &[u8]| String::from_utf8_lossy(key).into_owned();
   let absent_when = |key: &[u8], disp: isize, size: u8, none: u64| {
      let writer = ix.func(item.writer(key)?)?;
      let body = Body::given(ix, writer.steps(), &[(ix.isa.takes(3)?, 0)]);
      let checks = |line: Line<'_>| {
         let compared = line.op().compares();
         compared.is_some_and(|(place, value)| {
            (place.size, value) == (size, none) && line.in_given(place) == Some(disp)
         })
      };
      if body.lines().any(checks) {
         return Ok(());
      }
      Err(format!("{} is not left out for {none:#x}", shows(key)))
   };
   let string = item.writer(b"name")?;
   if string != item.writer(b"insert")? || !serde_shape::writes_string(ix, string)? {
      return Err("name and insert are not both written as text".to_owned());
   }
   absent_when(b"secondary", 0, 8, u64::MAX)?;
   absent_when(b"id", 0, 4, 1)?;
   absent_when(b"color", 0, 4, 1)?;
   absent_when(b"bot", 0, 1, 2)?;
   let kinds = ix.func(item.writer(b"kind")?)?.calls().into_iter();
   let mut kinds = kinds.filter_map(|callee| ix.func(callee).ok());
   if !kinds.any(|kind| serde_shape::variant(ix, kind, b"user") == Ok(0)) {
      return Err("a user is not the first kind of suggestion".to_owned());
   }

   let mut fields = Vec::new();
   for (key, len) in PLAIN {
      fields.push((item.offset(key)?, len));
   }
   let [(id, _), (name, _), (insert, _), ..] = fields[..] else {
      return Err("the suggestion has no text".to_owned());
   };
   let option = item.writer(b"secondary")?;
   let mut optional = Vec::new();
   for key in OPTIONS {
      if item.writer(key)? != option {
         return Err(format!("{} is not written as optional text", shows(key)));
      }
      optional.push(item.offset(key)?);
   }
   fields.extend(optional.iter().map(|&at| (at, STRING)));
   if let Ok(server) = item.offset(b"server_avatar") {
      absent_when(b"server_avatar", 8, 8, u64::MAX)?;
      fields.push((server, SERVER_AVATAR));
      optional.push(server + WORD);
   }

   let body = item.func.body();
   let mut calls = body.lines().filter(|line| flow::calls(line.step));
   let begins = calls.next().ok_or("the suggestion is never written")?;
   if id != 0 || begins.arg(3) != Val::Imm(fields.len() as u64) {
      return Err(format!("the suggestion has other fields than {fields:?}"));
   }
   ranges(size, &mut fields)?;
   let gaps = fields
      .windows(2)
      .any(|pair| pair[0].0 + pair[0].1 != pair[1].0);
   let end = fields.last().map_or(0, |&(at, len)| at + len);
   if gaps || !size.is_multiple_of(WORD) || size - end >= WORD {
      return Err(format!("{fields:?} leave room in {size} bytes"));
   }
   Ok(ItemLayout {
      bytes: size,
      name,
      insert,
      optional,
   })
}

const VOLATILE: [Register; 7] = {
   use Register::{
      R8,
      R9,
      R10,
      R11,
      RAX,
      RCX,
      RDX,
   };
   [RAX, RCX, RDX, R8, R9, R10, R11]
};
const SERVER_AVATAR: usize = 32;
const MAX_DROP: usize = 0x400;

fn code_of(ix: &CodeMap<'_>, start: usize, max: usize) -> Option<Vec<Instruction>> {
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

fn first_arg(ix: &CodeMap<'_>) -> Option<Register> {
   let first = ix.isa.arg(0)?;
   Register::values().find(|&reg| reg.is_gpr64() && gpr(reg) == Some(first))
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

fn passed(ix: &CodeMap<'_>, start: usize, arg: Register) -> Option<Vec<Passed>> {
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

fn option_drop(ix: &CodeMap<'_>, start: usize, arg: Register) -> Option<usize> {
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

fn nested_drop(ix: &CodeMap<'_>, start: usize, arg: Register) -> Option<usize> {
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

fn item_layout(ix: &CodeMap<'_>, drop: usize, arg: Register, size: usize) -> Option<Dropped> {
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
      let follows = strings
         .iter()
         .chain(&options)
         .any(|&known| known + STRING == at);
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

fn drops_item(ix: &CodeMap<'_>, build: &Func<'_>, arg: Register, size: usize) -> Found<Dropped> {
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

fn dropped(ix: &CodeMap<'_>, build: &Func<'_>, steps: &[Step], size: usize) -> Found<ItemLayout> {
   let arg = first_arg(ix).ok_or("the first argument isn't in a register")?;
   let layout = drops_item(ix, build, arg, size)?;
   let strings = || layout.strings.iter().copied();
   let insert = strings()
      .filter(|&at| changes_mention(ix, steps, at))
      .single("mention insert Strings")?;
   let name = strings()
      .find(|&at| at != insert)
      .ok_or("no autocomplete label String")?;
   let mut optional = layout.options;
   optional.extend(layout.nested.map(|at| at + size_of::<u64>()));
   Ok(ItemLayout {
      bytes: size,
      name,
      insert,
      optional,
   })
}

fn changes_mention(ix: &CodeMap<'_>, steps: &[Step], insert: usize) -> bool {
   const ARM: usize = 36;
   const REACH: usize = 5;
   let Some(first) = ix.isa.arg(0) else {
      return false;
   };
   let passes = |(at, step): (usize, &Step), arm: &[Step]| {
      let reg = where_it_inserts(ix, step, insert)?;
      let next = &arm[at + 1..];
      let call = next.iter().take(REACH).position(flow::calls)?;
      let moves = Op::Move {
         dst: first,
         src: reg,
      };
      let write = newest_write(&next[..call], first);
      let passed = write.map_or(reg == first, |write| next[write].op == moves);
      passed.then_some(())
   };
   (0..steps.len()).any(|branch| {
      let arm = arm_of_tag(ix, steps, branch);
      let start = arm.and_then(|arm| steps.iter().position(|step| step.at == arm));
      start.is_some_and(|start| {
         let arm = &steps[start..];
         let mut lines = arm.iter().take(ARM).enumerate();
         lines.any(|line| passes(line, arm).is_some())
      })
   })
}

fn arm_of_tag(ix: &CodeMap<'_>, steps: &[Step], branch: usize) -> Option<usize> {
   const WINDOW: usize = 4;
   let Op::Fork(arm) = steps[branch].op else {
      return None;
   };
   if !matches!(steps[branch].native, Native::X86(Mnemonic::Je)) {
      return None;
   }
   let reads = |before: &[Step], tag: Reg| {
      before.last().is_some_and(|step| {
         matches!(
            step.op,
            Op::Load { reg, disp: 0, size: 8, .. } | Op::LoadAt { reg, disp: 0, size: 8, .. }
               if reg == tag
         )
      })
   };
   let subtracts = |insn: &Instruction, by: u64| {
      insn.op1_kind() == OpKind::Immediate8to64 && insn.immediate(1) == by
   };
   let (last, before) = steps[..branch].split_last()?;
   let insn = ix.x86(last)?;
   let result = gpr(insn.op0_register())?;
   let is_tag = match insn.mnemonic() {
      Mnemonic::Adc => {
         let (compare, before) = before.split_last()?;
         let carries = Op::Cmp {
            reg:   result,
            value: 1,
         };
         subtracts(&insn, u64::MAX) && compare.op == carries && reads(before, result)
      },
      Mnemonic::Test if insn.op0_register() == insn.op1_register() => {
         let from = before.len().saturating_sub(WINDOW);
         let decoded = |at: usize| Some((at, ix.x86(&before[at])?));
         let mut folds = (from..before.len()).rev().filter_map(decoded);
         let (fold, _) = folds.find(|(_, insn)| {
            let selects = matches!(insn.mnemonic(), Mnemonic::Cmovae | Mnemonic::Cmovb);
            selects && gpr(insn.op0_register()) == Some(result)
         })?;
         let mut before_fold = (from..fold).filter_map(decoded);
         before_fold.any(|(at, insn)| {
            let tag = gpr(insn.op0_register());
            insn.mnemonic() == Mnemonic::Sub
               && subtracts(&insn, 1)
               && tag.is_some_and(|tag| reads(&before[..at], tag))
         })
      },
      _ => false,
   };
   is_tag.then_some(arm)
}

fn where_it_inserts(ix: &CodeMap<'_>, step: &Step, insert: usize) -> Option<Reg> {
   match (step.op, step.native) {
      (Op::Offset { reg, base, disp }, _) => {
         (reg == base && usize::try_from(disp) == Ok(insert)).then_some(reg)
      },
      (_, Native::X86(Mnemonic::Lea)) => {
         let lea = ix.x86(step)?;
         let is_field = lea.memory_index() != Register::None
            && usize::try_from(lea.memory_displacement64()) == Ok(insert);
         gpr(lea.op0_register()).filter(|_| is_field)
      },
      _ => None,
   }
}

#[cfg(test)]
mod tests {
   use super::ranges;

   #[test]
   fn fields_need_their_own_room() {
      let fits = |size: usize, mut fields: Vec<(usize, usize)>| ranges(size, &mut fields).is_ok();
      assert!(fits(32, vec![(8, 24), (0, 4)]));
      for (size, fields) in [
         (3, vec![(0, 4)]),
         (32, vec![(9, 24)]),
         (64, vec![(8, 24), (16, 24)]),
         (usize::MAX, vec![(usize::MAX - 1, 24)]),
      ] {
         assert!(!fits(size, fields.clone()), "{fields:?} in {size}");
      }
   }
}
