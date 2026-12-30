use std::{
   collections::{
      BTreeMap,
      HashSet,
   },
   ops::Range,
};

use super::{
   push::{
      any_calls,
      copied_item,
      grower,
      inlined_push,
   },
   submenu,
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Line,
      Op,
      Reg,
      RegSet,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   layout::SCRATCH_BYTES,
   locate::parts::Boxed,
   pick::Pick,
};

const FIELDS: Range<isize> = 0x20..0x400;
const LARGEST_TAG: u64 = 0x10;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct MenuShape {
   pub bytes:  usize,
   pub entry:  Boxed,
   pub action: u64,
   pub click:  ClickSlot,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ClickSlot {
   pub at:   usize,
   pub kind: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct MenuOnMessage {
   pub build:   usize,
   pub about:   MenuSubject,
   pub calls:   ItemCalls,
   pub divider: Option<u64>,
   pub item:    MenuShape,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct MenuSubject {
   pub message: usize,
   pub id:      usize,
   pub channel: usize,
   pub home:    usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ItemCalls {
   pub make:  usize,
   pub id:    usize,
   pub icon:  usize,
   pub color: Option<usize>,
   pub add:   usize,
}

pub fn menu_for_message(ix: &CodeMap<'_>) -> Found<MenuOnMessage> {
   let builders = ix.text_users(b"MessageContextMenu");
   let menus = builders
      .iter()
      .filter_map(|build| menu_built_from(ix, build).ok());
   let mut menus = menus.collect::<Vec<_>>();
   match (menus.pop(), menus.len()) {
      (Some(menu), 0) => Ok(menu),
      (Some(_), more) => Err(format!("{} functions build a message menu", more + 1)),
      (None, _) => {
         let biggest = builders.iter().max_by_key(|func| func.size());
         menu_built_from(ix, biggest.ok_or("the menu on messages is named nowhere")?)
      },
   }
}

fn offset(what: &str, at: Option<isize>) -> Found<usize> {
   at.and_then(|at| usize::try_from(at).ok())
      .ok_or_else(|| format!("the message menu shows no {what}"))
}

fn menu_built_from(ix: &CodeMap<'_>, build: &Func<'_>) -> Found<MenuOnMessage> {
   let body = build.flat_body();
   let input = Input::new(ix, &body)?;
   let cloned = input.cloned().or_else(|| input.boxed());
   let cloned = cloned.ok_or("the message menu clones no message")?;
   let channel_id = offset("channel id", input.channel_id())?;
   let after = &body.steps[cloned.at + 1..];
   let channel = passed_on(ix, after, cloned.held, LOOKUPS);

   let setters = Setters::find(ix, build, &body)?;
   let core = Core::voted(ix, &body)?;
   let push = ix.func(setters.vec_push)?;
   let layout = MenuShape {
      bytes:  copied_item(ix, &push).ok_or("the menu's push copies no item")?,
      entry:  Boxed {
         at:    core.props,
         bytes: core.props_size,
      },
      action: core.action_tag,
      click:  ClickSlot {
         at:   core.called_on_click,
         kind: core.called_on_click - 8,
      },
   };
   let end = layout.entry.at.checked_add(layout.entry.bytes);
   if end.is_none_or(|end| end > layout.bytes) || layout.bytes > SCRATCH_BYTES {
      return Err(format!("a menu item cannot be {layout:x?}"));
   }
   Ok(MenuOnMessage {
      build:   build.start,
      about:   MenuSubject {
         message: offset("message", Some(cloned.message))?,
         id:      channel_id + 8,
         channel: channel_id,
         home:    offset("channel of its message", channel)?,
      },
      calls:   ItemCalls {
         make:  core.props_new,
         id:    setters.with_id,
         icon:  setters.put_icon_on,
         color: setters.maker_with_color(ix, build, &body),
         add:   setters.vec_push,
      },
      divider: separator_kind(ix, &push, &layout),
      item:    layout,
   })
}

struct Cloned {
   message: isize,
   at:      usize,
   held:    Reg,
}

struct Input<'a> {
   ix:    &'a CodeMap<'a>,
   body:  &'a Body,
   given: Reg,
   holds: Vec<RegSet>,
}

impl<'a> Input<'a> {
   fn new(ix: &'a CodeMap<'a>, body: &'a Body) -> Found<Self> {
      const HEAD: usize = 64;
      let input = ix.isa.takes_after_slot(0)?;
      let head = &body.steps[..body.steps.len().min(HEAD)];
      Ok(Self {
         ix,
         body,
         given: input,
         holds: RegSet::along(ix.isa, head, input),
      })
   }

   fn head(&self) -> impl Iterator<Item = (usize, &'a Step, RegSet)> + '_ {
      let steps = self.body.steps.iter().zip(&self.holds).enumerate();
      steps.map(|(at, (step, holds))| (at, step, *holds))
   }

   fn call_after(&self, at: usize, reach: usize) -> Option<usize> {
      let mut after = self.body.after(at).take(reach);
      after
         .find(|line| flow::calls(line.step))
         .map(|line| line.at)
   }

   fn cloned(&self) -> Option<Cloned> {
      const REACH: usize = 3;
      let this = self.ix.isa.arg(0)?;
      self.head().find_map(|(at, step, holds)| {
         match step.op {
            Op::Offset { reg, base, disp }
               if reg == this && holds.has(base) && FIELDS.contains(&disp) =>
            {
               let call = self.call_after(at, REACH)?;
               Some(Cloned {
                  message: disp,
                  at:      call,
                  held:    self.ix.isa.ret(),
               })
            },
            _ => None,
         }
      })
   }

   fn boxed(&self) -> Option<Cloned> {
      const CALL: usize = 4;
      const COPY: usize = 11;
      let to = self.ix.isa.arg(0)?;
      self.head().find_map(|(at, step, holds)| {
         let (reg, from) = step.op.loads_word()?;
         if reg != self.given || !holds.has(from.base) || !FIELDS.contains(&from.disp) {
            return None;
         }
         let call = self.body.line(self.call_after(at, CALL)?)?;
         let slot = call.slot().stack()?;
         let copies = self.body.after(call.at).take(COPY);
         let copy = copies
            .filter_map(|line| line.copies(self.ix))
            .find(|copy| copy.from.stack() == Some(slot) && !matches!(copy.to, Val::Stack(_)))?;
         let between = &self.body.steps[call.at + 1..copy.at];
         let held = between.iter().rev().find_map(|step| {
            match step.op {
               Op::Move { dst, src } if dst == to => Some(src),
               _ => None,
            }
         })?;
         Some(Cloned {
            message: from.disp,
            at: copy.at,
            held,
         })
      })
   }

   fn channel_id(&self) -> Option<isize> {
      let loads = self.head().flat_map(|(_, step, holds)| {
         let words = step.op.loads().map(|(_, from)| from);
         words.filter(move |from| from.size == 8 && holds.has(from.base))
      });
      let loads = loads.map(|from| from.disp).filter(|at| FIELDS.contains(at));
      let loads = loads.collect::<Vec<_>>();
      loads.iter().find_map(|at| {
         let beside = loads.iter().find(|other| at.abs_diff(**other) == 8)?;
         Some(*at.min(beside))
      })
   }
}

const LOOKUPS: usize = 2;

fn passed_on(ix: &CodeMap<'_>, steps: &[Step], entry: Reg, lookups: usize) -> Option<isize> {
   const ARGS: Range<usize> = 0..4;
   let holds = RegSet::along(ix.isa, steps, entry);
   steps.iter().zip(holds).find_map(|(step, holds)| {
      let callee = step.op.callee()?;
      let mut args = ARGS.filter_map(|index| ix.isa.arg(index));
      args.find_map(|arg| {
         holds
            .has(arg)
            .then(|| looks_up_channel(ix, callee, arg, lookups))?
      })
   })
}

fn looks_up_channel(ix: &CodeMap<'_>, func: usize, entry: Reg, lookups: usize) -> Option<isize> {
   const HEAD: usize = 32;
   const REACH: usize = 3;
   const CHANNEL: std::ops::RangeInclusive<isize> = 0x100..=0x300;
   let key = ix.isa.arg(1)?;
   let mut head = ix.func(func).ok()?.plain_steps();
   head.truncate(HEAD);
   let passed = |at: usize, reg: Reg, wanted: &dyn Fn(&Step) -> bool| {
      let after = head.iter().enumerate().skip(at + 1).take(REACH);
      let mut kept =
         after.take_while(|(_, step)| wanted(step) || !step.sets(reg) && !flow::calls(step));
      kept.find(|(_, step)| wanted(step)).map(|(at, _)| at)
   };
   let reaches_call = |at: usize, reg: Reg| {
      let moves = Op::Move { dst: key, src: reg };
      let handed = if reg == key {
         Some(at)
      } else {
         passed(at, reg, &|step| step.op == moves)
      };
      handed
         .and_then(|at| passed(at, key, &flow::calls))
         .is_some()
   };
   let holds = RegSet::along(ix.isa, &head, entry);
   let found = head
      .iter()
      .zip(&holds)
      .enumerate()
      .find_map(|(at, (step, holds))| {
         match step.op {
            Op::Offset { reg, base, disp }
               if base != ix.isa.sp()
                  && holds.has(base)
                  && CHANNEL.contains(&disp)
                  && reaches_call(at, reg) =>
            {
               Some(disp)
            },
            _ => None,
         }
      });
   let deeper = || {
      passed_on(
         ix,
         &head,
         entry,
         lookups.checked_sub(1).filter(|&left| left > 0)?,
      )
   };
   found.or_else(deeper)
}

struct Setters {
   value:       Reg,
   with_id:     usize,
   put_icon_on: usize,
   vec_push:    usize,
}

impl Setters {
   fn find(ix: &CodeMap<'_>, build: &Func<'_>, body: &Body) -> Found<Self> {
      const IDS: usize = 3;
      const ICONS: usize = 2;
      const PUSHES: usize = 3;
      let value = ix.isa.takes_after_slot(1)?;
      ix.isa.takes_after_slot(2)?;
      let calls = body.calls().collect::<Vec<_>>();
      let named = calls.iter().filter(|(line, _)| {
         let is_text = matches!(line.after_slot(1), Val::Addr(_));
         is_text && matches!(line.after_slot(2), Val::Imm(1..64))
      });
      let with_id = named.map(|&(_, callee)| callee).commonest(IDS);
      let numbered = calls
         .iter()
         .filter(|(line, _)| matches!(line.after_slot(1), Val::Imm(_)));
      let icons = numbered
         .map(|&(_, callee)| callee)
         .filter(|&callee| ix.func(callee).is_ok_and(|func| stores_half(&func, value)));
      let what = || format!("on a menu item in {build:?}");
      let with_id = with_id.ok_or_else(|| format!("no setter of the id {}", what()))?;
      let put_icon_on = icons.commonest(ICONS);
      let put_icon_on = put_icon_on.ok_or_else(|| format!("no setter of the icon {}", what()))?;
      let behind_icon = calls.windows(2).filter(|pair| pair[0].1 == put_icon_on);
      let copies_item = |callee: &usize| {
         let push = ix.func(*callee).ok();
         push.and_then(|push| copied_item(ix, &push)).is_some()
      };
      let vec_push = behind_icon
         .map(|pair| pair[1].1)
         .commonest(PUSHES)
         .filter(copies_item)
         .or_else(|| Some(inlined_push(ix, body, Some(put_icon_on), PUSHES)?.start))
         .ok_or("no push of menu items")?;
      Ok(Self {
         value,
         with_id,
         put_icon_on,
         vec_push,
      })
   }

   fn sets_color(&self, ix: &CodeMap<'_>, callee: usize) -> bool {
      const LONGEST: usize = 0x80;
      ![self.put_icon_on, self.with_id, self.vec_push].contains(&callee)
         && ix.func(callee).is_ok_and(|func| func.size() <= LONGEST)
   }

   fn is_danger(&self, line: &Line<'_>) -> bool {
      const DANGER: Val = Val::Imm(2);
      line.reg(self.value) == DANGER
   }

   fn maker_with_color(&self, ix: &CodeMap<'_>, build: &Func<'_>, body: &Body) -> Option<usize> {
      const FEWEST: usize = 2;
      let callees = body.calls().map(|(_, callee)| callee).settled();
      let helpers = callees
         .into_iter()
         .filter(|&callee| callee != build.start)
         .filter_map(|callee| ix.func(callee).ok())
         .filter(|func| func.calls().contains(&self.put_icon_on));
      let mut only_danger = BTreeMap::new();
      self.colors(ix, body, &mut only_danger);
      for helper in helpers {
         self.colors(ix, &helper.flat_body(), &mut only_danger);
      }
      only_danger.retain(|_, danger| *danger);
      if !only_danger.is_empty() {
         return only_danger.into_keys().lone();
      }
      let mut dangerous = Vec::new();
      for caller in ix.func(self.put_icon_on).ok()?.callers().iter() {
         let body = caller.flat_body();
         let calls = body.calls().collect::<Vec<_>>();
         for pair in calls.windows(2) {
            let ((_, icon), (line, setter)) = (pair[0], pair[1]);
            if icon == self.put_icon_on && self.is_danger(&line) && self.sets_color(ix, setter) {
               dangerous.push(setter);
            }
         }
      }
      let (sites, setter) = dangerous.into_iter().tally().into_iter().lone()?;
      (sites >= FEWEST).then_some(setter)
   }

   fn colors(&self, ix: &CodeMap<'_>, body: &Body, only_danger: &mut BTreeMap<usize, bool>) {
      const AFTER: usize = 2;
      let calls = body.calls().collect::<Vec<_>>();
      let icons = calls.iter().enumerate();
      for (icon, _) in icons.filter(|(_, (_, callee))| *callee == self.put_icon_on) {
         let known = [self.put_icon_on, self.with_id, self.vec_push];
         let after = calls.iter().skip(icon + 1).take(AFTER);
         let after = after.take_while(|(_, callee)| !known.contains(callee));
         for (line, setter) in after.filter(|(_, callee)| self.sets_color(ix, *callee)) {
            *only_danger.entry(*setter).or_insert(true) &= self.is_danger(line);
         }
      }
   }
}

fn stores_half(setter: &Func<'_>, value: Reg) -> bool {
   const HEAD: usize = 8;
   const REACH: usize = 24;
   let steps = setter.plain_steps();
   let mut untouched = true;
   steps.iter().take(REACH).enumerate().any(|(at, step)| {
      untouched &= !flow::calls(step);
      let reachable = at < HEAD || untouched;
      untouched &= !step.sets(value);
      let stored = step.op.store().filter(|_| reachable);
      stored.is_some_and(|(stored, into)| stored == Value::Reg(value) && into.size == 2)
   })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Core {
   props_new:       usize,
   props:           usize,
   props_size:      usize,
   action_tag:      u64,
   called_on_click: usize,
}

impl Core {
   fn voted(ix: &CodeMap<'_>, body: &Body) -> Found<Self> {
      const DEPTH: usize = 3;
      const LONGEST: usize = 0x400;
      const FEWEST: usize = 2;
      let mut cores = Vec::new();
      let mut seen = HashSet::new();
      let mut level = body.calls().map(|(_, callee)| callee).collect::<Vec<_>>();
      for _ in 0..DEPTH {
         let mut next = Vec::new();
         for func in level.into_iter().filter_map(|callee| ix.func(callee).ok()) {
            if func.size() > LONGEST || !seen.insert(func.start) {
               continue;
            }
            match Self::of(ix, &func) {
               Some(core) => cores.push(core),
               None => next.extend(func.calls()),
            }
         }
         level = next;
      }
      let votes = cores.len();
      let most = cores.into_iter().tally().into_iter().next();
      let winner = most.filter(|&(count, _)| count >= FEWEST && 2 * count > votes);
      winner
         .map(|(_, core)| core)
         .ok_or_else(|| format!("{votes} constructors of menu items agree on no layout"))
   }

   fn of(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Self> {
      let body = Body::given(ix, func.plain_steps(), &[(ix.isa.slot()?, 0)]);
      let (_, props_new) = body
         .calls()
         .find(|(line, _)| line.slot().stack().is_some())?;
      let mut copies = body.copies(ix);
      let (props, props_size) = copies.find_map(|copy| {
         let props = copy.to.given().filter(|&props| props > 0)?;
         Some((usize::try_from(props).ok()?, copy.len))
      })?;
      let mut words = Vec::new();
      for line in body.lines() {
         let cleared = ix.cleared(line.step).map(|into| (Value::Imm(0), into));
         for (value, into) in line.op().stores().chain(cleared) {
            let field = line.in_given(into).filter(|_| into.size == 8);
            let from_reg = matches!(value, Value::Reg(_));
            words.extend(field.map(|field| (field, line.value(value), from_reg)));
         }
      }
      let word = |field: isize| {
         let mut words = words.iter().filter(|&&(at, ..)| at == field);
         words.next().map(|&(_, value, _)| value)
      };
      let Some(Val::Imm(action_tag @ 0..LARGEST_TAG)) = word(0) else {
         return None;
      };
      let called_on_click = words.iter().find_map(|&(field, _, from_reg)| {
         let boxed = from_reg && field >= 0x10;
         let is_handler = matches!(word(field + 8), Some(Val::Addr(_)));
         let set = word(field - 8) == Some(Val::Imm(0));
         (boxed && is_handler && set).then_some(field)
      })?;
      let called_on_click = usize::try_from(called_on_click).ok()?;
      (called_on_click + 16 <= props).then_some(Self {
         props_new,
         props,
         props_size,
         action_tag,
         called_on_click,
      })
   }
}

fn separator_kind(ix: &CodeMap<'_>, push: &Func<'_>, layout: &MenuShape) -> Option<u64> {
   const BEFORE: usize = 12;
   let mut tags = Vec::new();
   for caller in push.plain_callers().iter() {
      let steps = caller.plain_steps();
      let pushes = steps.iter().enumerate();
      for (at, _) in pushes.filter(|(_, step)| step.op == Op::Call(push.start)) {
         let window = Body::new(ix, steps[at.saturating_sub(BEFORE)..=at].to_vec());
         let item = window
            .lines()
            .next_back()
            .and_then(|call| call.arg(1).stack());
         tags.extend(item.and_then(|item| lone_tag(window.lines(), item, layout)));
      }
   }
   if tags.is_empty() {
      tags = inlined_separators(ix, push, layout, BEFORE);
   }
   tags.into_iter().settled().into_iter().lone()
}

fn lone_tag<'b>(
   lines: impl Iterator<Item = Line<'b>>,
   item: isize,
   layout: &MenuShape,
) -> Option<u64> {
   let end = item.saturating_add_unsigned(layout.bytes);
   let stores = lines.flat_map(|line| line.op().stores().map(move |store| (line, store)));
   let (value, slot, size) = stores
      .filter_map(|(line, (value, into))| {
         let slot = line
            .on_stack(into)
            .filter(|slot| (item..end).contains(slot))?;
         Some((line.number(value), slot, into.size))
      })
      .lone()?;
   let tag = value.filter(|_| (slot, size) == (item, 8))?;
   (tag < LARGEST_TAG && tag != layout.action).then_some(tag)
}

fn inlined_separators(
   ix: &CodeMap<'_>,
   push: &Func<'_>,
   layout: &MenuShape,
   reach: usize,
) -> Vec<u64> {
   let Some(grow) = grower(ix, push, layout.bytes) else {
      return Vec::new();
   };
   let submenu = submenu(ix).ok().map(|submenu| submenu.tag);
   let mut tags = Vec::new();
   for caller in grow.plain_callers().iter() {
      let body = caller.flat_body();
      let mut start = 0;
      for pair in any_calls(&body).windows(2) {
         let (grows, copy) = (pair[0], pair[1].copies(ix));
         let from = start.max(grows.at.saturating_sub(reach));
         start = grows.at + 1;
         let copy = copy.filter(|copy| copy.len == layout.bytes);
         let Some(item) = copy.and_then(|copy| copy.from.stack()) else {
            continue;
         };
         if grows.op() == Op::Call(grow.start) {
            let before = body.lines().skip(from).take(grows.at - from);
            tags.extend(lone_tag(before, item, layout));
         }
      }
   }
   tags.retain(|&tag| Some(tag) != submenu);
   tags
}
