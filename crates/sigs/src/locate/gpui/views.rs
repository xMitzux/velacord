use std::collections::HashMap;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Place,
      Reg,
      Step,
   },
   locate::{
      composer,
      modal,
      parts::List,
      rows,
      terms::{
         Moment,
         Term,
         evaluate,
         evaluate_flat,
      },
   },
   pick::Pick,
};

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct NoticeToView {
   pub notify:   usize,
   pub drawn:    List,
   pub composer: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PaintArgs {
   pub window: usize,
   pub app:    Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct StackOfViews {
   reader: usize,
   views:  List,
}

impl StackOfViews {
   fn locate(ix: &CodeMap<'_>) -> Found<Self> {
      Self::among(ix, &frame_of_animation(ix)?)
   }

   fn among(ix: &CodeMap<'_>, frame: &Func<'_>) -> Found<Self> {
      let calls = frame.calls().into_iter();
      calls
         .filter_map(|callee| Self::as_read_by(ix, callee))
         .alike("Window::current_view")
   }

   fn as_read_by(ix: &CodeMap<'_>, reader: usize) -> Option<Self> {
      let window = Term::Arg(ix.isa.arg(0)?);
      let high = if ix.isa == Isa::Aarch64 { 1 } else { 2 };
      let (mut filled, mut last) = (None, None);
      evaluate(ix, &ix.func(reader).ok()?.steps(), |now| {
         let empty = now.guard().filter(|guard| guard.equals == 0);
         let exit = empty.and_then(|guard| {
            let target = guard.target.filter(|&target| target > now.step.at)?;
            Some((guard.value.field_of(&window, 8)?, target))
         });
         filled = exit.or(filled);
         let Some((len, exit)) = filled.filter(|_| now.step.op == Op::Ret) else {
            return;
         };
         let ptr = len.wrapping_sub(8);
         let end = window.word(ptr).plus(&window.word(len).times(8));
         if now.step.at < exit
            && now.reg(0) == end.field(-8, 4)
            && now.reg(high) == end.field(-4, 4)
         {
            last = Some((ptr, len));
         }
      });
      let (ptr, len) = last?;
      let views = List {
         ptr: usize::try_from(ptr).ok()?,
         len: usize::try_from(len).ok()?,
      };
      Some(Self { reader, views })
   }
}

fn frame_of_animation<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   ix.func(modal::frame_of_animation(ix)?)
}

pub fn view_in_use(ix: &CodeMap<'_>) -> Found<usize> {
   StackOfViews::locate(ix).map(|stack| stack.reader)
}

pub fn notice_to_view(ix: &CodeMap<'_>) -> Found<NoticeToView> {
   const CAPTURE: (usize, usize) = (12, 4);
   const CALL_ONCE: usize = 24;
   let frame = frame_of_animation(ix)?;
   let stack = StackOfViews::among(ix, &frame)?;
   let composer = window_of_composer(ix, stack.reader)?;
   let notifying = frame
      .calls()
      .into_iter()
      .filter(|&callee| modal::notifies(ix, callee));
   let scheduler = ix.func(notifying.alike("what plans a notify for the next frame")?)?;
   let closures = scheduler.loads().filter(|&table| {
      ix.vtable(table)
         .is_some_and(|table| (table.size, table.align) == CAPTURE)
   });
   let notify = closures
      .filter_map(|table| notified_by(ix, ix.image.one_word_from(table + CALL_ONCE)?))
      .alike("the FnOnce that calls App::notify a frame later")?;
   Ok(NoticeToView {
      notify,
      drawn: stack.views,
      composer,
   })
}

fn notified_by(ix: &CodeMap<'_>, callback: usize) -> Option<usize> {
   let [app, generation, index] = [ix.isa.arg(0)?, ix.isa.arg(1)?, ix.isa.arg(2)?];
   let capture = Term::Arg(app);
   let wanted = [Term::Arg(index), capture.field(0, 4), capture.field(4, 4)];
   let mut targets = Vec::new();
   evaluate_flat(ix, &ix.func(callback).ok()?, |now| {
      let handed = [app, generation, index].map(|reg| now.reg(reg));
      let target = now.step.op.goes_to().filter(|_| handed == wanted);
      targets.extend(target.filter(|&target| ix.func(target).is_ok()));
   });
   targets
      .into_iter()
      .alike("App::notify inside a FnOnce")
      .ok()
}

fn arg_regs(isa: Isa) -> impl Iterator<Item = Reg> + Clone {
   (0..).map_while(move |position| isa.arg(position))
}

fn passed_at(isa: Isa, position: usize) -> Option<Term> {
   if let Some(reg) = isa.arg(position) {
      return Some(Term::Arg(reg));
   }
   let slot = isa.spill_slot(position)? + isa.pushed_by_call();
   Some(Term::Stack(slot).word(0))
}

fn behind_slot(isa: Isa, position: usize) -> Option<Term> {
   passed_at(isa, position + usize::from(isa != Isa::Aarch64))
}

fn position_of(isa: Isa, term: &Term) -> Option<usize> {
   match term {
      Term::Arg(reg) => arg_regs(isa).position(|arg| arg == *reg),
      Term::Field(slot, 0, 8) => {
         match **slot {
            Term::Stack(at) => isa.spilled_at(at - isa.pushed_by_call()),
            _ => None,
         }
      },
      _ => None,
   }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Handed {
   callee:   usize,
   position: usize,
   from:     usize,
}

fn handed_on(isa: Isa, now: &Moment<'_>) -> Vec<Handed> {
   let Some(callee) = now.step.op.callee() else {
      return Vec::new();
   };
   let regs = arg_regs(isa).enumerate();
   regs
      .filter_map(|(position, reg)| {
         Some(Handed {
            callee,
            position,
            from: position_of(isa, &now.reg(reg))?,
         })
      })
      .collect()
}

fn short_steps(func: &Func<'_>) -> Option<Vec<Step>> {
   const MOST: usize = 6000;
   Some(func.plain_steps()).filter(|steps| steps.len() <= MOST)
}

pub fn args_to_render(ix: &CodeMap<'_>, render: &Func<'_>) -> Option<PaintArgs> {
   let steps = render.plain_steps();
   let window = argument_in_register(ix, &steps, view_in_use(ix).ok()?)?;
   let app =
      rows::app_in_direct(ix).and_then(|accessor| argument_in_register(ix, &steps, accessor));
   Some(PaintArgs {
      window,
      app: app.filter(|&app| app == window + 1),
   })
}

struct Windows<'ix> {
   ix:    &'ix CodeMap<'ix>,
   stack: StackOfViews,
   known: HashMap<(usize, usize), Vec<usize>>,
}

impl Windows<'_> {
   fn taken_by(&mut self, func: usize, depth: usize) -> Vec<usize> {
      if let Some(known) = self.known.get(&(func, depth)) {
         return known.clone();
      }
      self.known.insert((func, depth), Vec::new());
      let Some(steps) = self.ix.func(func).ok().as_ref().and_then(short_steps) else {
         return Vec::new();
      };
      let (isa, StackOfViews { reader, views }) = (self.ix.isa, self.stack);
      let (mut reads, mut handed) = (Vec::new(), Vec::new());
      evaluate(self.ix, &steps, |now| {
         let load = now.step.op.load().filter(|(_, place)| place.size == 8);
         reads.extend(load.and_then(|(_, place)| {
            Some((position_of(isa, &now.reg(place.base))?, place.field()?))
         }));
         handed.extend(handed_on(isa, now));
      });
      let mut windows = reads
         .iter()
         .filter(|&&(from, at)| at == views.ptr && reads.contains(&(from, views.len)))
         .map(|&(from, _)| from)
         .collect::<Vec<_>>();
      for Handed {
         callee,
         position,
         from,
      } in handed
      {
         if !windows.contains(&from)
            && (callee == reader && position == 0
               || depth > 0 && self.taken_by(callee, depth - 1).contains(&position))
         {
            windows.push(from);
         }
      }
      let windows = windows.into_iter().settled();
      self.known.insert((func, depth), windows.clone());
      windows
   }
}

pub fn window_arg(ix: &CodeMap<'_>, func: usize) -> Found<usize> {
   const DEPTH: usize = 4;
   let mut windows = Windows {
      ix,
      stack: StackOfViews::locate(ix)?,
      known: HashMap::new(),
   };
   let taken = windows.taken_by(func, DEPTH).into_iter();
   taken.alike("Window argument")
}

pub fn shared_window_arg(ix: &CodeMap<'_>, func: usize) -> Found<usize> {
   if let Ok(window) = window_arg(ix, func) {
      return Ok(window);
   }
   let stack = StackOfViews::locate(ix)?;
   let mut handed = Vec::new();
   evaluate_flat(ix, &ix.func(func)?, |now| {
      handed.extend(handed_on(ix.isa, now));
   });
   let mut windows = Vec::new();
   for Handed {
      callee,
      position,
      from,
   } in handed.into_iter().settled()
   {
      if !windows.contains(&from) && takes_window(ix, callee, position, stack) {
         windows.push(from);
      }
   }
   windows
      .into_iter()
      .alike("Window argument shared with Window::current_view")
}

fn takes_window(ix: &CodeMap<'_>, callee: usize, position: usize, stack: StackOfViews) -> bool {
   let (Ok(func), Some(reg)) = (ix.func(callee), ix.isa.arg(position)) else {
      return false;
   };
   let Some(steps) = short_steps(&func) else {
      return false;
   };
   let given = Term::Arg(reg);
   let mut reads_past = false;
   evaluate(ix, &steps, |now| {
      let load = now.step.op.load();
      let field = load.filter(|(_, place)| now.reg(place.base) == given);
      reads_past |= field
         .and_then(|(_, place)| place.field())
         .is_some_and(|at| at > stack.views.len);
   });
   reads_past
      && func
         .plain_callers()
         .iter()
         .any(|caller| hands_window(ix, caller, (callee, reg), stack.reader))
}

fn hands_window(
   ix: &CodeMap<'_>,
   caller: &Func<'_>,
   (taker, reg): (usize, Reg),
   reader: usize,
) -> bool {
   let Some(first) = ix.isa.arg(0) else {
      return false;
   };
   let steps = short_steps(caller).filter(|steps| {
      let mut callees = steps.iter().filter_map(|step| step.op.callee());
      callees.any(|callee| callee == reader)
   });
   let (mut windows, mut handed) = (Vec::new(), Vec::new());
   evaluate(ix, &steps.unwrap_or_default(), |now| {
      if now.is_call_to(reader) {
         windows.push(now.reg(first));
      }
      if now.is_call_to(taker) {
         handed.push(now.reg(reg));
      }
   });
   handed
      .iter()
      .any(|term| *term != Term::Unknown && windows.contains(term))
}

pub fn argument_in_register(ix: &CodeMap<'_>, steps: &[Step], callee: usize) -> Option<usize> {
   let first = ix.isa.arg(0)?;
   let last = steps
      .iter()
      .rposition(|step| step.op.callee() == Some(callee))?;
   let mut positions = Vec::new();
   evaluate(ix, &steps[..=last], |now| {
      if now.is_call_to(callee) {
         positions.extend(position_of(ix.isa, &now.reg(first)));
      }
   });
   positions.into_iter().alike("render argument").ok()
}

pub fn app_from_context(ix: &CodeMap<'_>, row: &Func<'_>) -> Option<usize> {
   const HEAD: usize = 64;
   let first = ix.isa.arg(0)?;
   let app = behind_slot(ix.isa, 3)?.word(0);
   let steps = row.plain_steps();
   let mut accessor = None;
   evaluate(ix, &steps[..steps.len().min(HEAD)], |now| {
      let callee = now.step.op.callee();
      accessor = accessor.or_else(|| callee.filter(|_| now.reg(first) == app));
   });
   accessor
}

pub fn spill_of_argument(
   ix: &CodeMap<'_>,
   steps: &[Step],
   at: usize,
   frame: Reg,
   incoming: Reg,
) -> Option<usize> {
   let site = steps.get(at)?.at;
   let given = Term::Arg(incoming);
   let mut spill = None;
   evaluate(ix, &steps[..=at], |now| {
      if now.step.at == site
         && let Term::Stack(base) = now.reg(frame)
      {
         let above = now
            .held_at(&given)
            .filter_map(|slot| usize::try_from(slot.checked_sub(base)?).ok());
         spill = above.alike("arguments a render keeps in memory").ok();
      }
   });
   spill
}

pub fn window_of_composer(ix: &CodeMap<'_>, view_in_use: usize) -> Found<usize> {
   window_to_render(ix, composer::buttons_of_composer(ix)?, view_in_use)
}

pub fn window_to_render(ix: &CodeMap<'_>, render: usize, view_in_use: usize) -> Found<usize> {
   const HEAD: usize = 160;
   let (first, second) = (ix.isa.takes(0)?, ix.isa.takes(1)?);
   let steps = ix.func(render)?.plain_steps();
   let head = &steps[..steps.len().min(HEAD)];
   let is_window = |&position: &usize| {
      let given = [position, position + 1].map(|at| behind_slot(ix.isa, at));
      let [Some(window), Some(context)] = given else {
         return false;
      };
      let app = context.word(0);
      let (mut used, mut opened) = (false, false);
      evaluate(ix, head, |now| {
         if let Some(callee) = now.step.op.callee()
            && now.reg(first) == window
         {
            used |= callee == view_in_use || now.reg(second) == app;
         }
         let load = now.step.op.load();
         opened |= load.is_some_and(|(_, place)| {
            place == Place::word(place.base, 0) && now.reg(place.base) == context
         });
      });
      used && opened
   };
   [3, 2]
      .into_iter()
      .filter(is_window)
      .alike("the Window and the Context the composer gets")
}
