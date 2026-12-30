use std::{
   collections::HashMap,
   ops::Range,
};

use phoenix_hook::arm64::{
   self,
   Insn,
};

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      FuncList,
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
      newest_write,
   },
   locate::gpui,
   pick::Pick,
};

const FIELD: Range<isize> = 0x100..0x2000;

const ID: Range<isize> = 0x100..0x800;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RowOfMessage {
   pub draw:          usize,
   pub makes_element: bool,
   pub args:          Option<gpui::PaintArgs>,
   pub id:            usize,
   pub message:       SharedMessage,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SharedMessage {
   pub at:    usize,
   pub start: usize,
   pub id:    usize,
}

const TEMPLATE: &[u8] = b"\x10message-content-";

pub fn row_of_message(ix: &CodeMap<'_>) -> Found<RowOfMessage> {
   const RENDER: &str = "MessageRow::render";
   let templates = ix.text(TEMPLATE);
   let helpers = ix.literal(TEMPLATE);
   if helpers.len() < 2 {
      return Err(format!(
         "{} functions name the message content",
         helpers.len()
      ));
   }
   let (mut of_rows, mut of_messages) = (Vec::new(), Vec::new());
   for helper in helpers.iter() {
      let steps = helper.plain_steps();
      let Some(id) = formatted(ix, &steps, &templates) else {
         continue;
      };
      match where_rc_opens(ix, &steps) {
         Some(path) => of_rows.push((*helper, id, path)),
         None => of_messages.push(id),
      }
   }
   let (helper, id, (at, start)) = of_rows
      .into_iter()
      .single("content helper that takes a row")?;
   let message_id = of_messages
      .into_iter()
      .alike("message id a content helper formats")?;
   let render = ix.literal(b"chat-visit-").one(RENDER).or_else(|err| {
      let callers = helpers.iter().map(Func::callers);
      let shared = callers.reduce(|shared, callers| shared.and(&callers));
      let shared = shared.and_then(|shared| shared.one(RENDER).ok());
      shared.ok_or(err)
   });
   let (draw, makes_element) = match render {
      Ok(render) => (render, true),
      Err(_) if helper.callers().is_empty() && wants_row(ix, &helper, at) => (helper, false),
      Err(err) => return Err(err),
   };
   let args = makes_element
      .then(|| gpui::args_to_render(ix, &draw))
      .flatten();
   Ok(RowOfMessage {
      draw: draw.start,
      makes_element,
      args,
      id,
      message: SharedMessage {
         at,
         start,
         id: message_id,
      },
   })
}

fn wants_row(ix: &CodeMap<'_>, render: &Func<'_>, rc: usize) -> bool {
   const HEAD: usize = 64;
   let row = ix.isa.slot_arg(0);
   let steps = render.plain_steps();
   let mut loads = steps.iter().take(HEAD).filter_map(|step| step.op.load());
   loads.any(|(_, from)| Some(from.base) == row && from.field() == Some(rc) && from.size == 8)
}

struct Formats<'a> {
   templates: &'a [usize],
   reach:     usize,
   fields:    Range<isize>,
   constants: bool,
}

impl Formats<'_> {
   fn field(&self, isa: Isa, steps: &[Step]) -> Option<isize> {
      let frame = RegSet::frame(isa, steps);
      let field = |step: &Step| {
         let field = match step.op {
            Op::Offset { base, disp, .. } if !frame.has(base) => Some(disp),
            Op::Imm { value, .. } if self.constants => isize::try_from(value).ok(),
            _ => None,
         };
         field.filter(|field| self.fields.contains(field))
      };
      let takes_template = |step: &Step| {
         let address = step.op.address();
         address.is_some_and(|(_, at)| self.templates.contains(&at))
      };
      let takers = steps
         .iter()
         .enumerate()
         .filter(|(_, step)| takes_template(step));
      let mut fields = takers.filter_map(|(at, _)| {
         let near = &steps[at.saturating_sub(self.reach)..at];
         near.iter().rev().find_map(field)
      });
      fields.next()
   }
}

fn formatted(ix: &CodeMap<'_>, steps: &[Step], templates: &[usize]) -> Option<usize> {
   let formats = Formats {
      templates,
      reach: 32,
      fields: FIELD,
      constants: false,
   };
   usize::try_from(formats.field(ix.isa, steps)?).ok()
}

fn where_rc_opens(ix: &CodeMap<'_>, steps: &[Step]) -> Option<(usize, usize)> {
   const HEAD: usize = 64;
   const NEXT: usize = 12;
   const INNER: Range<isize> = 1..0x40;
   let frame = RegSet::frame(ix.isa, steps);
   let head = &steps[..steps.len().min(HEAD)];
   let is_loaded = |before: &[Step], reg: Reg| {
      newest_write(before, reg).is_some_and(|at| before[at].op.load().is_some())
   };
   head.iter().enumerate().find_map(|(at, step)| {
      let (rc, from) = step.op.load().filter(|(_, from)| from.size == 8)?;
      let is_field = FIELD.contains(&from.disp) && !frame.has(from.base);
      if !is_field || is_loaded(&head[..at], from.base) {
         return None;
      }
      let next = head[at + 1..].iter().take(NEXT);
      let mut next =
         next.take_while(|step| !matches!(step.op, Op::Call(_) | Op::Jump(_) | Op::Ret));
      let value = next.find_map(|step| {
         match step.op {
            Op::Offset { base, disp, .. } if base == rc && INNER.contains(&disp) => {
               Some(Some(disp))
            },
            _ => step.sets(rc).then_some(None),
         }
      });
      Some((from.field()?, usize::try_from(value??).ok()?))
   })
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct BodyOfMessage {
   pub build:  usize,
   pub id:     usize,
   pub colors: usize,
}

const EDITED: &[u8] = b"\x0fmessage-edited-";

fn builds_body<'ix>(ix: &'ix CodeMap<'ix>, render_row: usize) -> Found<Func<'ix>> {
   let loaders = ix.literal(EDITED);
   let from_row = |func: &Func<'_>| func.callers().starts_with(render_row);
   let builders = if loaders.iter().any(from_row) {
      loaders.filter(from_row)
   } else {
      let starts = loaders.starts();
      loaders.filter(|func| {
         let near = func.callers();
         let far = near.callers();
         let mut others = near
            .iter()
            .chain(far.iter())
            .filter(|caller| caller.start != func.start);
         !others.any(|caller| starts.contains(&caller.start))
      })
   };
   builders.one("building the text of a message")
}

fn ids_read(isa: Isa, steps: &[Step], message: Reg) -> Vec<isize> {
   let steps = leaves_out_restores(isa, steps);
   let held = RegSet::along(isa, &steps, message);
   let loads = steps.iter().zip(held).filter_map(|(step, held)| {
      let (_, from) = step.op.load()?;
      let is_id = from.size == 8 && held.has(from.base) && ID.contains(&from.disp);
      is_id.then_some(from.disp)
   });
   loads.collect()
}

pub fn body_of_message(ix: &CodeMap<'_>, render_row: usize) -> Found<BodyOfMessage> {
   const HEAD: usize = 0x60;
   const BLOCK: usize = 0x100;
   let (isa, message, config) = (ix.isa, ix.isa.takes(0)?, ix.isa.takes(1)?);
   let func = builds_body(ix, render_row)?;
   let flat = func.plain_steps();
   let first = |count: usize| &flat[..flat.len().min(count)];
   let block = first(BLOCK);
   let edited = Formats {
      templates: &ix.text(EDITED),
      reach:     12,
      fields:    ID,
      constants: true,
   }
   .field(isa, &flat);
   let reads_edited = |steps: &[Step], message: Reg| {
      let ids = ids_read(isa, steps, message).into_iter();
      edited.filter(|&id| ids.into_iter().any(|read| read == id))
   };
   let direct = match edited {
      Some(_) => reads_edited(block, message),
      None => ids_read(isa, first(HEAD), message).first().copied(),
   };
   let captured = edited.and_then(|_| captured_args(ix, &func, block));
   let (entry, id, (from, config)) = match direct {
      Some(id) => (func.start, Some(id), (0, config)),
      None => {
         match captured {
            Some(Captured {
               outer,
               args: [(at, message), config],
            }) => (outer, reads_edited(&block[at..], message), config),
            None => (func.start, None, (0, config)),
         }
      },
   };
   let message_id = id.and_then(|id| usize::try_from(id).ok());
   Ok(BodyOfMessage {
      build:  entry,
      id:     message_id.ok_or("the message body reads no id")?,
      colors: colors_in(isa, &block[from..], config)
         .ok_or("the message body takes no row colors")?,
   })
}

fn colors_in(isa: Isa, steps: &[Step], config: Reg) -> Option<usize> {
   const COLORS: Range<usize> = 0x80..0x400;
   let steps = leaves_out_restores(isa, steps);
   let held = RegSet::along(isa, &steps, config);
   let mut advanced = HashMap::<Reg, isize>::new();
   steps.iter().zip(held).find_map(|(step, held)| {
      let found = match step.op {
         Op::Offset { base, disp, .. } if held.has(base) => {
            let by = advanced.get(&base).copied().unwrap_or(0);
            usize::try_from(disp + by).ok()
         },
         _ => None,
      };
      advanced.retain(|&reg, _| !step.sets(reg));
      if let Some((base, by)) = step.moved_base.filter(|&(base, _)| held.has(base)) {
         *advanced.entry(base).or_default() += by;
      }
      found.filter(|colors| COLORS.contains(colors))
   })
}

struct Captured {
   outer: usize,
   args:  [(usize, Reg); 2],
}

fn captured_args(ix: &CodeMap<'_>, inner: &Func<'_>, steps: &[Step]) -> Option<Captured> {
   const OUTER_MAX: usize = 0x80;
   let callers = inner.plain_callers();
   let &[outer] = &callers.iter().copied().collect::<Vec<_>>()[..] else {
      return None;
   };
   if outer.size() > OUTER_MAX {
      return None;
   }
   let (first, second) = (ix.isa.arg(0)?, ix.isa.arg(1)?);
   let body = outer.flat_body();
   let (call, _) = body.calls().find(|&(_, callee)| callee == inner.start)?;
   let parked = |reg: Reg| {
      let untouched = body.lines().take(call.at).take_while(|line| {
         let before = &body.steps[..line.at];
         newest_write(before, reg).is_none()
      });
      let mut stores = untouched.filter_map(|line| Some((line, line.op().store()?)));
      stores.find_map(|(line, (value, into))| {
         let is_reg = value == Value::Reg(reg) && into.size == 8;
         line.on_stack(into).filter(|_| is_reg)
      })
   };
   let (message, config) = (parked(first)?, parked(second)?);
   let slot = message.min(config);
   let env = (0..4)
      .filter_map(|index| ix.isa.arg(index))
      .find(|&arg| call.reg(arg) == Val::Stack(slot))?;
   let mut found = [None; 2];
   let mut index = 0;
   flow::follow(ix.isa, steps, env, |step, holds| {
      index += 1;
      if let Op::Load {
         reg,
         base,
         disp,
         size: 8,
      } = step.op
         && holds(base)
      {
         for (field, found) in [message, config].into_iter().zip(&mut found) {
            if found.is_none() && disp == field - slot {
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

fn leaves_out_restores(isa: Isa, steps: &[Step]) -> Vec<Step> {
   const PROLOGUE: usize = 16;
   let sp = isa.sp();
   let stores = steps
      .iter()
      .take(PROLOGUE)
      .flat_map(|step| step.op.stores());
   let saves = stores.filter(|(_, into)| into.base == sp && into.size == 8);
   let spilled = saves.collect::<Vec<(Value, Place)>>();
   let restores = |step: &Step| {
      let pops = step.op == Op::Other && step.moved_base == Some((sp, 8));
      let mut loads = step.op.loads().map(|(reg, from)| (Value::Reg(reg), from));
      let loads_some = loads.clone().next().is_some();
      pops || loads_some && loads.all(|load| spilled.contains(&load))
   };
   let mut kept = steps.to_vec();
   kept.retain(|step| !restores(step));
   kept
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct JsonOfMessage {
   pub read: usize,
   pub free: usize,
}

pub fn json_of_message(ix: &CodeMap<'_>) -> Found<JsonOfMessage> {
   let keys = [ix.isa.arg(1), ix.isa.arg(2)];
   let shaped = ix
      .literal(b"mention_everyone")
      .iter()
      .filter_map(|func| {
         let steps = func.plain_steps();
         let strings = steps.windows(2).filter_map(|pair| {
            let (reg, text) = pair[0].op.address()?;
            let replaced = pair[1].op.address().is_some_and(|(next, _)| next == reg);
            let is_key = keys.contains(&Some(reg)) && !replaced;
            ix.image.read(text, 16).filter(|_| is_key)
         });
         let strings = strings.collect::<Vec<_>>();
         message_shape(&strings).map(|kind| (*func, kind))
      })
      .collect::<Vec<_>>();
   let to_value = without_kind_first(shaped)
      .into_iter()
      .single("Message to_value")?;
   Ok(JsonOfMessage {
      read: entry(ix, &to_value)?,
      free: value_drop(ix, &to_value)?,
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

fn entry(ix: &CodeMap<'_>, serialize: &Func<'_>) -> Found<usize> {
   const WRAPPER: usize = 0x20;
   let args = [ix.isa.takes(0)?, ix.isa.takes(1)?, ix.isa.takes(2)?];
   let wraps = |func: &Func<'_>| {
      let steps = func.steps();
      let Some((last, body)) = steps.split_last() else {
         return false;
      };
      let sets = args.map(|arg| newest_write(body, arg).is_some());
      last.op == Op::Jump(serialize.start)
         && sets == [false, false, true]
         && !body.iter().any(flow::calls)
         && func.size() <= WRAPPER
   };
   let wrappers = serialize.callers().filter(wraps);
   if wrappers.is_empty() {
      return Ok(serialize.start);
   }
   let wrapper = wrappers.one("wrapper that sets the flag of the Message serializer")?;
   Ok(wrapper.start)
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct WriterToMessage {
   pub write: usize,
   pub free:  usize,
   pub id:    usize,
}

fn mentioning<'ix>(ix: &'ix CodeMap<'ix>) -> FuncList<'ix> {
   let texts = ix.text(b"mention_everyone").into_iter();
   let loaders = texts.flat_map(|text| ix.plain_loaders(text..text + 1));
   ix.funcs(loaders.map(|func| func.start))
}

pub fn writer_to_message(ix: &CodeMap<'_>) -> Found<WriterToMessage> {
   let mentioning = mentioning(ix);
   let is_x86 = matches!(ix.isa, Isa::X86_64 { .. });
   let writers = mentioning.iter().filter_map(|func| {
      let id = if is_x86 {
         x86_writer(ix, func)
      } else {
         serializer(ix, func)
      };
      Some((*func, id?))
   });
   let (serialize, id) = writers.single("Message writer")?;
   let free = if is_x86 {
      super::http::transport_for_http(ix)?
         .heap
         .free
         .ok_or("the Message writer needs the host deallocator")?
   } else {
      dealloc(ix).or_else(|err| {
         let gpui = gpui::gpui(ix).map_err(|_| err)?;
         super::http::allocator_of_discord(ix, gpui.alloc).map(|(_, free)| free)
      })?
   };
   Ok(WriterToMessage {
      write: entry(ix, &serialize)?,
      free,
      id,
   })
}

fn x86_writer(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   let [this, key, _, value] = ix.isa.first_args();
   let body = Body::given(ix, func.steps(), &[(this, 0)]);
   let mut named = None;
   let mut keys = Vec::new();
   for line in body.lines() {
      match line.op() {
         Op::Addr { reg, target } if reg == key => named = ix.image.read(target, 16),
         Op::Call(_) => keys.extend(named.take().map(|text| (text, line.reg(value).given()))),
         _ => {},
      }
   }
   writer_shape(&keys)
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

fn serializer(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   const FIELD_ARG: Reg = 3;
   let steps = func.plain_steps();
   let named = steps.iter().enumerate().filter_map(|(at, step)| {
      let (_, text) = step.op.address()?;
      let is_whole = matches!(step.native, Native::Arm64(Insn::AddImm { .. }));
      Some((at, ix.image.read(text, 16).filter(|_| is_whole)?))
   });
   let named = named.collect::<Vec<_>>();
   let [(_, open), (id_at, id), ..] = named[..] else {
      return None;
   };
   let has = |key: &[u8]| named.iter().any(|(_, text)| text.starts_with(key));
   let opens = open.starts_with(b"{") && id.starts_with(b"id");
   if !opens || !has(b"channel_id") || !has(b"guild_id") || has(b"kind") {
      return None;
   }
   let (this, skipped) = steps.iter().take(16).find_map(|step| {
      match step.native {
         Native::Arm64(Insn::Writeback {
            load: true,
            rn,
            imm,
            ..
         }) => Some((rn, imm)),
         _ => None,
      }
   })?;
   let id = steps[id_at..].iter().take(6).find_map(|step| {
      match step.op {
         Op::Offset { reg, base, disp } if (reg, base) == (FIELD_ARG, this) => Some(disp),
         _ => None,
      }
   })?;
   let [skipped, id] = [skipped, id].map(|by| usize::try_from(by).ok());
   skipped?.checked_add(id?)
}

fn dealloc(ix: &CodeMap<'_>) -> Found<usize> {
   const CLEAR_LEAD: usize = 4;
   let insn = |at: usize| Some(arm64::decode(ix.image.read_u32(at)?, at));
   let tail = |at: usize| {
      match insn(at) {
         Some(Insn::B { target }) => Some(target),
         _ => None,
      }
   };
   let frees_bytes = |site: usize| {
      let before = site.checked_sub(4).and_then(insn);
      tail(site).is_some() && matches!(before, Some(Insn::MovZ { rd: 2, imm: 1, .. }))
   };
   let targets = ix
      .calls_to(0..usize::MAX)
      .filter(|&(site, _)| frees_bytes(site));
   let ranked = targets
      .map(|(_, target)| tail(target).unwrap_or(target))
      .tally();
   let [(most, dealloc), (next, _), ..] = ranked[..] else {
      return Err("too few functions take a byte alignment to tell __rust_dealloc".to_owned());
   };
   let bounds = ix.image.ends_of_function(dealloc);
   let bounds = bounds.filter(|&(start, _)| start == dealloc);
   let frees = || bounds.is_some_and(|(start, end)| super::http::frees(ix, start, end));
   if most >= next * CLEAR_LEAD || frees() {
      return Ok(dealloc);
   }
   Err(format!(
      "{dealloc:#x} leads __rust_dealloc only {most} to {next}"
   ))
}

fn value_drop(ix: &CodeMap<'_>, to_value: &Func<'_>) -> Found<usize> {
   const LONGEST: usize = 0x200;
   let calls_of = |callee: &usize| {
      let func = ix.function(*callee);
      func.map_or_else(Vec::new, |func| func.calls())
   };
   let writers = to_value.calls();
   let fields = writers.iter().flat_map(calls_of).collect::<Vec<_>>();
   let parts = fields.iter().flat_map(calls_of).collect::<Vec<_>>();
   let callers = to_value.callers();
   let siblings = callers.iter().flat_map(Func::calls);
   let near = [writers, fields, parts].into_iter().flatten();
   let near = near.chain(siblings).settled().into_iter();
   let near = near.filter_map(|start| ix.func(start).ok());
   let drops = near.filter(|func| func.size() <= LONGEST && drops_value(ix, func));
   let shapes = drops.map(|func| (func, shape(&func))).collect::<Vec<_>>();
   let ((first, wanted), rest) = shapes
      .split_first()
      .ok_or_else(|| format!("nothing near {to_value:?} drops a serde_json::Value"))?;
   match rest.iter().find(|(_, shape)| shape != wanted) {
      Some((other, _)) => {
         Err(format!(
            "both {first:?} and {other:?} could drop a serde_json::Value"
         ))
      },
      None => Ok(first.start),
   }
}

fn drops_value(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const NICHE: u64 = 1 << 63;
   const OBJECT: u64 = 5;
   const TAGS: [u64; 2] = [3, 4];
   const SLOT: (Val, Val) = (Val::Imm(8), Val::Imm(16));
   let body = func.body();
   let Some(value) = ix.isa.arg(0) else {
      return false;
   };
   let held = RegSet::along(ix.isa, &body.steps, value);
   let mut loads = body.steps.iter().map(|step| step.op.load()).zip(held);
   let reads_tag = loads.any(|(load, held)| {
      load.is_some_and(|(_, from)| held.has(from.base) && from == Place::word(from.base, 0))
   });
   let has = |wanted: u64| {
      let mut constants = body.steps.iter().filter_map(|step| step.op.constant());
      constants.any(|(_, value)| value == wanted)
   };
   let compared = body.steps.iter().filter_map(|step| {
      match step.op {
         Op::Cmp { value, .. } => Some(value),
         _ => None,
      }
   });
   let mut calls = body.lines().filter(|line| flow::calls(line.step));
   let frees_table = calls.any(|call| (call.arg(2), call.arg(3)) == SLOT);
   reads_tag && has(NICHE) && has(OBJECT) && compared.settled() == TAGS && frees_table
}

fn shape(func: &Func<'_>) -> Vec<(u8, Op)> {
   let steps = func.steps().into_iter();
   let shapes = steps.map(|step| {
      let op = match step.op {
         Op::Fork(to) | Op::Jump(to) if func.holds(to) => Op::Fork(to - func.start),
         Op::Call(_) | Op::Jump(_) => Op::Call(0),
         other => other,
      };
      (step.len, op)
   });
   shapes.collect()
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
      let kind: [&[u8]; 6] = [
         b"Message",
         b"id",
         b"channel_id",
         b"guild_id",
         b"type",
         b"kind",
      ];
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
