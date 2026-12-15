use std::{
   cmp::Reverse,
   ops::Range,
};

use phoenix_hook::arm64::{
   self,
   Insn,
};

use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      Value,
      flow,
   },
};

const FIELD: Range<isize> = 0x100..0x2000;

const ID: Range<isize> = 0x100..0x800;

const ARG_REACH: usize = 32;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct MessageRow {
   pub func:       usize,
   pub id:         usize,
   pub rc:         usize,
   pub value:      usize,
   pub message_id: usize,
   pub any_element: bool,
   pub redraw:      Option<super::gpui::RenderArgs>,
}

pub fn message_row(ix: &Index<'_>) -> Found<MessageRow> {
   const NEEDLE: &[u8] = b"\x10message-content-";
   let templates = ix.text(NEEDLE);
   let helpers = ix.literal(NEEDLE);
   if helpers.len() < 2 {
      return Err(format!("{} message-content helpers", helpers.len()));
   }
   let common = helpers
      .iter()
      .map(Func::callers)
      .reduce(|common, parents| common.and(&parents))
      .ok_or("no message-content helper")?;

   let (mut row, mut message, mut inlined) = (None, None, None);
   for helper in helpers.iter() {
      let steps = helper.flat_steps();
      let Some(id) = formatted(ix, &steps, &templates) else {
         continue;
      };
      match (rc_deref(ix, &steps), row) {
         (Some(path), None) => {
            row = Some((id, path));
            inlined = Some(*helper);
         },
         (Some(_), Some(_)) => return Err("two helpers take the row".to_owned()),
         (None, _) if message.is_some_and(|known| known != id) => {
            return Err("the message helpers format different fields".to_owned());
         },
         (None, _) => message = Some(id),
      }
   }
   let (id, (rc, value)) = row.ok_or("no message-content helper takes the row")?;
   let render = ix
      .literal(b"chat-visit-")
      .one("MessageRow::render")
      .or_else(|err| common.one("MessageRow::render").map_err(|_| err));
   let (func, any_element, redraw) = match render {
      Ok(func) => (func.start, true, super::gpui::render_args(ix, &func)),
      Err(err) => {
         let helper = inlined
            .filter(|helper| helper.callers().is_empty() && takes_row(ix, helper, rc))
            .ok_or(err)?;
         (helper.start, false, None)
      },
   };
   Ok(MessageRow {
      func,
      id,
      rc,
      value,
      message_id: message.ok_or("no message-content helper takes the message")?,
      any_element,
      redraw,
   })
}

fn takes_row(ix: &Index<'_>, render: &Func<'_>, rc: usize) -> bool {
   const HEAD: usize = 64;
   let (Some(row), Ok(rc)) = (ix.isa.slot_arg(0), isize::try_from(rc)) else {
      return false;
   };
   render.flat_steps().iter().take(HEAD).any(|step| {
      matches!(step.op, Op::Load { base, offset, size: 8, .. } if base == row && offset == rc)
   })
}

pub(crate) fn frame(ix: &Index<'_>, steps: &[Step]) -> Vec<Reg> {
   const PROLOGUE: usize = 16;
   let sp = ix.isa.sp();
   let mut regs = vec![sp];
   regs.extend(steps.iter().take(PROLOGUE).filter_map(|step| {
      match step.op {
         Op::Offset { reg, base, .. }
         | Op::Move {
            dst: reg,
            src: base,
         } if base == sp => Some(reg),
         _ => None,
      }
   }));
   regs
}

fn formatted(ix: &Index<'_>, steps: &[Step], templates: &[usize]) -> Option<usize> {
   let frame = frame(ix, steps);
   steps
      .iter()
      .enumerate()
      .filter(|(_, step)| matches!(step.op, Op::Addr { target, .. } if templates.contains(&target)))
      .find_map(|(at, _)| {
         steps[at.saturating_sub(ARG_REACH)..at]
            .iter()
            .rev()
            .find_map(|step| {
               match step.op {
                  Op::Offset { base, offset, .. }
                     if !frame.contains(&base) && FIELD.contains(&offset) =>
                  {
                     usize::try_from(offset).ok()
                  },
                  _ => None,
               }
            })
      })
}

fn rc_deref(ix: &Index<'_>, steps: &[Step]) -> Option<(usize, usize)> {
   const HEAD: usize = 64;
   const NEXT: usize = 12;
   let frame = frame(ix, steps);
   let head = &steps[..steps.len().min(HEAD)];
   head.iter().enumerate().find_map(|(at, step)| {
      let Op::Load {
         reg,
         base,
         offset: rc,
         size: 8,
      } = step.op
      else {
         return None;
      };
      if frame.contains(&base) || !FIELD.contains(&rc) {
         return None;
      }
      let chased = head[..at]
         .iter()
         .rev()
         .find(|prev| prev.writes & (1 << base) != 0)
         .is_some_and(|prev| matches!(prev.op, Op::Load { .. }));
      if chased {
         return None;
      }
      let mut value = None;
      for next in &head[at + 1..head.len().min(at + 1 + NEXT)] {
         match next.op {
            Op::Offset { base, offset, .. } if base == reg && (1..0x40).contains(&offset) => {
               value = Some(offset);
               break;
            },
            Op::Call(_) | Op::Jump(_) | Op::Ret => break,
            _ if next.writes & (1 << reg) != 0 => break,
            _ => {},
         }
      }
      let value = value?;
      Some((usize::try_from(rc).ok()?, usize::try_from(value).ok()?))
   })
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MessageBody {
   pub func:       usize,
   pub message_id: usize,
   pub row_colors: usize,
}

pub fn message_body(ix: &Index<'_>, render_row: usize) -> Found<MessageBody> {
   const HEAD: usize = 0x60;
   const BLOCK: usize = 0x100;
   const COLORS: Range<u64> = 0x80..0x400;
   const EDITED: &[u8] = b"\x0fmessage-edited-";
   let (message, config) = (
      ix.isa.arg(0).ok_or("no first argument register")?,
      ix.isa.arg(1).ok_or("no second argument register")?,
   );
   let called = |func: &Func<'_>| {
      func
         .callers()
         .iter()
         .any(|caller| caller.start == render_row)
   };
   let loaders = ix.literal(EDITED);
   let func = if loaders.iter().any(called) {
      loaders.filter(called).one("message body builder")?
   } else {
      let starts = loaders.iter().map(|func| func.start).collect::<Vec<_>>();
      loaders
         .filter(|func| {
            let callers = func.callers();
            callers
               .iter()
               .chain(callers.callers().iter())
               .all(|caller| caller.start == func.start || !starts.contains(&caller.start))
         })
         .one("message body builder")?
   };
   let flat = func.flat_steps();
   let head = &flat[..flat.len().min(HEAD)];

   let loads = |steps: &[Step], message: Reg| {
      let mut loads = Vec::new();
      flow::follow(
         ix.isa,
         &without_restores(ix.isa, steps),
         message,
         |step, holds| {
            if let Op::Load {
               base,
               offset,
               size: 8,
               ..
            } = step.op
               && holds(base)
               && ID.contains(&offset)
            {
               loads.push(offset);
            }
         },
      );
      loads
   };
   let block = &flat[..flat.len().min(BLOCK)];
   let edited = edited_id(ix, &flat, &ix.text(EDITED));
   let mut entry = func.start;
   let mut config = (0, config);
   let mut message_id = match edited {
      Some(id) => {
         loads(block, message)
            .into_iter()
            .find(|&offset| offset == id)
      },
      None => loads(head, message).first().copied(),
   };
   if message_id.is_none()
      && let Some(id) = edited
      && let Some(captured) = captured_args(ix, &func, block)
   {
      let [(at, message), passed] = captured.args;
      message_id = loads(&block[at..], message)
         .into_iter()
         .find(|&offset| offset == id);
      entry = captured.outer;
      config = passed;
   }
   let message_id = message_id
      .and_then(|id| usize::try_from(id).ok())
      .ok_or("message body id load not found")?;

   let mut row_colors = None;
   let mut stepped = [0_isize; 32];
   flow::follow(
      ix.isa,
      &without_restores(ix.isa, &block[config.0..]),
      config.1,
      |step, holds| {
         if let Op::Offset { base, offset, .. } = step.op
            && row_colors.is_none()
            && holds(base)
         {
            row_colors = u64::try_from(offset + stepped[usize::from(base)])
               .ok()
               .filter(|offset| COLORS.contains(offset))
               .and_then(|offset| usize::try_from(offset).ok());
         }
         for (reg, by) in stepped.iter_mut().enumerate() {
            if step.writes & 1 << reg != 0 {
               *by = 0;
            }
         }
         if let Some((base, by)) = step.writeback
            && holds(base)
         {
            stepped[usize::from(base)] += by;
         }
      },
   );
   Ok(MessageBody {
      func: entry,
      message_id,
      row_colors: row_colors.ok_or("message body colors not found")?,
   })
}

struct Captured {
   outer: usize,
   args:  [(usize, Reg); 2],
}

fn captured_args(ix: &Index<'_>, inner: &Func<'_>, steps: &[Step]) -> Option<Captured> {
   const OUTER_MAX: usize = 0x80;
   let callers = inner.flat_callers();
   let &[outer] = &callers.iter().copied().collect::<Vec<_>>()[..] else {
      return None;
   };
   if outer.size() > OUTER_MAX {
      return None;
   }
   let (first, second) = (ix.isa.arg(0)?, ix.isa.arg(1)?);
   let code = outer.flat_steps();
   let regs = super::regs_of(ix, &code);
   let call = code
      .iter()
      .position(|step| step.op == Op::Call(inner.start))?;
   let parked = |reg: Reg| {
      code[..call]
         .iter()
         .zip(&regs)
         .enumerate()
         .find_map(|(at, (step, regs))| {
            let Op::Store {
               value: Value::Reg(value),
               base,
               offset,
               size: 8,
            } = step.op
            else {
               return None;
            };
            let untouched = code[..at].iter().all(|step| step.writes & 1 << reg == 0);
            match regs[usize::from(base)] {
               flow::Val::Stack(slot) if value == reg && untouched => Some(slot + offset),
               _ => None,
            }
         })
   };
   let (message, config) = (parked(first)?, parked(second)?);
   let slot = message.min(config);
   let env = (0..4)
      .filter_map(|index| ix.isa.arg(index))
      .find(|&arg| matches!(regs[call][usize::from(arg)], flow::Val::Stack(at) if at == slot))?;
   let mut found = [None; 2];
   let mut index = 0;
   flow::follow(ix.isa, steps, env, |step, holds| {
      index += 1;
      if let Op::Load {
         reg,
         base,
         offset,
         size: 8,
      } = step.op
         && holds(base)
      {
         for (field, found) in [message, config].into_iter().zip(&mut found) {
            if found.is_none() && offset == field - slot {
               *found = Some((index, reg));
            }
         }
      }
   });
   let [Some(message), Some(config)] = found else {
      return None;
   };
   Some(Captured {
      outer: outer.start,
      args:  [message, config],
   })
}

fn edited_id(ix: &Index<'_>, steps: &[Step], templates: &[usize]) -> Option<isize> {
   const REACH: usize = 12;
   let frame = frame(ix, steps);
   steps
      .iter()
      .enumerate()
      .filter(|(_, step)| matches!(step.op, Op::Addr { target, .. } if templates.contains(&target)))
      .find_map(|(at, _)| {
         steps[at.saturating_sub(REACH)..at]
            .iter()
            .rev()
            .find_map(|step| {
               match step.op {
                  Op::Offset { base, offset, .. } if !frame.contains(&base) => Some(offset),
                  Op::Imm { value, .. } => isize::try_from(value).ok(),
                  _ => None,
               }
               .filter(|offset| ID.contains(offset))
            })
      })
}

fn without_restores(isa: Isa, steps: &[Step]) -> Vec<Step> {
   const PROLOGUE: usize = 16;
   let sp = isa.sp();
   let mut saves = Vec::<(Reg, isize)>::new();
   for step in steps.iter().take(PROLOGUE) {
      match step.op {
         Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 8,
         } if base == sp => saves.push((reg, offset)),
         Op::StorePair {
            values: [first, second],
            base,
            offset,
            size: 8,
         } if base == sp => saves.extend([(first, offset), (second, offset + 8)]),
         _ => {},
      }
   }
   let restores = |step: &Step| {
      if matches!(step.writeback, Some((base, 8)) if base == sp) && matches!(step.op, Op::Other) {
         return true;
      }
      match step.op {
         Op::Load {
            reg,
            base,
            offset,
            size: 8,
         } => base == sp && saves.contains(&(reg, offset)),
         Op::LoadPair {
            regs: [first, second],
            base,
            offset,
            size: 8,
         } => {
            base == sp && saves.contains(&(first, offset)) && saves.contains(&(second, offset + 8))
         },
         _ => false,
      }
   };
   steps
      .iter()
      .filter(|step| !restores(step))
      .copied()
      .collect()
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct MessageJson {
   pub to_value:   usize,
   pub drop_value: usize,
}

pub fn message_json(ix: &Index<'_>) -> Found<MessageJson> {
   let keys = [ix.isa.arg(1), ix.isa.arg(2)];
   let shaped = ix
      .literal(b"mention_everyone")
      .iter()
      .filter_map(|func| {
         let strings = func
            .flat_steps()
            .windows(2)
            .filter_map(|pair| {
               match (pair[0].op, pair[1].op) {
                  (Op::Addr { reg, .. }, Op::Addr { reg: next, .. }) if next == reg => None,
                  (Op::Addr { reg, target }, _) if keys.contains(&Some(reg)) => {
                     ix.image.read(target, 16)
                  },
                  _ => None,
               }
            })
            .collect::<Vec<&[u8]>>();
         message_shape(&strings).map(|kind| (*func, kind))
      })
      .collect::<Vec<_>>();
   let to_value = crate::one("Message to_value", &without_kind_first(shaped))?;
   Ok(MessageJson {
      to_value:   entry(ix, &to_value)?,
      drop_value: value_drop(ix, &to_value)?,
   })
}

fn message_shape(strings: &[&[u8]]) -> Option<bool> {
   let [first, id, channel, guild, ..] = strings else {
      return None;
   };
   (first.starts_with(b"Message")
      && id.starts_with(b"id")
      && channel.starts_with(b"channel_id")
      && guild.starts_with(b"guild_id")
      && strings.iter().any(|s| s.starts_with(b"type")))
   .then(|| strings.iter().any(|s| s.starts_with(b"kind")))
}

fn without_kind_first<T: Copy>(shaped: Vec<(T, bool)>) -> Vec<T> {
   let plain = shaped
      .iter()
      .filter(|&&(_, kind)| !kind)
      .map(|&(func, _)| func)
      .collect::<Vec<T>>();
   if plain.is_empty() {
      shaped.into_iter().map(|(func, _)| func).collect()
   } else {
      plain
   }
}

fn entry(ix: &Index<'_>, serialize: &Func<'_>) -> Found<usize> {
   const WRAPPER: usize = 0x20;
   let (Some(first), Some(second), Some(flag)) = (ix.isa.arg(0), ix.isa.arg(1), ix.isa.arg(2))
   else {
      return Err("no argument registers".to_owned());
   };
   let wrappers = serialize
      .callers()
      .filter(|func| {
         let steps = func.steps();
         let Some((last, body)) = steps.split_last() else {
            return false;
         };
         let writes = body.iter().fold(0_u32, |mask, step| mask | step.writes);
         func.size() <= WRAPPER
            && last.op == Op::Jump(serialize.start)
            && !body.iter().any(flow::calls)
            && writes & 1 << flag != 0
            && writes & (1 << first | 1 << second) == 0
      })
      .iter()
      .map(|func| func.start)
      .collect::<Vec<_>>();
   match wrappers.as_slice() {
      [] => Ok(serialize.start),
      [wrapper] => Ok(*wrapper),
      _ => {
         Err(format!(
            "the Message serializer has {} flag wrappers",
            wrappers.len()
         ))
      },
   }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct MessageWriter {
   pub serialize:  usize,
   pub dealloc:    usize,
   pub message_id: usize,
}

pub fn message_writer(ix: &Index<'_>) -> Found<MessageWriter> {
   if matches!(ix.isa, Isa::X86_64 { .. }) {
      return x86_writer(ix);
   }
   let mut loaders = ix
      .text(b"mention_everyone")
      .into_iter()
      .flat_map(|hit| ix.flat_loaders(hit..hit + 1))
      .collect::<Vec<_>>();
   loaders.sort_unstable_by_key(|func| func.start);
   loaders.dedup_by_key(|func| func.start);
   let found = loaders
      .iter()
      .filter_map(|func| serializer(ix, func))
      .collect::<Vec<_>>();
   let &[(serialize, message_id)] = found.as_slice() else {
      return Err(format!("{} Message serializers", found.len()));
   };
   Ok(MessageWriter {
      serialize: entry(ix, &ix.func(serialize)?)?,
      dealloc: dealloc(ix).or_else(|err| {
         let gpui = super::gpui::gpui(ix).map_err(|_| err)?;
         super::http::host_allocator(ix, gpui.alloc_or_oom).map(|(_, dealloc)| dealloc)
      })?,
      message_id,
   })
}

fn x86_writer(ix: &Index<'_>) -> Found<MessageWriter> {
   let (Some(this), Some(key), Some(value)) = (ix.isa.arg(0), ix.isa.arg(1), ix.isa.arg(3))
   else {
      return Err("no argument registers".to_owned());
   };
   let mut loaders = ix
      .text(b"mention_everyone")
      .into_iter()
      .flat_map(|hit| ix.flat_loaders(hit..hit + 1))
      .collect::<Vec<_>>();
   loaders.sort_unstable_by_key(|func| func.start);
   loaders.dedup_by_key(|func| func.start);
   let found = loaders
      .iter()
      .filter_map(|func| {
         let steps = crate::locate::seeded_steps(ix, func.steps(), &[(this, 0)]);
         let regs = crate::locate::regs_of(ix, &steps);
         let mut pending = None;
         let mut keys = Vec::new();
         for (step, before) in steps.iter().zip(&regs) {
            match step.op {
               Op::Addr { reg, target } if reg == key => pending = ix.image.read(target, 16),
               Op::Call(_) => {
                  if let Some(text) = pending.take() {
                     keys.push((text, crate::locate::arg_offset(before[usize::from(value)])));
                  }
               },
               _ => {},
            }
         }
         writer_shape(&keys).map(|id| (func.start, id))
      })
      .collect::<Vec<_>>();
   let &[(serialize, message_id)] = found.as_slice() else {
      return Err(format!("{} Message writers", found.len()));
   };
   let dealloc = super::http::http_transport(ix)?
      .host_dealloc
      .ok_or("the Message writer needs the host deallocator")?;
   Ok(MessageWriter {
      serialize: entry(ix, &ix.func(serialize)?)?,
      dealloc,
      message_id,
   })
}

fn writer_shape(keys: &[(&[u8], Option<isize>)]) -> Option<usize> {
   let [(open, _), (id, Some(id_at)), ..] = keys else {
      return None;
   };
   let has = |key: &[u8]| keys.iter().any(|(text, _)| text.starts_with(key));
   (open.starts_with(b"{")
      && id.starts_with(b"id")
      && has(b"channel_id")
      && has(b"guild_id")
      && has(b"type")
      && !has(b"kind"))
   .then(|| usize::try_from(*id_at).ok())
   .flatten()
}

fn serializer(ix: &Index<'_>, func: &Func<'_>) -> Option<(usize, usize)> {
   let code = func.flat_steps();
   let loads = code
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match (step.op, step.native) {
            (Op::Addr { target, .. }, Native::Arm64(Insn::AddImm { .. })) => Some((at, target)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let strings = loads
      .iter()
      .filter_map(|&(at, target)| Some((at, ix.image.read(target, 16)?)))
      .collect::<Vec<_>>();
   let [(_, open), (id_at, id), ..] = strings.as_slice() else {
      return None;
   };
   let has = |key: &[u8]| strings.iter().any(|(_, text)| text.starts_with(key));
   if !(open.starts_with(b"{")
      && id.starts_with(b"id")
      && has(b"channel_id")
      && has(b"guild_id")
      && !has(b"kind"))
   {
      return None;
   }
   let (moved, base) = code.iter().take(16).find_map(|step| {
      match step.native {
         Native::Arm64(Insn::Writeback {
            rn,
            imm,
            load: true,
            ..
         }) => Some((usize::try_from(imm).ok()?, rn)),
         _ => None,
      }
   })?;
   let field = code[*id_at..].iter().take(6).find_map(|step| {
      match step.op {
         Op::Offset {
            reg: 3,
            base: from,
            offset,
         } if from == base => usize::try_from(offset).ok(),
         _ => None,
      }
   })?;
   Some((func.start, moved.checked_add(field)?))
}

fn dealloc(ix: &Index<'_>) -> Found<usize> {
   let insn = |at: usize| ix.image.read_u32(at).map(|word| arm64::decode(word, at));
   let mut targets = ix
      .all_calls()
      .filter(|&(site, _)| {
         matches!(insn(site), Some(Insn::B { .. }))
            && matches!(
               site.checked_sub(4).and_then(insn),
               Some(Insn::MovZ { rd: 2, imm: 1, .. })
            )
      })
      .map(|(_, target)| {
         match insn(target) {
            Some(Insn::B { target: tail }) => tail,
            _ => target,
         }
      })
      .collect::<Vec<_>>();
   targets.sort_unstable();
   let mut ranked = targets
      .chunk_by(|left, right| left == right)
      .map(|run| (run[0], run.len()))
      .collect::<Vec<_>>();
   ranked.sort_unstable_by_key(|&(_, count)| Reverse(count));
   let frees = |func: usize| {
      ix.image
         .function_bounds(func)
         .is_some_and(|(start, end)| start == func && super::http::frees(ix, start, end))
   };
   match ranked[..] {
      [(dealloc, most), (_, next), ..] if most >= next * 4 || frees(dealloc) => Ok(dealloc),
      _ => Err("__rust_dealloc not found".to_owned()),
   }
}

fn value_drop(ix: &Index<'_>, to_value: &Func<'_>) -> Found<usize> {
   const NICHE: u64 = 1 << 63;
   const OBJECT: u64 = 5;
   const LONGEST: usize = 0x200;
   let (Some(value), Some(slot), Some(align)) = (ix.isa.arg(0), ix.isa.arg(2), ix.isa.arg(3))
   else {
      return Err("no argument registers".to_owned());
   };
   let calls_of = |func: usize| ix.function(func).map_or_default(|func| func.calls());
   let serializers = to_value.calls();
   let fields = serializers
      .iter()
      .copied()
      .flat_map(calls_of)
      .collect::<Vec<usize>>();
   let mut near = fields
      .iter()
      .copied()
      .flat_map(calls_of)
      .collect::<Vec<usize>>();
   near.extend(fields);
   near.extend(serializers);
   near.extend(to_value.callers().iter().flat_map(Func::calls));
   near.sort_unstable();
   near.dedup();

   let is_drop = |func: &Func<'_>| {
      let steps = func.steps();
      let mut tag = false;
      flow::follow(ix.isa, &steps, value, |step, holds| {
         tag |= matches!(step.op, Op::Load { base, offset: 0, size: 8, .. } if holds(base));
      });
      let imm = |want: u64| {
         steps
            .iter()
            .any(|step| matches!(step.op, Op::Imm { value, .. } if value == want))
      };
      let mut cmps = steps
         .iter()
         .filter_map(|step| {
            match step.op {
               Op::Cmp { value, .. } => Some(value),
               _ => None,
            }
         })
         .collect::<Vec<u64>>();
      cmps.sort_unstable();
      cmps.dedup();
      let mut table = false;
      flow::walk(ix.isa, &steps, |_, step, regs| {
         table |= flow::calls(step)
            && regs[usize::from(slot)] == flow::Val::Imm(8)
            && regs[usize::from(align)] == flow::Val::Imm(16);
      });
      tag && imm(NICHE) && imm(OBJECT) && cmps == [3, 4] && table
   };
   let drops = near
      .into_iter()
      .filter_map(|start| ix.function(start).filter(|func| func.start == start))
      .filter(|func| func.size() <= LONGEST && is_drop(func))
      .collect::<Vec<Func<'_>>>();
   let (first, rest) = drops
      .split_first()
      .ok_or_else(|| format!("serde_json::Value drop glue not found near {to_value:?}"))?;
   if let Some(other) = rest.iter().find(|other| shape(other) != shape(first)) {
      return Err(format!(
         "serde_json::Value drop glue is ambiguous ({first:?}, {other:?})"
      ));
   }
   Ok(first.start)
}

fn shape(func: &Func<'_>) -> Vec<(u8, Op)> {
   let local = func.start..func.end;
   func
      .steps()
      .iter()
      .map(|step| {
         let op = match step.op {
            Op::Branch(target) | Op::Jump(target) if local.contains(&target) => {
               Op::Branch(target - func.start)
            },
            Op::Call(_) | Op::Jump(_) => Op::Call(0),
            op => op,
         };
         (step.len, op)
      })
      .collect()
}

#[cfg(test)]
mod tests {
   use super::{
      message_shape,
      without_kind_first,
      writer_shape,
   };

   #[test]
   fn message_serializer_shape_tolerates_a_kind_field() {
      let plain: [&[u8]; 5] = [b"Message", b"id", b"channel_id", b"guild_id", b"type"];
      let kind: [&[u8]; 6] = [b"Message", b"id", b"channel_id", b"guild_id", b"type", b"kind"];
      let other: [&[u8]; 4] = [b"Draft", b"id", b"channel_id", b"guild_id"];
      assert_eq!(message_shape(&plain), Some(false));
      assert_eq!(message_shape(&kind), Some(true));
      assert_eq!(message_shape(&other), None);
      assert_eq!(without_kind_first(vec![(1, true), (2, false)]), vec![2]);
      assert_eq!(without_kind_first(vec![(1, true)]), vec![1]);
      assert_eq!(without_kind_first(vec![(1, true), (3, true)]), vec![1, 3]);
   }

   #[test]
   fn json_writer_opens_with_the_message_id() {
      let keys: [(&[u8], Option<isize>); 5] = [
         (b"{,", None),
         (b"idusername", Some(0x1E8)),
         (b"channel_idauthor", Some(0x1F0)),
         (b"guild_id", Some(0)),
         (b"typemessage_", Some(0x2AB)),
      ];
      assert_eq!(writer_shape(&keys), Some(0x1E8));
      assert_eq!(writer_shape(&keys[1..]), None);
      let mut internal = keys;
      internal[4].0 = b"kind";
      assert_eq!(writer_shape(&internal), None);
   }
}
