use std::collections::{
   BTreeMap,
   BTreeSet,
   HashMap,
   HashSet,
};

use iced_x86::Mnemonic;
use phoenix_hook::{
   arm64::Insn,
   image::Format,
};

use crate::{
   Found,
   index::{
      Body,
      Func,
      Index,
      Isa,
      Line,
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
      last_write,
   },
   layout,
   locate::hosted_type,
   pick::Pick,
};

const RICH_TEXT_STATE: &[u8] = b"mana_gpui::components::rich_text::state::RichTextState";

#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub struct TextFields {
   pub line:      Field,
   pub area:      Field,
   pub rows:      Option<usize>,
   pub hint:      Hint,
   pub state:     FieldState,
   pub weak:      WeakEntity,
   pub write:     WriteText,
   pub free_text: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Field {
   pub state:  usize,
   pub make:   usize,
   pub finish: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct FieldState {
   pub entities: usize,
   pub find:     usize,
   pub read:     usize,
   pub waiting:  usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct WeakEntity {
   pub make:   usize,
   pub at:     usize,
   pub let_go: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct WriteText {
   pub update: usize,
   pub set:    usize,
   pub takes:  ValueArg,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ValueArg {
   Borrowed,
   Windowless,
   Promoted,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum Hint {
   State([usize; 2]),
   Element { line: usize, area: usize },
}

pub fn text_fields(ix: &Index<'_>) -> Found<TextFields> {
   let states = States::find(ix)?;
   let single = NewEntity::around(ix, states.single, states.inner)
      .ok_or("cx.new(FieldState::new) not found")?;
   let multi = NewEntity::around(ix, states.multi, states.inner)
      .ok_or("cx.new(FieldState::new_multiline) not found")?;
   if (single.copy, single.weak) != (multi.copy, multi.weak) {
      return Err("a single line and many lines are made with different helpers".to_owned());
   }
   let rich = rich_text_users(ix);
   let (entities, find) = entity_map(ix)?;
   let (read, set) = pick_text_get(ix, &rich, find)?;
   let takes = value_arg(ix, &ix.func(set.func)?)
      .ok_or_else(|| format!("FieldState::set_value {:#x} takes no known text", set.func))?;
   let (line_finish, line_bytes) = into_any(ix, "text_input::TextInput")?;
   let (area_finish, area_bytes) = into_any(ix, "text_area::TextArea")?;
   let hosted = hosted_news(ix, single.copy);
   let new_of_size = |bytes: usize, what: &str| {
      let fitting = hosted.iter().filter(|new| {
         let fills = new.extent <= bytes && bytes - new.extent < 8;
         fills && new.entity + layout::ENTITY <= bytes
      });
      let fitting = fitting.map(|new| (new.func, new.entity));
      fitting.agreed(what).map(|(func, _)| func)
   };
   let line = Field {
      state:  single.func,
      make:   new_of_size(line_bytes, "hosted TextInput::new")?,
      finish: line_finish,
   };
   let area = Field {
      state:  multi.func,
      make:   new_of_size(area_bytes, "hosted TextArea::new")?,
      finish: area_finish,
   };
   Ok(TextFields {
      line,
      area,
      rows: optional_rows(&ix.func(area.make)?, area_bytes),
      hint: hint(ix, states.cleared, set.waiting, [line_bytes, area_bytes])?,
      state: FieldState {
         entities,
         find,
         read,
         waiting: set.waiting,
      },
      weak: single.weak,
      write: WriteText {
         update: set.update,
         set: set.func,
         takes,
      },
      free_text: set.free_text,
   })
}

fn optional_rows(new: &Func<'_>, size: usize) -> Option<usize> {
   let isa = new.index().isa;
   let steps = new.steps();
   let stores = steps.iter().filter_map(|step| step.op.store());
   let bytes =
      stores.filter(|&(value, into)| into.size == 1 && into.base != isa.sp() && isa.is_zero(value));
   let zeroed = bytes.filter_map(|(_, into)| into.field());
   let zeroed = zeroed.collect::<BTreeSet<_>>();
   let rows = zeroed
      .iter()
      .filter(|&rows| zeroed.contains(&(rows + 2)) && rows + 4 <= size);
   rows.copied().lone()
}

fn up_to_return(mut steps: Vec<Step>) -> Vec<Step> {
   let end = steps.iter().position(|step| step.op == Op::Ret);
   steps.truncate(end.unwrap_or(steps.len()));
   steps
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct States {
   single:  usize,
   multi:   usize,
   inner:   usize,
   cleared: [usize; 3],
}

impl States {
   fn find(ix: &Index<'_>) -> Found<Self> {
      const THUNK: usize = 10;
      let mut thunks = BTreeMap::<usize, [Option<usize>; 2]>::new();
      for thunk in ix.heads(THUNK, |head| state_thunk(ix.isa, head).is_some()) {
         if let Some((multiline, inner)) = state_thunk(ix.isa, &thunk.head(THUNK)) {
            let kinds = thunks.entry(inner).or_default();
            kinds[usize::from(multiline)].get_or_insert(thunk.start);
         }
      }
      let states = thunks.into_iter().filter_map(|(inner, [single, multi])| {
         Some(Self {
            single: single?,
            multi: multi?,
            inner,
            cleared: cleared_slots(ix, inner)?,
         })
      });
      states.agreed("FieldState::new behind two thunks")
   }
}

fn state_thunk(isa: Isa, head: &[Step]) -> Option<(bool, usize)> {
   let flag = isa.arg(1)?;
   let passed = [
      (isa.arg(2)?, isa.slot_arg(0)?),
      (isa.arg(3)?, isa.slot_arg(1)?),
   ];
   let end = head.iter().position(|step| step.op.goes_to().is_some())?;
   let setup = &head[..end];
   let moves = |(dst, src)| setup.iter().any(|step| step.op == Op::Move { dst, src });
   let mut constants = setup.iter().rev().filter_map(|step| step.op.constant());
   let multiline = match constants.find(|&(reg, _)| reg == flag)? {
      (_, 0) => false,
      (_, 1) => true,
      _ => return None,
   };
   let inner = head[end].op.goes_to()?;
   passed.into_iter().all(moves).then_some((multiline, inner))
}

fn cleared_slots(ix: &Index<'_>, inner: usize) -> Option<[usize; 3]> {
   let last_three = |steps: &[Step]| {
      let stores = none_stores(ix, steps);
      let &[.., (a, first), (b, second), (c, third)] = &stores[..] else {
         return None;
      };
      (a == b && b == c).then_some([first, second, third])
   };
   let steps = up_to_return(ix.func(inner).ok()?.steps());
   last_three(&steps).or_else(|| {
      let mut callees = steps.iter().rev().filter_map(|step| step.op.callee());
      callees.find_map(|callee| last_three(&up_to_return(ix.func(callee).ok()?.steps())))
   })
}

fn none_stores(ix: &Index<'_>, steps: &[Step]) -> Vec<(Reg, usize)> {
   const NONE: u64 = 0xFF;
   let sp = ix.isa.sp();
   let body = Body::new(ix, steps.to_vec());
   let mut inner = HashMap::<Reg, (Reg, isize)>::new();
   let mut found = Vec::new();
   for line in body.lines() {
      if let Some((value, into)) = line.op().store()
         && into.size == 1
         && line.number(value) == Some(NONE)
      {
         let at = match inner.get(&into.base) {
            Some(&(base, by)) => Some((base, by + into.offset)),
            None => Some((into.base, into.offset)).filter(|&(base, at)| base != sp && at != 0),
         };
         found.extend(at.and_then(|(base, at)| Some((base, usize::try_from(at).ok()?))));
      }
      inner.retain(|&reg, (base, _)| !line.step.sets(reg) && !line.step.sets(*base));
      match line.op() {
         Op::Offset { reg, base, offset } if base != sp && base != reg => {
            inner.insert(reg, (base, offset));
         },
         _ => {},
      }
   }
   found
}

#[derive(Clone, Copy)]
struct NewEntity {
   func: usize,
   copy: usize,
   weak: WeakEntity,
}

impl NewEntity {
   fn around(ix: &Index<'_>, ctor: usize, inner: usize) -> Option<Self> {
      const UNSHARED: usize = 0x260;
      let is_arm = ix.isa == Isa::Aarch64;
      let most = match ix.image.format {
         Format::Pe if is_arm => 0x200,
         _ if is_arm => 0x160,
         _ => UNSHARED,
      };
      let callers = ix.func(ctor).ok()?.flat_callers();
      let smallest = |most: usize, whole: bool| {
         let fitting = callers.iter().filter(|func| {
            let steps = func.steps();
            let ret = steps.iter().find(|step| step.op == Op::Ret && !whole);
            ret.map_or(func.end, Step::end) - func.start <= most
         });
         let news = fitting.filter_map(|func| Self::read(ix, func, [ctor, inner]));
         news
            .min_by_key(|(calls, new)| (*calls, new.func))
            .map(|(_, new)| new)
      };
      smallest(most, is_arm).or_else(|| smallest(UNSHARED, false))
   }

   fn read(ix: &Index<'_>, func: &Func<'_>, ctors: [usize; 2]) -> Option<(usize, Self)> {
      const HEAD: usize = 24;
      let [app, window, third] = [0, 1, 2].map(|index| ix.isa.slot_arg(index));
      let (app, window, third) = (app?, window?, third?);
      let steps = up_to_return(func.flat_steps());
      let head = &steps[..steps.len().min(HEAD)];
      let keeps_window = head
         .iter()
         .any(|step| matches!(step.op, Op::Move { src, .. } if src == window));
      if !keeps_window || !bumps(ix, head, app) || takes(ix.isa, &steps, third) {
         return None;
      }
      let leaves = steps.iter().filter_map(|step| {
         match step.op {
            Op::Jump(target) if func.holds(target) => None,
            op => op.goes_to(),
         }
      });
      let calls = leaves.collect::<Vec<_>>();
      let made = calls.iter().position(|callee| ctors.contains(callee))?;
      let downgrade = calls[made.checked_sub(1)?];
      let new = Self {
         func: func.start,
         copy: calls[made.checked_sub(3)?],
         weak: WeakEntity {
            make:   downgrade,
            let_go: *calls.get(made + 1)?,
            at:     weak_offset(ix, downgrade)?,
         },
      };
      Some((calls.len(), new))
   }
}

fn takes(isa: Isa, steps: &[Step], arg: Reg) -> bool {
   let is_lost = isa.caller_saved() & 1 << arg != 0;
   let ends = |step: &&Step| step.sets(arg) || is_lost && step.op.callee().is_some();
   let live = steps.iter().take_while(|step| !ends(step));
   let mut ops = live.map(|step| step.op);
   ops.any(|op| {
      let stored = op.stores().any(|(value, _)| value == Value::Reg(arg));
      match op {
         Op::Move { src, .. } => src == arg,
         Op::Offset { .. }
         | Op::Load { .. }
         | Op::LoadPair { .. }
         | Op::Store { .. }
         | Op::StorePair { .. } => stored || op.base() == Some(arg),
         _ => false,
      }
   })
}

pub(crate) fn bumps(ix: &Index<'_>, steps: &[Step], app: Reg) -> bool {
   const HELPER: usize = 48;
   if counts_up(ix, steps, app) {
      return true;
   }
   let first = steps.iter().find_map(|step| step.op.callee());
   let helper = first.and_then(|callee| ix.func(callee).ok());
   helper.is_some_and(|func| func.size() <= HELPER && counts_up(ix, &func.steps(), app))
}

fn counts_up(ix: &Index<'_>, steps: &[Step], app: Reg) -> bool {
   const COUNTERS: isize = 0x100;
   const REACH: usize = 6;
   let is_counter =
      |place: &Place| place.base == app && place.size == 8 && place.offset >= COUNTERS;
   steps.iter().enumerate().any(|(at, step)| {
      if matches!(step.native, Native::X86(Mnemonic::Inc)) {
         return ix.changed(step).as_ref().is_some_and(is_counter);
      }
      let Some((reg, counter)) = step.op.load().filter(|(_, from)| is_counter(from)) else {
         return false;
      };
      let rest = &steps[at + 1..];
      let next = rest.iter().take(REACH).position(|step| step.sets(reg));
      let Some([before @ .., add, store]) = next.and_then(|add| rest.get(..add + 2)) else {
         return false;
      };
      let plus_one = Op::Offset {
         reg,
         base: reg,
         offset: 1,
      };
      add.op == plus_one
         && store.op.store() == Some((Value::Reg(reg), counter))
         && last_write(before, app).is_none()
   })
}

fn weak_offset(ix: &Index<'_>, downgrade: usize) -> Option<usize> {
   const LOADS: usize = 8;
   const REACH: usize = 5;
   let entity = ix.isa.slot_arg(0)?;
   let head = ix.func(downgrade).ok()?.head(LOADS + REACH);
   let mut loads = head.iter().take(LOADS).enumerate();
   loads.find_map(|(at, step)| {
      let (reg, weak) = step.op.load()?;
      let dangling = Op::Cmp {
         reg,
         value: u64::MAX,
      };
      let next = head[at + 1..].iter().take(REACH);
      let mut next = next.take_while(|step| !step.sets(reg));
      let is_weak = weak == Place::word(entity, weak.offset);
      let offset = weak.field().filter(|offset| offset + 8 <= layout::ENTITY)?;
      (is_weak && next.any(|step| step.op == dangling)).then_some(offset)
   })
}

fn rich_text_users<'ix>(ix: &'ix Index<'ix>) -> Vec<Func<'ix>> {
   let texts = ix.text(RICH_TEXT_STATE).into_iter();
   let loaders = texts.flat_map(|text| ix.flat_loaders(text..text + 1));
   let users = ix.funcs(loaders.map(|func| func.start));
   users.into_iter().collect()
}

pub(crate) fn entity_map(ix: &Index<'_>) -> Found<(usize, usize)> {
   let getters = text_getters(ix, &rich_text_users(ix)).into_iter();
   getters
      .filter_map(|(_, getter)| entity_map_call(ix, getter))
      .agreed("App entity map")
}

fn pick_text_get(ix: &Index<'_>, rich: &[Func<'_>], find: usize) -> Found<(usize, SetValue)> {
   let getters = text_getters(ix, rich);
   let with_setter = |read: usize| SetValue::pick(ix, rich, read, find).map(|set| (read, set));
   match getters.iter().copied().ahead("FieldState text_get", 2) {
      Ok(read) => with_setter(read),
      Err(err) => {
         let set = getters
            .iter()
            .filter_map(|&(_, read)| with_setter(read).ok());
         set.single("text_get behind a set_value")
            .map_err(|set| format!("{err}, {set}"))
      },
   }
}

fn text_getters(ix: &Index<'_>, rich: &[Func<'_>]) -> Vec<(usize, usize)> {
   const USERS: usize = 3;
   let members = rich.iter().map(|func| func.start).collect::<HashSet<_>>();
   let called = rich.iter().flat_map(|func| {
      let callees = func.calls().into_iter().settled().into_iter();
      callees.filter(|callee| *callee != func.start && members.contains(callee))
   });
   let called = called.tally().into_iter();
   let shared = called.take_while(|&(users, _)| users >= USERS);
   shared
      .filter(|&(_, getter)| entity_map_call(ix, getter).is_some())
      .collect()
}

fn entity_map_call(ix: &Index<'_>, getter: usize) -> Option<(usize, usize)> {
   const HEAD: usize = 16;
   const REACH: usize = 4;
   const LAST: usize = 0x100;
   let isa = ix.isa;
   let (map, id, app, slot) = (isa.arg(0)?, isa.arg(1)?, isa.slot_arg(1)?, isa.slot()?);
   let mut head = ix.func(getter).ok()?.flat_steps();
   head.truncate(HEAD);
   let kept = |reg: Reg| isa.caller_saved() & 1 << reg == 0;
   let keeps_slot = head
      .iter()
      .any(|step| matches!(step.op, Op::Move { dst, src } if src == slot && kept(dst)));
   if !keeps_slot {
      return None;
   }
   head.iter().enumerate().find_map(|(at, step)| {
      let Op::Offset { reg, base, offset } = step.op else {
         return None;
      };
      let entities = usize::try_from(offset).ok().filter(|&at| at < LAST)?;
      let next = &head[at + 1..];
      let decides = |step: &Step| step.op.callee().is_some() || step.sets(map);
      let call = next.iter().take(REACH).position(decides)?;
      let mut between = next[..call].iter();
      let sets_id = between.any(|step| matches!(step.op, Op::Move { dst, .. } if dst == id));
      let get = next[call].op.callee()?;
      (sets_id && (reg, base) == (map, app)).then_some((entities, get))
   })
}

#[derive(Clone, Copy)]
struct SetValue {
   func:      usize,
   waiting:   usize,
   update:    usize,
   free_text: usize,
}

impl SetValue {
   fn pick(ix: &Index<'_>, rich: &[Func<'_>], read: usize, find: usize) -> Found<Self> {
      let reads = ix.func(read)?.calls();
      let follows_get = |func: &&Func<'_>| {
         match func.calls()[..] {
            [first, second, _, _, ..] => first != find && second == read && reads.contains(&first),
            _ => false,
         }
      };
      let setters = rich.iter().filter(follows_get);
      let setters = setters.filter_map(|func| Self::read(ix, func));
      let (inline, outlined): (Vec<_>, Vec<_>) = setters.partition(|&(inline, _)| inline);
      let mut setters = inline.into_iter().chain(outlined).map(|(_, set)| set);
      let first = setters
         .next()
         .ok_or("FieldState::set_value matched 0 functions")?;
      let same = |other: Self| other.update == first.update;
      if !setters.all(same) {
         return Err("functions like FieldState::set_value update differently".to_owned());
      }
      Ok(first)
   }

   fn read(ix: &Index<'_>, func: &Func<'_>) -> Option<(bool, Self)> {
      const REACH: usize = 5;
      let steps = func.flat_steps();
      let cleared = none_stores(ix, &steps).into_iter().settled();
      let (_, waiting) = cleared.into_iter().lone()?;
      let names_state =
         |(line, _): &(Line<'_>, usize)| line.arg(3) == Val::Imm(RICH_TEXT_STATE.len() as u64);
      let body = Body::new(ix, steps);
      let (_, update) = body.calls().find(names_state)?;
      let fences = body.lines().filter(|line| releases(line.step));
      let inline = fences
         .map(|fence| body.after(fence.at).take(REACH))
         .find_map(|mut next| next.find_map(|line| line.op().callee()));
      let outlined = || {
         let mut callees = func.calls().into_iter();
         callees.find_map(|callee| outlined_drop(ix, callee))
      };
      Some((inline.is_some(), Self {
         func: func.start,
         waiting,
         update,
         free_text: inline.or_else(outlined)?,
      }))
   }
}

fn releases(step: &Step) -> bool {
   const DMB_ISHLD: Insn = Insn::Other(0xD503_39BF);
   match step.native {
      Native::Arm64(insn) => insn == DMB_ISHLD,
      Native::X86(_) => matches!(step.op, Op::Atomic { .. }),
      Native::Thumb(_) => false,
   }
}

fn outlined_drop(ix: &Index<'_>, drop: usize) -> Option<usize> {
   const DROP: usize = 0x60;
   const THUNK: usize = 0x20;
   let tail = |func: &Func<'_>, steps: &[Step]| {
      steps.iter().find_map(|step| {
         match step.op {
            Op::Jump(target) if !func.holds(target) => Some(target),
            _ => None,
         }
      })
   };
   let releasing = |drop: usize| {
      let func = ix.func(drop).ok().filter(|func| func.size() <= DROP)?;
      let steps = func.flat_steps();
      tail(&func, &steps).filter(|_| steps.iter().any(releases))
   };
   releasing(drop).or_else(|| {
      let thunk = ix.func(drop).ok().filter(|func| func.size() <= THUNK)?;
      releasing(tail(&thunk, &thunk.steps())?)
   })
}

fn value_arg(ix: &Index<'_>, set_value: &Func<'_>) -> Option<ValueArg> {
   const HEAD: usize = 32;
   let isa = ix.isa;
   let mut steps = set_value.flat_steps();
   steps.truncate(HEAD);
   let along = |index: usize| Some(RegSet::along(isa, &steps, isa.arg(index)?));
   let reads = |held: &[RegSet], offset: isize| {
      let mut loads = steps
         .iter()
         .zip(held)
         .flat_map(|(step, held)| step.op.loads().map(move |(_, from)| (from, held)));
      loads.any(|(from, held)| held.has(from.base) && from == Place::word(from.base, offset))
   };
   let text = along(1)?;
   let reads_string = reads(&text, 8) && reads(&text, 16);
   for (context, taken) in [(3, ValueArg::Borrowed), (2, ValueArg::Windowless)] {
      if reads_string && reads(&along(context)?, 0) {
         return Some(taken);
      }
   }
   let call = steps.iter().position(|step| step.op.callee().is_some())?;
   let (len, context) = (along(2)?, along(4)?);
   let passes = text[call].has(isa.arg(0)?) && len[call].has(isa.arg(1)?);
   (passes && reads(&context, 0)).then_some(ValueArg::Promoted)
}

pub(crate) fn into_any(ix: &Index<'_>, hosted: &str) -> Found<(usize, usize)> {
   boxed(ix, &hosted_type(ix, hosted), hosted)
}

pub(crate) fn boxed(ix: &Index<'_>, names: &[usize], what: &str) -> Found<(usize, usize)> {
   const SMALL: usize = 0x100;
   const REACH: usize = 3;
   const SIZES: std::ops::Range<usize> = 0x40..0x2000;
   let len = ix.isa.takes(2)?;
   let copied = |func: &Func<'_>| {
      let steps = func.flat_steps();
      let lens = steps.iter().enumerate().filter_map(|(at, step)| {
         let (_, size) = step.op.constant().filter(|&(reg, _)| reg == len)?;
         let mut next = steps[at + 1..].iter().take(REACH);
         let size = usize::try_from(size).ok();
         size.filter(|size| SIZES.contains(size) && next.any(flow::calls))
      });
      lens.settled().into_iter().lone()
   };
   let users = names.iter().flat_map(|&name| ix.loaders(name..name + 1));
   let boxes = users
      .filter(|func| func.size() <= SMALL)
      .filter_map(|func| Some((func.start, copied(&func)?)));
   let (func, size) = boxes.agreed(what)?;
   if size <= layout::SCRATCH_CAP {
      return Ok((func, size));
   }
   Err(format!(
      "{what} takes {size:#x} bytes, more than the {:#x} set aside",
      layout::SCRATCH_CAP
   ))
}

fn hint(ix: &Index<'_>, cleared: [usize; 3], waiting: usize, sizes: [usize; 2]) -> Found<Hint> {
   let others = cleared.into_iter().filter(|&slot| slot != waiting);
   if let [first, second] = others.collect::<Vec<_>>()[..] {
      return Ok(Hint::State([first, second]));
   }
   match sizes.map(|size| placeholder_slot(ix, size)) {
      [Some(line), Some(area)] => Ok(Hint::Element { line, area }),
      elements => {
         Err(format!(
            "neither a new state ({cleared:x?}, pending {waiting:#x}) nor its elements \
             ({elements:x?}) keep a placeholder"
         ))
      },
   }
}

fn placeholder_slot(ix: &Index<'_>, size: usize) -> Option<usize> {
   const KEYS: [(&[u8], isize); 2] = [(b"_PLACEHOLDER", 1), (b"_LABEL", -1)];
   const CALLS: usize = 3;
   let mut slots = HashMap::<usize, Option<usize>>::new();
   let mut counted = HashSet::new();
   let mut votes = HashMap::<usize, isize>::new();
   for (key, vote) in KEYS {
      for site in key_sites(ix, key) {
         let Some(func) = ix.function(site) else {
            continue;
         };
         let steps = func.flat_steps();
         let after = steps.iter().skip_while(|step| step.at != site);
         let mut calls = after
            .filter_map(|step| Some((step.at, step.op.callee()?)))
            .take(CALLS);
         let filled = calls.find_map(|(call, builder)| {
            let slot = slots
               .entry(builder)
               .or_insert_with(|| builder_slot(ix, builder, size));
            Some((call, (*slot)?))
         });
         if let Some((_, slot)) = filled.filter(|&(call, _)| counted.insert(call)) {
            *votes.entry(slot).or_default() += vote;
         }
      }
   }
   let votes = votes
      .into_iter()
      .filter_map(|(slot, votes)| Some((usize::try_from(votes).ok()?, slot)));
   votes.ahead("placeholder slot", 2).ok()
}

fn key_sites(ix: &Index<'_>, key: &[u8]) -> Vec<usize> {
   const LONGEST: usize = 0x100;
   let ends = ix.text(key).into_iter();
   let sites = ends.flat_map(|end| {
      let loads = ix.loads_of(end.saturating_sub(LONGEST)..end + 1);
      let nearest = loads.iter().map(|&(_, target)| target).max();
      let loads = loads.into_iter();
      loads.filter_map(move |(site, target)| (Some(target) == nearest).then_some(site))
   });
   sites.collect()
}

fn builder_slot(ix: &Index<'_>, builder: usize, size: usize) -> Option<usize> {
   const LONGEST: usize = 0x100;
   const SHARED_STRING: usize = 0x18;
   let func = ix.func(builder).ok()?;
   let leaves = |step: &Step| {
      match step.op {
         Op::Ret => true,
         Op::Jump(target) => !func.holds(target),
         _ => false,
      }
   };
   let steps = func.steps();
   let end = steps.iter().find(|step| leaves(step));
   if end.map_or(func.end, |step| step.at) - func.start > LONGEST {
      return None;
   }
   let mut steps = func.flat_steps();
   let end = steps.iter().position(leaves).unwrap_or(steps.len());
   steps.truncate(end);
   let mut constants = steps.iter().filter_map(|step| step.op.constant());
   let copies = constants.any(|(_, value)| value == size as u64);
   let slots = steps.iter().filter_map(|step| {
      match step.op {
         Op::Offset { base, offset, .. } if base != ix.isa.sp() => usize::try_from(offset).ok(),
         _ => None,
      }
   });
   let slots = slots.filter(|&slot| slot > 0 && slot + SHARED_STRING <= size);
   slots
      .agreed("placeholder a builder fills")
      .ok()
      .filter(|_| copies)
}

struct HostedNew {
   func:   usize,
   entity: usize,
   extent: usize,
}

fn hosted_news(ix: &Index<'_>, entity_clone: usize) -> Vec<HostedNew> {
   let sites = ix.call_sites(entity_clone).into_iter();
   sites.filter_map(|site| HostedNew::read(ix, site)).collect()
}

impl HostedNew {
   fn read(ix: &Index<'_>, clones: usize) -> Option<Self> {
      const LEAD: usize = 0x20;
      const LONGEST: usize = 320;
      const SETUP: usize = 3;
      let out = ix.isa.slot()?;
      let func = ix.function(clones)?;
      if clones - func.start > LEAD || func.size() > LONGEST {
         return None;
      }
      let body = Body::given(ix, up_to_return(func.steps()), &[(out, 0)]);
      let call = body.find(clones)?;
      let setup = &body.steps[call.saturating_sub(SETUP)..call];
      let (base, offset) = setup.iter().rev().find_map(|step| {
         match step.op {
            Op::Offset { reg, base, offset } if reg == out => Some((base, offset)),
            Op::Move { dst, src } if dst == out => Some((src, 0)),
            _ => None,
         }
      })?;
      let written = |line: Line<'_>| {
         let touched = ix.touches(line.step).into_iter();
         let written = touched.filter(|touch| touch.writes);
         let inside =
            written.filter_map(|touch| Some((line.in_given(touch.place)?, touch.place.size)));
         inside.collect::<Vec<_>>()
      };
      let entity = if base == out {
         offset
      } else if base == ix.isa.sp() {
         let moves = body.after(call).filter_map(|line| {
            let first = written(line).first().copied();
            first.filter(|&(_, size)| size == 16)
         });
         let mut moves = moves.map(|(at, _)| at);
         let first = moves.next()?;
         let second = moves.next();
         second
            .filter(|second| second + 16 == first)
            .unwrap_or(first)
      } else {
         return None;
      };
      let ends = body.lines().flat_map(written);
      let ends = ends.filter_map(|(at, size)| Some(usize::try_from(at).ok()? + usize::from(size)));
      Some(Self {
         func:   func.start,
         entity: usize::try_from(entity).ok()?,
         extent: ends.max()?,
      })
   }
}
