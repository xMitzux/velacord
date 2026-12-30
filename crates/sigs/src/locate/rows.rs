use iced_x86::{
   Instruction,
   Mnemonic,
   Register,
};

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      FuncList,
      Isa,
      Line,
      Native,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      flow::{
         self,
         Val,
      },
      newest_write,
   },
   locate::{
      Frame,
      arguments_on_stack,
      check_entry_for_hook,
      gpui,
   },
   pick::Pick,
};

mod dms;

pub(super) use dms::app_in_direct;
pub use dms::{
   Recipient,
   RowOfDirect,
   row_of_direct,
};

const ID_OF_MEMBER: &[u8] = b"member-{}-{}";
const LIST_OF_MEMBERS: &[u8] = b"member-list-scroller";
const MEMBER_ROW_HOST: &[u8] = b"member-row-host-";
const NEAR: usize = 12;
const CALL_SPAN: usize = 40;
const CHILD_SPAN: usize = 400;
const ARM_FRAME: Reg = 29;
const SAVED: [(Reg, Register); 5] = [
   (15, Register::R15),
   (14, Register::R14),
   (13, Register::R13),
   (12, Register::R12),
   (3, Register::RBX),
];

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct RowOfPerson {
   pub func:  usize,
   pub name:  NameSpot,
   pub views: Vec<MemberView>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct MemberView {
   pub func:   usize,
   pub window: usize,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub enum NameSpot {
   Calls {
      sites:        Vec<usize>,
      frame:        Frame,
      closure_slot: Option<usize>,
      env:          usize,
   },
   Closure {
      closure: usize,
      env:     usize,
   },
   Builder {
      sites:      Vec<usize>,
      stack_args: usize,
      adds:       Vec<usize>,
   },
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct TreeRow {
   pub add:   usize,
   pub frame: Frame,
   pub id:    usize,
}

struct Code {
   body:  Body,
   frame: Option<isize>,
}

impl Code {
   fn new(ix: &CodeMap<'_>, steps: Vec<Step>) -> Self {
      let body = Body::new(ix, steps);
      let frame = body.lines().find_map(|line| {
         match line.reg(ARM_FRAME) {
            Val::Stack(frame) if ix.isa == Isa::Aarch64 => Some(frame),
            _ => None,
         }
      });
      Self { body, frame }
   }

   fn slot(&self, line: Line<'_>, place: Place) -> Option<isize> {
      let base = match line.reg(place.base) {
         Val::Stack(base) => base,
         Val::Parked { .. } if place.base == ARM_FRAME => self.frame?,
         _ => return None,
      };
      Some(base + place.disp)
   }

   fn passed(&self, line: Line<'_>, arg: Reg) -> Option<isize> {
      self.slot(line, Place::word(arg, 0))
   }

   fn loads(&self, line: Line<'_>) -> Option<(Reg, isize)> {
      let (reg, from) = line.op().loads_word()?;
      Some((reg, self.slot(line, from)?))
   }

   fn stores(&self, line: Line<'_>) -> Option<(Reg, isize)> {
      let (reg, into) = line.op().stores_word()?;
      Some((reg, self.slot(line, into)?))
   }

   fn names(&self, texts: &[usize]) -> Option<Line<'_>> {
      self.body.lines().find(|line| names(line.op(), texts))
   }

   fn stored_behind(&self, at: usize, reach: usize, reg: Reg) -> Option<(usize, isize)> {
      let next = &self.body.steps[at + 1..];
      let held = next.iter().position(|step| step.sets(reg));
      let reach = held.map_or(reach - 1, |last| (last + 1).min(reach - 1));
      let mut next = self.body.after(at).take(reach);
      next.find_map(|line| {
         let (value, slot) = self.stores(line)?;
         (value == reg).then_some((line.at, slot))
      })
   }
}

fn names(op: Op, texts: &[usize]) -> bool {
   match op {
      Op::Addr { target, .. } | Op::Global { target, .. } => texts.contains(&target),
      _ => false,
   }
}

fn users<'ix>(ix: &'ix CodeMap<'ix>, texts: &[usize]) -> FuncList<'ix> {
   let users = texts
      .iter()
      .flat_map(|&text| ix.plain_loaders(text..text + 1).starts());
   ix.funcs(users)
}

pub fn row_of_member(ix: &CodeMap<'_>) -> Found<RowOfPerson> {
   let texts = ix.text(ID_OF_MEMBER);
   let formatters = users(ix, &texts);
   let row = formatters
      .iter()
      .decoded("member row", |func| closure_row(ix, func, &texts));
   row.or_else(|closure| {
      builder_row(ix, &texts, &formatters, false)
         .or_else(|_| builder_row(ix, &texts, &formatters, true))
         .map_err(|builder| format!("{closure}; {builder}"))
   })
}

fn builder_row(
   ix: &CodeMap<'_>,
   texts: &[usize],
   formatters: &FuncList<'_>,
   keyed: bool,
) -> Found<RowOfPerson> {
   let func = ix.func(builds_name(ix, texts, formatters, keyed)?)?;
   let mut adds = Vec::new();
   for row in func.plain_callers().iter() {
      let code = Code::new(ix, row.plain_steps());
      let built = code
         .body
         .calls()
         .filter(|&(_, callee)| callee == func.start);
      for (line, _) in built {
         let (add, callee) = puts_name(ix.isa, &code, line.at)
            .ok_or_else(|| format!("the name from {:#x} goes into no row", line.step.at))?;
         check_entry_for_hook(ix, callee)?;
         adds.push(add.step.at);
      }
   }
   let sites = func.plain_call_places();
   let is_hookable = |site: usize| matches!(ix.bytes(site), Some([0xE8, _] | [0xFF, 0x15]));
   let mut hooked = sites.iter().chain(&adds);
   if matches!(ix.isa, Isa::X86_64 { .. })
      && let Some(site) = hooked.find(|&&site| !is_hookable(site))
   {
      return Err(format!("nothing fits over the member's name at {site:#x}"));
   }
   check_entry_for_hook(ix, func.start)?;
   let stack_args = arguments_on_stack(ix, &func).map_or(0, |args| args - ix.isa.arg_regs());
   let views = [member_list_view(ix), member_row_host(ix)];
   Ok(RowOfPerson {
      func:  func.start,
      name:  NameSpot::Builder {
         sites,
         stack_args,
         adds,
      },
      views: views.into_iter().filter_map(Result::ok).collect(),
   })
}

fn builds_name(
   ix: &CodeMap<'_>,
   texts: &[usize],
   formatters: &FuncList<'_>,
   keyed: bool,
) -> Found<usize> {
   const LEAST: usize = 2;
   let formatters = formatters.starts();
   let callers = formatters
      .iter()
      .filter_map(|&formatter| ix.func(formatter).ok())
      .flat_map(|func| func.plain_callers().starts());
   let rows = ix.funcs(callers.chain(formatters.iter().copied()));
   let handed = rows
      .iter()
      .flat_map(|row| id_passed_on(ix, row, texts, &formatters, keyed));
   let mut counted = handed.tally();
   let only_rows = |&(rows, builder): &(usize, usize)| {
      let func = ix.func(builder);
      func.is_ok_and(|func| func.plain_call_places().len() == rows)
   };
   counted.retain(|&(rows, _)| rows >= LEAST);
   if counted.iter().any(only_rows) {
      counted.retain(only_rows);
   }
   let most = counted.first().map_or(0, |&(rows, _)| rows);
   let leaders = counted.into_iter().filter(|&(rows, _)| rows == most);
   leaders
      .map(|(_, builder)| builder)
      .single("building a member's name")
}

fn member_row_host(ix: &CodeMap<'_>) -> Found<MemberView> {
   let row = users(ix, &ix.text(MEMBER_ROW_HOST)).one("what holds a member's row")?;
   let callers = row.plain_callers().into_iter();
   let hosts = std::iter::once(row).chain(callers).filter_map(|host| {
      check_entry_for_hook(ix, host.start).ok()?;
      Some(MemberView {
         func:   host.start,
         window: gpui::shared_window_arg(ix, host.start).ok()?,
      })
   });
   hosts.single("member row host window")
}

fn member_list_view(ix: &CodeMap<'_>) -> Found<MemberView> {
   let list = users(ix, &ix.text(LIST_OF_MEMBERS)).one("drawing the member list")?;
   check_entry_for_hook(ix, list.start)?;
   Ok(MemberView {
      func:   list.start,
      window: gpui::window_arg(ix, list.start)?,
   })
}

fn id_passed_on(
   ix: &CodeMap<'_>,
   row: &Func<'_>,
   texts: &[usize],
   formatters: &[usize],
   keyed: bool,
) -> Vec<usize> {
   const KEY_REACH: usize = 96;
   let code = Code::new(ix, row.plain_steps());
   let calls_formatter = |op: Op| {
      op.callee()
         .is_some_and(|callee| formatters.contains(&callee))
   };
   let uses = code
      .body
      .lines()
      .filter(|line| names(line.op(), texts) || calls_formatter(line.op()))
      .map(|line| line.at)
      .collect::<Vec<_>>();
   let formats = |at: usize| uses.iter().any(|used| at.abs_diff(*used) <= NEAR);
   let read = code.body.lines().filter(|line| formats(line.at));
   let read = read.filter_map(|line| Some(code.loads(line)?.1));
   let hashed = uses
      .iter()
      .filter(|_| keyed)
      .flat_map(|&used| used.saturating_sub(KEY_REACH)..used)
      .filter_map(|at| hashed_slot(ix.isa, &code, at));
   let ids = read.chain(hashed).collect::<Vec<_>>();
   let handed = code.body.calls().filter(|&(line, callee)| {
      let is_id = matches!(line.arg(0), Val::Parked { slot, shift_by: 0 } if ids.contains(&slot));
      is_id && !formats(line.at) && !formatters.contains(&callee)
   });
   handed.map(|(_, callee)| callee).settled()
}

fn hashed_slot(isa: Isa, code: &Code, at: usize) -> Option<isize> {
   let (first, second) = (isa.arg(0)?, isa.arg(1)?);
   let (reg, slot) = code.loads(code.body.line(at)?)?;
   let mut next = code.body.after(at).take(CALL_SPAN - 1);
   let call = next.find(|line| line.op().callee().is_some())?;
   if call.arg(1) == (Val::Parked { slot, shift_by: 0 }) {
      return Some(slot);
   }
   let (_, key) = code.stored_behind(at, call.at - at, reg)?;
   let by_value = || {
      let mut between = code.body.after(at).take(call.at - at - 1);
      between.any(|line| code.loads(line) == Some((second, key)))
   };
   let hashes = key != slot && (code.passed(call, first) == Some(key) || by_value());
   hashes.then_some(slot)
}

fn puts_name(isa: Isa, code: &Code, built: usize) -> Option<(Line<'_>, usize)> {
   const ELEMENT: isize = 0x40;
   let survives = |reg: Reg| {
      match isa {
         Isa::X86_64 { .. } => SAVED.iter().any(|&(saved, _)| saved == reg),
         _ => (19..=28).contains(&reg),
      }
   };
   let spilled = || {
      let (spilled, slot) = code.stored_behind(built, NEAR, isa.ret())?;
      let mut next = code.body.after(spilled).take(CHILD_SPAN - 1);
      let (loaded, reg) = next.find_map(|line| {
         let (reg, from) = code.loads(line)?;
         (from == slot).then_some((line.at, reg))
      })?;
      code.stored_behind(loaded, NEAR, reg)
   };
   let kept = || {
      let mut next = code.body.after(built).take(NEAR - 1);
      let (moved, reg) = next.find_map(|line| {
         match line.op() {
            Op::Move { dst, src } if src == isa.ret() && survives(dst) => Some((line.at, dst)),
            _ => None,
         }
      })?;
      code.stored_behind(moved, CHILD_SPAN, reg)
   };
   let adds = |(copied, field): (usize, isize)| {
      let mut next = code.body.after(copied).take(CALL_SPAN - 1);
      let (line, callee) = next.find_map(|line| Some((line, line.op().callee()?)))?;
      match line.arg(1) {
         Val::Stack(element) if (0..ELEMENT).contains(&(field - element)) => Some((line, callee)),
         _ => None,
      }
   };
   spilled().and_then(adds).or_else(|| kept().and_then(adds))
}

fn closure_row(ix: &CodeMap<'_>, func: &Func<'_>, texts: &[usize]) -> Found<RowOfPerson> {
   const ENV: std::ops::RangeInclusive<isize> = 1..=0x80;
   let env_arg = ix.isa.takes_after_slot(1)?;
   let id_arg = ix.isa.takes_after_slot(2)?;
   let code = Code::new(ix, func.plain_steps());
   let template = code
      .names(texts)
      .ok_or("the id of a member row is never formatted")?;
   let near = template.at.saturating_sub(NEAR);
   let id = newest_write(&code.body.steps[near..template.at], id_arg)
      .and_then(|set| code.loads(code.body.line(near + set)?))
      .filter(|&(reg, _)| reg == id_arg);
   let (_, id) = id.ok_or("the id of a member row has no slot")?;
   let captured = code.body.lines().filter_map(|line| {
      let (value, field) = code.stores(line)?;
      if line.reg(value) != Val::Stack(id) {
         return None;
      }
      let mut next = code.body.after(line.at).take(CALL_SPAN - 1);
      next.find_map(|call| {
         let closure = call.op().callee()?;
         let env = field - code.passed(call, env_arg)?;
         ENV.contains(&env).then_some((closure, env.cast_unsigned()))
      })
   });
   let names = captured.settled().into_iter().filter_map(|(closure, env)| {
      if let Some(frame) = x86_frame(ix.isa) {
         return calls_for_name(ix, closure, frame, env).ok();
      }
      looks_at_user(ix, closure, env).then_some(NameSpot::Closure { closure, env })
   });
   let name = names.single("closure that names a member")?;
   let window = || {
      check_entry_for_hook(ix, func.start).ok()?;
      gpui::argument_in_register(ix, &code.body.steps, gpui::view_in_use(ix).ok()?)
   };
   let view = window().map(|window| {
      MemberView {
         func: func.start,
         window,
      }
   });
   Ok(RowOfPerson {
      func: func.start,
      name,
      views: view.into_iter().collect(),
   })
}

struct Kept {
   at:    usize,
   reg:   Option<Reg>,
   frame: Frame,
   slot:  Option<usize>,
}

fn calls_for_name(
   ix: &CodeMap<'_>,
   closure: usize,
   (frame_reg, frame): (Reg, Frame),
   env: usize,
) -> Found<NameSpot> {
   const HEAD: usize = 16;
   const ELEMENT_HALF: isize = 16;
   let env_arg = ix.isa.takes_after_slot(1)?;
   let code = Code::new(ix, ix.func(closure)?.steps());
   let kept = code.body.lines().take(HEAD).find_map(|line| {
      if let Op::Move { dst, src } = line.op()
         && src == env_arg
      {
         let mut saved = SAVED.iter();
         let &(reg, register) = saved.find(|&&(reg, _)| reg == dst)?;
         return Some(Kept {
            at:    line.at,
            reg:   Some(reg),
            frame: Frame::Reg(register),
            slot:  None,
         });
      }
      let (value, into) = line.op().stores_word()?;
      let slot = into.field()?;
      (value == env_arg && into.base == frame_reg).then_some(Kept {
         at: line.at,
         reg: None,
         frame,
         slot: Some(slot),
      })
   });
   let kept = kept.ok_or("a closure without an environment")?;
   let written_near = |at: usize, slot: isize| {
      let mut before = code.body.lines().take(at).skip(at.saturating_sub(NEAR));
      before.any(|line| {
         let copied = Copied::by(ix, line.step);
         copied.is_some_and(|copied| copied.stores && code.slot(line, copied.place) == Some(slot))
      })
   };
   let adds = code.body.calls().filter_map(|(line, callee)| {
      let element = code.passed(line, env_arg)?;
      let is_written =
         written_near(line.at, element) && written_near(line.at, element + ELEMENT_HALF);
      is_written.then_some((line, callee, element))
   });
   let adds = adds.collect::<Vec<_>>();
   let &(_, child, _) = adds.first().ok_or("the closure adds no element")?;
   let named = adds.into_iter().filter(|&(line, callee, element)| {
      (callee == child || has_same_code(ix, callee, child))
         && hookable(ix, line.step)
         && where_it_returns(ix, &code, 0..line.at, element).is_some()
   });
   let named = named.map(|(line, ..)| line).collect::<Vec<_>>();
   let last = named.last().ok_or("the closure adds no name")?;
   if let Some(reg) = kept.reg {
      let between = code.body.steps.get(kept.at + 1..last.at);
      let between = between.ok_or("the closure adds a name before it keeps its environment")?;
      if newest_write(between, reg).is_some() {
         return Err("a closure that writes over its environment".to_owned());
      }
   }
   Ok(NameSpot::Calls {
      sites: named.iter().map(|line| line.step.at).collect(),
      frame: kept.frame,
      closure_slot: kept.slot,
      env,
   })
}

fn looks_at_user(ix: &CodeMap<'_>, closure: usize, env: usize) -> bool {
   const ENV: Reg = 1;
   const LEAST: usize = 400;
   const REACH: usize = 4;
   let Some(func) = ix.func(closure).ok().filter(|func| func.size() >= LEAST) else {
      return false;
   };
   let steps = func.plain_steps();
   let held = RegSet::along(ix.isa, &steps, ENV);
   let mut lines = steps.iter().zip(held).enumerate();
   lines.any(|(at, (step, held))| {
      let Some((user, from)) = step.op.loads_word() else {
         return false;
      };
      let next = &steps[at + 1..steps.len().min(at + 1 + REACH)];
      let lost = |step: &Step| step.sets(user) || flow::calls(step);
      let live = next
         .iter()
         .position(lost)
         .map_or(next, |last| &next[..=last]);
      let reads = |step: &Step| {
         step
            .op
            .loads_word()
            .is_some_and(|(_, from)| from == Place::word(user, 0))
      };
      held.has(from.base) && from.field() == Some(env) && live.iter().any(reads)
   })
}

pub fn row_as_node(ix: &CodeMap<'_>, view_row: usize) -> Found<TreeRow> {
   let x86 = x86_frame(ix.isa);
   let (frame_reg, frame) = x86.ok_or("rows made of nodes are only looked up on x86")?;
   let texts = ix.text(ID_OF_MEMBER);
   let row = users(ix, &texts).filter(|func| func.start != view_row);
   let code = Code::new(ix, row.one("a member's row made of nodes")?.plain_steps());
   let id = id_of_node_row(ix.isa, &code, &texts)?;
   let call = adds_node_row(ix.isa, &code)?;
   let add = call.step.at;
   let base = match call.reg(frame_reg) {
      _ if !hookable(ix, call.step) => {
         return Err(format!("nothing fits over adding the name at {add:#x}"));
      },
      Val::Stack(base) => base,
      _ => {
         return Err(format!("no frame is known at the node name add {add:#x}"));
      },
   };
   let id = usize::try_from(id - base);
   let id = id.map_err(|_| "the id of a node row lies below its frame")?;
   Ok(TreeRow { add, frame, id })
}

fn id_of_node_row(isa: Isa, code: &Code, texts: &[usize]) -> Found<isize> {
   const ARGS: usize = 6;
   let template = code
      .names(texts)
      .ok_or("the id of a node row is never formatted")?
      .at;
   let is_call = |step: &Step| step.op.callee().is_some();
   let steps = &code.body.steps;
   let call = steps[template..].iter().position(is_call);
   let call = template + call.ok_or("a row made of nodes writes no text")?;
   let near = template.saturating_sub(NEAR);
   let before = steps[near..template].iter().rposition(is_call);
   let start = before.map_or(near, |last| near + last + 1);
   let setup = &steps[start..call];
   let handed = (0..ARGS).filter_map(|index| {
      let reg = isa.arg(index)?;
      let set = code.body.line(start + newest_write(setup, reg)?)?;
      let (into, slot) = code.loads(set)?;
      (into == reg).then_some(slot)
   });
   let stored = (start..call).filter_map(|at| {
      let line = code.body.line(at)?;
      let (value, _) = line.op().stores_word()?;
      match line.reg(value) {
         Val::Parked { slot, shift_by: 0 } => Some(slot),
         _ => None,
      }
   });
   handed.chain(stored).agreed("slot of a node row's id")
}

fn adds_node_row(isa: Isa, code: &Code) -> Found<Line<'_>> {
   const STYLE_FOR_NAME: Val = Val::Imm(19);
   let (first, second) = (isa.takes(0)?, isa.takes(1)?);
   let styled = code
      .body
      .calls()
      .filter(|(line, _)| line.arg(1) == STYLE_FOR_NAME);
   let (styled, _) = styled.single("style of a node's name")?;
   let mut held = RegSet::of(isa.ret());
   let mut spills = Vec::new();
   for line in code.body.after(styled.at).take(CHILD_SPAN - 1) {
      if line.op().callee().is_some() {
         let returns = held.has(first);
         if !returns && held.has(second) {
            return Ok(line);
         }
         held.lose(isa, line.step);
         if returns {
            held.add(isa.ret());
         }
         continue;
      }
      let spilled = code.stores(line).filter(|&(value, _)| held.has(value));
      spills.extend(spilled.map(|(_, slot)| slot));
      held.pass(isa, line.step);
      if let Some((reg, slot)) = code.loads(line)
         && spills.contains(&slot)
      {
         held.add(reg);
      }
   }
   Err("no call adds the name of a node".to_owned())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
   Word(Reg),
   Vector(usize),
}

struct Copied {
   stores: bool,
   held:   Held,
   place:  Place,
}

impl Copied {
   fn by(ix: &CodeMap<'_>, step: &Step) -> Option<Self> {
      const VECTOR: u8 = 16;
      let (stores, held, place) = match step.op {
         Op::VecLoad { reg, .. } | Op::LoadWidePair { regs: [reg, _], .. } => {
            (false, Held::Vector(usize::from(reg)), step.op.vectors()?.2)
         },
         Op::VecStore { value, .. }
         | Op::StoreWidePair {
            values: [value, _], ..
         } => (true, Held::Vector(usize::from(value)), step.op.vectors()?.2),
         op => {
            if let Some((reg, from)) = op.loads_word() {
               (false, Held::Word(reg), from)
            } else if let Some((value, into)) = op.stores_word() {
               (true, Held::Word(value), into)
            } else if matches!(
               step.native,
               Native::X86(Mnemonic::Movaps | Mnemonic::Movups)
            ) {
               let insn = ix.x86(step)?;
               let touch = ix.touches(step).into_iter().lone()?;
               let vector = if touch.writes {
                  insn.op1_register()
               } else {
                  insn.op0_register()
               };
               (touch.writes, Held::Vector(vector.number()), touch.place)
            } else {
               return None;
            }
         },
      };
      let is_whole = matches!(held, Held::Word(_)) || place.size == VECTOR;
      is_whole.then_some(Self {
         stores,
         held,
         place,
      })
   }
}

fn where_it_returns(
   ix: &CodeMap<'_>,
   code: &Code,
   mut within: std::ops::Range<usize>,
   mut slot: isize,
) -> Option<usize> {
   let out = ix.isa.slot()?;
   for was_copied in [false, true] {
      let before = |within: &std::ops::Range<usize>| {
         code.body.lines().take(within.end).skip(within.start).rev()
      };
      let written = before(&within).find(|&line| {
         let into = line.op().store().map(|(_, into)| into);
         let vector = || Copied::by(ix, line.step).filter(|copied| copied.stores);
         let into = into.or_else(|| Some(vector()?.place));
         flow::calls(line.step) && code.passed(line, out) == Some(slot)
            || into.is_some_and(|into| code.slot(line, into) == Some(slot))
      })?;
      if flow::calls(written.step) {
         return Some(written.at);
      }
      let stored = Copied::by(ix, written.step).filter(|_| !was_copied)?;
      within.end = written.at;
      let (loaded, source) = before(&within).find_map(|line| {
         let copied = Copied::by(ix, line.step)?;
         let loads = !copied.stores && copied.held == stored.held;
         Some((line.at, code.slot(line, copied.place).filter(|_| loads)?))
      })?;
      (within.end, slot) = (loaded, source);
   }
   None
}

pub(crate) fn has_same_code(ix: &CodeMap<'_>, first: usize, second: usize) -> bool {
   matches!(ix.isa, Isa::X86_64 { .. }) && same_body(ix, first, second)
}

pub(crate) fn same_body(ix: &CodeMap<'_>, first: usize, second: usize) -> bool {
   const LONGEST: usize = 0x100;
   #[derive(PartialEq, Eq)]
   enum Shape<'code> {
      Within(usize),
      Known(Op),
      Insn(Option<Instruction>),
      Word(Option<&'code [u8]>),
   }
   let shapes = |start: usize| {
      let func = ix.func(start).ok()?;
      let steps = func.head(LONGEST);
      let end = steps.iter().position(|step| step.op == Op::Ret)?;
      let shapes = steps[..end].iter().map(|step| {
         match step.op {
            Op::Fork(target) | Op::Jump(target) if func.holds(target) => {
               Shape::Within(target - func.start)
            },
            Op::Other if matches!(ix.isa, Isa::X86_64 { .. }) => Shape::Insn(decode(ix, step)),
            Op::Other => Shape::Word(ix.image.read(step.at, usize::from(step.len))),
            op => Shape::Known(op),
         }
      });
      Some(shapes.collect::<Vec<_>>())
   };
   shapes(first).is_some_and(|shape| Some(shape) == shapes(second))
}

pub(crate) fn decode(ix: &CodeMap<'_>, step: &Step) -> Option<Instruction> {
   ix.x86(step).filter(|insn| !insn.is_invalid())
}

pub(crate) fn hookable(ix: &CodeMap<'_>, step: &Step) -> bool {
   matches!(
      (ix.bytes(step.at), step.len),
      (Some([0xE8, _]), 5) | (Some([0xFF, 0x15]), 6)
   )
}

const fn x86_frame(isa: Isa) -> Option<(Reg, Frame)> {
   const RSP: Reg = 4;
   const RBP: Reg = 5;
   match isa {
      Isa::X86_64 { win64: true } => Some((RBP, Frame::Reg(Register::RBP))),
      Isa::X86_64 { win64: false } => Some((RSP, Frame::Stack)),
      Isa::Aarch64 => None,
   }
}

pub fn line_in_list(ix: &CodeMap<'_>) -> Found<usize> {
   const NAMES: [&[u8]; 2] = [
      b"leyline::gpui_fields::ListRow",
      b"mana_html::gpui_fields::ListRow",
   ];
   const LEAST: usize = 4;
   let uses = NAMES.into_iter().flat_map(|name| ix.text_uses(name));
   let builders = uses.filter_map(|site| Some(ix.function(site)?.start));
   builders.leading("build of a list row", LEAST)
}
