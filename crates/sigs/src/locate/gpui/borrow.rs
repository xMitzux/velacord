use iced_x86::Mnemonic;
use phoenix_hook::{
   arm64::Insn,
   image::Format,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      flow,
   },
   locate::{
      fields::entity_map,
      parts::List,
      terms::{
         Change,
         Moment,
         Term,
         evaluate,
         evaluate_flat,
      },
   },
   pick::Pick,
};

const EMPTY: u64 = u64::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AppBorrow {
   pub cell:     AppCell,
   pub itself:   usize,
   pub entities: EntitySlots,
   pub depth:    usize,
   pub finish:   usize,
   pub after:    AfterUpdate,
   pub let_go:   usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AppCell {
   pub flag:     usize,
   pub app:      usize,
   pub quitting: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AfterUpdate {
   App(usize),
   Itself(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EntitySlots {
   pub map:        usize,
   pub list:       List,
   pub stride:     usize,
   pub free:       FreeSlot,
   pub generation: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FreeSlot {
   pub at:   usize,
   pub mask: u8,
}

fn field(disp: isize) -> Option<usize> {
   usize::try_from(disp).ok()
}

pub fn app_borrow(ix: &CodeMap<'_>) -> Found<AppBorrow> {
   const LOG: &[u8] = b"running next-frame callbacks for window";
   let runner = ix.literal(LOG).one("next-frame runner")?.calls();
   let entities = entity_slots(ix)?;
   let helpers = runner.into_iter().filter_map(|callee| ix.func(callee).ok());
   helpers
      .filter_map(|helper| borrow_in(ix, &helper, entities))
      .alike("helper that borrows the app for the next frame")
}

#[derive(Default)]
struct Session {
   flag:     isize,
   quitting: Option<isize>,
   calls:    Vec<(usize, Term)>,
   drops:    Vec<usize>,
}

fn session(ix: &CodeMap<'_>, steps: &[Step], cell: &Term, first: Reg) -> Option<Session> {
   let mut free = None;
   let mut session = None::<Session>;
   let mut released = false;
   evaluate(ix, steps, |now| {
      let guard = now.guard();
      if let Some(guard) = &guard
         && guard.equals == 0
         && let Some(disp) = guard.value.field_of(cell, 8)
         && let Some(target) = guard.target.filter(|&target| target > now.step.at)
      {
         free = Some((disp, target));
      }
      if let Some((value, place)) = now.step.op.store()
         && place.size == 8
         && place.disp > 8
         && now.reg(place.base) == *cell
         && now.value(value).number() == Some(EMPTY)
         && free.is_some_and(|(flag, at)| flag == place.disp && at <= now.step.at)
      {
         session.get_or_insert_default().flag = place.disp;
      }
      let Some(session) = &mut session else {
         return;
      };
      released |= now.change() == Some(Change::word(cell.clone(), session.flag, 1));
      let argument = now.reg(first);
      if released {
         let dropped = now
            .step
            .op
            .callee()
            .filter(|_| now.read(&argument, 0, 8) == *cell);
         session.drops.extend(dropped);
         return;
      }
      if let Some(guard) = guard.filter(|guard| guard.equals == 1) {
         session.quitting = guard.value.field_of(cell, 1).or(session.quitting);
      }
      session
         .calls
         .extend(now.step.op.callee().map(|callee| (callee, argument)));
   });
   session
}

fn borrow_in(ix: &CodeMap<'_>, helper: &Func<'_>, entities: EntitySlots) -> Option<AppBorrow> {
   let first = ix.isa.arg(0)?;
   let cell = Term::Arg(ix.isa.arg(1)?).word(0);
   let steps = helper.flat_steps();
   if !upgrades(ix, &steps, &cell) {
      return None;
   }
   let Session {
      flag,
      quitting,
      calls,
      drops,
   } = session(ix, &steps, &cell, first)?;
   let app_ptr = flag + 8;
   let app = cell.moved(app_ptr);
   let with_app = || {
      calls
         .iter()
         .filter(|(_, input)| *input == app)
         .map(|&(callee, _)| callee)
   };
   with_app().next()?;

   let updates = calls.iter().filter_map(|(callee, input)| {
      let steps = ix.func(*callee).ok()?.head(44);
      let entry = Term::Arg(first);
      if *input == app {
         let this = upgraded_field(ix, &steps, &entry)?;
         return Some((AfterUpdate::App(*callee), this));
      }
      let this = input.field_of(&cell, 8)?.checked_sub(app_ptr)?;
      (this >= 0 && upgrades(ix, &steps, &entry)).then_some((AfterUpdate::Itself(*callee), this))
   });
   let (after, this) = updates.alike("post-update weak upgrade").ok()?;
   let (AfterUpdate::App(posted) | AfterUpdate::Itself(posted)) = after;
   let let_go = drops
      .into_iter()
      .filter(|&callee| drops_weak(ix, callee, app_ptr + this))
      .alike("Rc<AppCell>::drop_slow")
      .ok()?;
   let (depth, finish) = with_app()
      .filter(|&callee| callee != posted)
      .filter_map(|callee| update_pair(ix, callee, first))
      .alike("App::update depth and finish")
      .ok()?;
   Some(AppBorrow {
      cell: AppCell {
         flag:     field(flag)?,
         app:      field(app_ptr)?,
         quitting: field(quitting?)?,
      },
      itself: field(this)?,
      entities,
      depth,
      finish,
      after,
      let_go,
   })
}

fn upgraded_field(ix: &CodeMap<'_>, steps: &[Step], owner: &Term) -> Option<isize> {
   let mut weak = Vec::new();
   evaluate(ix, steps, |now| {
      let guard = now.guard().filter(|guard| guard.equals == EMPTY);
      weak.extend(guard.and_then(|guard| guard.value.field_of(owner, 8)));
   });
   weak
      .into_iter()
      .filter(|&at| upgrades(ix, steps, &owner.word(at)))
      .alike("App::this")
      .ok()
}

fn upgrades(ix: &CodeMap<'_>, steps: &[Step], cell: &Term) -> bool {
   let counted = Change::word(cell.clone(), 0, 1);
   let strong = cell.word(0);
   let mut dangling = None;
   let (mut alive, mut counts) = (false, false);
   evaluate(ix, steps, |now| {
      if let Some(guard) = now.guard() {
         if guard.target.is_some() && guard.equals == EMPTY && guard.value == *cell {
            dangling = guard.target;
         }
         let same_exit = dangling.is_some() && dangling == guard.target;
         alive |= same_exit && guard.equals == 0 && guard.value == strong;
      }
      counts |= alive && now.change().as_ref() == Some(&counted);
   });
   counts
}

fn drops_weak(ix: &CodeMap<'_>, callee: usize, this_in_cell: isize) -> bool {
   const HEAD: usize = 45;
   let (Ok(func), Some(first)) = (ix.func(callee), ix.isa.arg(0)) else {
      return false;
   };
   let weak = Term::Arg(first).word(0).word(this_in_cell);
   let uncounted = Change::word(weak.clone(), 8, -1);
   let (mut checked, mut dropped) = (false, false);
   evaluate(ix, &func.head(HEAD), |now| {
      let guard = now.guard();
      checked |= guard.is_some_and(|guard| guard.equals == EMPTY && guard.value == weak);
      dropped |= checked && now.change().as_ref() == Some(&uncounted);
   });
   dropped
}

fn update_pair(ix: &CodeMap<'_>, entry: usize, first: Reg) -> Option<(usize, usize)> {
   const HEAD: usize = 40;
   let app = Term::Arg(first);
   let inner = app_calls(ix, &ix.func(entry).ok()?, first);
   let mut pairs = Vec::new();
   let updates = std::iter::once(entry).chain(inner);
   for update in updates.filter_map(|at| ix.func(at).ok()) {
      let mut depth = None;
      evaluate(ix, &update.head(HEAD), |now| {
         let raised = now
            .change()
            .filter(|change| (change.size, change.by) == (8, 1));
         let raised = raised.filter(|change| change.owner == app && change.disp > 0);
         depth = raised.map(|change| change.disp).or(depth);
      });
      let Some(depth) = depth else {
         continue;
      };
      let finishes = app_calls(ix, &update, first).into_iter();
      let finishes = finishes.filter(|&finish| finishes_update(ix, finish, &app, depth));
      pairs.extend(finishes.filter_map(|finish| Some((field(depth)?, finish))));
   }
   pairs.into_iter().alike("App::finish_update").ok()
}

fn app_calls(ix: &CodeMap<'_>, func: &Func<'_>, first: Reg) -> Vec<usize> {
   let mut calls = Vec::new();
   evaluate_flat(ix, func, |now| {
      let outside = |target: &usize| !(func.start..func.end).contains(target);
      let target = now.step.op.goes_to().filter(outside);
      calls.extend(target.filter(|_| now.reg(first) == Term::Arg(first)));
   });
   calls
}

fn finishes_update(ix: &CodeMap<'_>, finish: usize, app: &Term, depth: isize) -> bool {
   let Ok(func) = ix.func(finish) else {
      return false;
   };
   let (counter, lowered) = (app.word(depth), Change::word(app.clone(), depth, -1));
   let (mut tests, mut lowers) = (false, false);
   evaluate_flat(ix, &func, |now| {
      tests |= matches!(now.step.op, Op::Cmp { reg, value: 1 } if now.reg(reg) == counter);
      lowers |= now.change().as_ref() == Some(&lowered);
   });
   tests && lowers
}

fn vacancy(now: &Moment<'_>) -> Option<(Term, isize, u8)> {
   if let Some((place, 0)) = now.step.op.compares() {
      return (place.size == 1).then(|| (now.reg(place.base), place.disp, u8::MAX));
   }
   let (tested, mask) = match now.step.native {
      Native::X86(Mnemonic::Cmp) => {
         let (tested, zero) = now.compared()?;
         (zero.number() == Some(0)).then_some((tested, u8::MAX))?
      },
      Native::Arm64(Insn::Tbz {
         rt,
         bit: 0,
         nonzero: true,
         ..
      }) => (now.reg(rt), 1),
      _ => return None,
   };
   match tested {
      Term::Field(slot, at, size) if size == 1 || size == 4 && mask == 1 => {
         Some(((*slot).clone(), at, mask))
      },
      _ => None,
   }
}

fn entity_slots(ix: &CodeMap<'_>) -> Found<EntitySlots> {
   let (app_entities, get) = entity_map(ix)?;
   let [map, generation, index] = [0, 1, 2].map(|at| ix.isa.takes(at).map(Term::Arg));
   let (map, generation, index) = (map?, generation?, index?);
   let (mut len, mut vacant) = (None, None::<(Term, isize, u8)>);
   let mut layouts = Vec::new();
   evaluate_flat(ix, &ix.func(get)?, |now| {
      if let Some((left, right)) = now.compared() {
         if right == index {
            len = left.field_of(&map, 8).or(len);
         }
         if right == generation
            && let Some((slot, vacant, mask)) = &vacant
            && let Some(at) = left.field_of(slot, 4).and_then(field)
            && let Some((ptr, stride)) = slot.element_of(&map, &index)
            && let (Some(ptr), Some(len), Some(vacant)) =
               (field(ptr), len.and_then(field), field(*vacant))
            && vacant < stride
            && at + 4 <= stride
         {
            layouts.push(EntitySlots {
               map: app_entities,
               list: List { ptr, len },
               stride,
               free: FreeSlot {
                  at:   vacant,
                  mask: *mask,
               },
               generation: at,
            });
         }
      }
      vacant = vacancy(now).or_else(|| vacant.take());
   });
   layouts
      .into_iter()
      .alike("slot layout that EntityMap reads")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LinuxEventLoop {
   pub dispatch: usize,
   pub epoll:    [usize; 3],
}

const RDI: Reg = 7;
const RSI: Reg = 6;

pub fn linux_event_loop(ix: &CodeMap<'_>) -> Found<LinuxEventLoop> {
   let is_linux = ix.image.format == Format::Elf && ix.isa == Isa::X86_64 { win64: false };
   if !is_linux {
      return Err("requires Linux x86-64".to_owned());
   }
   let log = ix.literal(b"Dispatching events for source");
   let dispatch = log.one("calloop dispatch_events")?;
   let mut paths = Vec::new();
   for (wait, inner, poller) in pointed_calls(ix, &dispatch, RSI) {
      for (poll, rc, backend) in pointed_calls(ix, &wait, RDI) {
         let waits = poll
            .calls()
            .into_iter()
            .filter(|&callee| passes_first(ix, &poll, callee))
            .filter_map(|callee| ix.func(callee).ok());
         for fd in waits.flat_map(|wait| waited_descriptors(ix, &wait)) {
            let offsets = [Some(inner), poller.checked_add(rc), backend.checked_add(fd)];
            paths.push(offsets.map(|disp| disp.and_then(field)));
         }
      }
   }
   let known = paths.into_iter().filter_map(|path| {
      let [inner, poller, number] = path;
      Some([inner?, poller?, number?])
   });
   Ok(LinuxEventLoop {
      dispatch: dispatch.start,
      epoll:    known.alike("calloop epoll descriptor path")?,
   })
}

fn pointed_calls<'ix>(
   ix: &'ix CodeMap<'ix>,
   func: &Func<'_>,
   receives: Reg,
) -> Vec<(Func<'ix>, isize, isize)> {
   let mut found = Vec::new();
   evaluate(ix, &func.steps(), |now| {
      let callee = now.step.op.callee().and_then(|callee| ix.func(callee).ok());
      if let (Some(callee), Term::Moved(owner, into)) = (callee, now.reg(receives))
         && let Some(at) = owner.field_of(&Term::Arg(RSI), 8)
      {
         found.push((callee, at, into));
      }
   });
   found
}

fn waited_descriptors(ix: &CodeMap<'_>, wait: &Func<'_>) -> Vec<isize> {
   const EPOLL_PWAIT: u64 = 281;
   const EPOLL_PWAIT2: u64 = 441;
   let mut found = Vec::new();
   evaluate(ix, &wait.steps(), |now| {
      let waits = matches!(now.step.native, Native::X86(Mnemonic::Syscall))
         && matches!(now.reg(0), Term::Number(EPOLL_PWAIT | EPOLL_PWAIT2));
      let descriptor = now.reg(RDI).field_of(&Term::Arg(RDI), 4);
      found.extend(descriptor.filter(|_| waits));
   });
   found
}

fn passes_first(ix: &CodeMap<'_>, func: &Func<'_>, callee: usize) -> bool {
   let mut passed = false;
   flow::follow(ix.isa, &func.steps(), RDI, |step, holds| {
      passed |= step.op == Op::Call(callee) && holds(RDI);
   });
   passed
}
