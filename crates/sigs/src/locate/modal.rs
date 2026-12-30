use std::collections::{
   BTreeMap,
   BTreeSet,
   HashSet,
};

use iced_x86::{
   FlowControl,
   Mnemonic,
};
use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
      flow::Val,
      newest_write,
   },
   layout,
   locate::{
      arguments_on_stack,
      check_entry_for_hook,
      fields,
      gpui_layout::ShapeOfDiv,
      scroll::{
         Listeners,
         PushToVec,
         grows_elements,
         pair_push,
      },
      terms::gpr,
      type_of_control,
   },
   pick::Pick,
};

const TYPE_OF_BUTTON: &[u8] = b"mana_gpui::components::button::Button";
const SETTER_LIMIT: usize = 0x180;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct WindowCalls {
   pub make:   usize,
   pub hold:   usize,
   pub add:    usize,
   pub finish: usize,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Modal {
   pub overlay:  Overlay,
   pub push:     PushToVec,
   pub window:   WindowCalls,
   pub name_div: usize,
   pub dismiss:  CloseWay,
   pub places:   ModalShape,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ModalShape {
   pub scale:    usize,
   pub closed:   usize,
   pub subtitle: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Scope {
   pub value: u8,
   pub arg:   usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct CloseWay {
   pub listeners:    Listeners,
   pub hovered:      usize,
   pub lets_through: usize,
   pub button:       usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct HitboxBehavior {
   pub disp:          usize,
   pub should_insert: usize,
   pub insert_hitbox: usize,
}

pub fn mouse_blocking(ix: &CodeMap<'_>, div: &ShapeOfDiv) -> Found<usize> {
   const HEAD: usize = 16;
   const BEHIND_CALL: usize = 3;
   const SMALL_FIELDS: usize = 0x10;
   const RESULT: Reg = 0;
   const EVERYTHING: u64 = 1;
   const ALL_BUT_SCROLLING: u64 = 2;

   let end = div.interactivity.bytes;
   let room = end.saturating_sub(SMALL_FIELDS)..end;
   let set_behind_call = |head: &[Step]| {
      let calls = head.iter().position(|step| step.op.callee().is_some())?;
      let behind = &head[calls + 1..];
      let behind = &behind[..behind.len().min(BEHIND_CALL)];
      behind.iter().enumerate().find_map(|(at, step)| {
         let (value, into) = step.op.store()?;
         let blocks = match value {
            Value::Imm(blocks) => blocks,
            Value::Reg(reg) => {
               let mut before = behind[..at].iter().rev();
               let set = before.find_map(|step| step.op.constant().filter(|set| set.0 == reg));
               set?.1
            },
         };
         let field = into.field().filter(|field| room.contains(field))?;
         (into.base == RESULT && into.size == 1).then_some((field, blocks))
      })
   };
   let setters = ix.heads(HEAD, |head| set_behind_call(head).is_some());
   let mut fields: BTreeMap<usize, BTreeSet<u64>> = BTreeMap::new();
   for (field, blocks) in setters
      .iter()
      .filter_map(|setter| set_behind_call(&setter.head(HEAD)))
   {
      fields.entry(field).or_default().insert(blocks);
   }
   let both = fields
      .into_iter()
      .filter(|(_, blocks)| blocks.iter().eq(&[EVERYTHING, ALL_BUT_SCROLLING]));
   both
      .map(|(field, _)| field)
      .single("the field for what blocks the mouse")
}

pub fn hitbox_behavior(
   ix: &CodeMap<'_>,
   div: &ShapeOfDiv,
   mouse_down_listeners: usize,
) -> Found<HitboxBehavior> {
   const HEAD: usize = 3;
   const MAX_SIZE: usize = 0x300;
   const MIN_CHECKS: usize = 8;
   const AFTER_CHECK: usize = 16;
   const BEFORE_INSERT: usize = 6;
   let this = ix.isa.takes(0)?;
   let bytes = div.interactivity.bytes;
   let tested = |step: &Step| {
      let zero = step.op.compares().filter(|&(_, value)| value == 0);
      let read = zero.map(|(place, _)| place);
      let read = read.or_else(|| step.op.load().map(|(_, place)| place));
      let place = read.filter(|place| place.base == this)?;
      let at = place.field().filter(|&at| at < bytes)?;
      Some((at, place.size))
   };
   let behavior = |head: &[Step]| {
      let mut fields = head.iter().take(2).filter_map(tested);
      let flag = fields.find(|&(at, size)| size == 1 && at > mouse_down_listeners);
      flag.map(|(at, _)| at)
   };
   let listener_len = mouse_down_listeners..mouse_down_listeners + 0x18;
   let checks_listeners = |steps: &[Step]| {
      let fields = steps.iter().filter_map(tested);
      let wide = fields.filter(|(_, size)| matches!(size, 4 | 8));
      let wide = wide.map(|(at, _)| at).settled();
      wide.len() >= MIN_CHECKS && wide.iter().any(|at| listener_len.contains(at))
   };
   let candidates = ix.heads(HEAD, |head| behavior(head).is_some());
   let candidates =
      candidates.filter(|func| func.size() <= MAX_SIZE && checks_listeners(&func.steps()));
   let insert_behind = |check: &Func<'_>, disp: usize| {
      let reads_flag = |step: &Step| {
         step.op.load().is_some_and(|(reg, from)| {
            from.size == 1 && from.field() == Some(disp) && ix.isa.position(reg).is_some()
         })
      };
      let mut inserts = Vec::new();
      for caller in check.callers() {
         let steps = caller.steps();
         let mut after = &steps[..];
         while let Some((step, rest)) = after.split_first() {
            after = rest;
            if step.op == Op::Call(check.start) {
               let window = rest.iter().take(AFTER_CHECK);
               let behind = window.skip_while(|step| !reads_flag(step)).skip(1);
               let mut calls = behind
                  .take(BEFORE_INSERT)
                  .filter_map(|step| step.op.callee());
               inserts.extend(calls.find(|&target| target != check.start));
            }
         }
      }
      inserts.into_iter().settled().into_iter().lone()
   };
   let found = candidates.iter().filter_map(|func| {
      let disp = behavior(&func.head(HEAD))?;
      Some(HitboxBehavior {
         disp,
         should_insert: func.start,
         insert_hitbox: insert_behind(func, disp)?,
      })
   });
   match &found.collect::<Vec<_>>()[..] {
      [first, rest @ ..] if rest.iter().all(|other| other.disp == first.disp) => Ok(*first),
      found => Err(format!("hitbox behavior: {found:x?}")),
   }
}

pub fn modal(ix: &CodeMap<'_>, div_into_any: usize, div: &ShapeOfDiv) -> Found<Modal> {
   let makes_modal = makes_modal(ix)?;
   let (modal_into_any, size) = fields::boxed(ix, &type_of_control(ix, "modal::Modal"), "Modal")?;
   let (button_into_any, _) = fields::boxed(ix, &ix.text(TYPE_OF_BUTTON), "Button")?;
   let most_called = |what: &str, found: Vec<Pusher>| {
      let found = found.into_iter();
      let counted = found.map(|pusher| (ix.call_sites(pusher.0).len(), pusher));
      counted.ahead(what, 4)
   };
   let buttons = pushers(ix, button_into_any, size);
   let (modal_footer_button, vec_push_any, footer) = most_called("Modal::footer_button", buttons)?;
   let mut divs = pushers(ix, div_into_any, size);
   divs.retain(|&(func, push, vec)| {
      func != modal_footer_button && push == vec_push_any && vec != footer
   });
   let (modal_child_div, _, _) = most_called("Modal::child<Div>", divs)?;
   let builders = ix.func(makes_modal)?.callers();
   let called = builders.iter().flat_map(Func::calls).settled();
   let setters = called.into_iter().filter_map(|callee| {
      let setter = ix.func(callee).ok()?;
      let fits = callee != makes_modal && setter.size() <= SETTER_LIMIT;
      (fits && copies(ix.isa, &setter.plain_steps(), size)).then_some(setter)
   });
   let setters = setters.collect::<Vec<_>>();
   let overlay = Overlay::find(ix)?;
   Ok(Modal {
      name_div: box_name_call(ix)?,
      dismiss: dismiss(ix, div)?,
      places: ModalShape {
         subtitle: subtitle(ix, &setters, size)?,
         closed:   runs_on_close(&setters, size, ix.isa.sp())?,
         scale:    scale(ix, makes_modal, size)?,
      },
      overlay,
      push: vec_push_any,
      window: WindowCalls {
         make:   makes_modal,
         hold:   modal_child_div,
         add:    modal_footer_button,
         finish: modal_into_any,
      },
   })
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Deferred {
   pub into_any: usize,
   pub priority: usize,
}

pub fn deferred(ix: &CodeMap<'_>) -> Found<Deferred> {
   const TOP_BAND: u64 = 0x5000_0000;
   let child = ix.isa.slot_arg(0).ok_or("arguments aren't in registers")?;
   let found = ix.literal(b"overlay-dialog").into_iter().flat_map(|func| {
      let steps = func.steps();
      let bands = steps.iter().enumerate().filter_map(|(at, step)| {
         let (band, _) = step.op.constant().filter(|&(_, value)| value == TOP_BAND)?;
         deferred_by(&steps[at + 1..], band, child)
      });
      bands.collect::<Vec<_>>()
   });
   let (into_any, priority) = found.agreed("deferred element")?;
   if priority != layout::ELEMENT_SPACE {
      return Err(format!(
         "deferred element keeps its priority at {priority:#x}"
      ));
   }
   Ok(Deferred { into_any, priority })
}

fn deferred_by(behind: &[Step], band: Reg, child: Reg) -> Option<(usize, usize)> {
   const REACH: usize = 60;
   let mut near = behind.iter().take(REACH);
   let (mut priority, mut element) = (None, None);
   let target = near.find_map(|step| {
      let stored = step.op.stores_word().filter(|&(value, _)| value == band);
      let passed = step.op.pointer().filter(|&(reg, _)| reg == child);
      priority = stored.map(|(_, into)| into).or(priority);
      element = passed.map(|(_, from)| from).or(element);
      step.op.callee()
   })?;
   let (priority, element) = priority.zip(element)?;
   let at = usize::try_from(priority.disp - element.disp).ok()?;
   (priority.base == element.base).then_some((target, at))
}

pub fn dismiss(ix: &CodeMap<'_>, div: &ShapeOfDiv) -> Found<CloseWay> {
   let draw = draws_overlay(ix);
   let of_backdrop = |outlined: bool| {
      let draw = draw.as_ref().map_err(Clone::clone)?;
      outside_click(ix, draw, div, outlined)
   };
   let mut failed = match of_backdrop(false) {
      Err(err) => err,
      found => return found,
   };
   match dismiss_by_press(ix, div) {
      Ok(Some(way)) => return Ok(way),
      Ok(None) => {},
      Err(err) => failed = err,
   }
   of_backdrop(true).map_err(|_| failed)
}

fn dismiss_by_press(ix: &CodeMap<'_>, div: &ShapeOfDiv) -> Found<Option<CloseWay>> {
   const CLEARED_ARENA: &[u8] = b"attempted to dereference an ArenaRef after its Arena was cleared";
   const SHORT: usize = 24;
   const REACH: usize = 5;
   let element = ix.isa.takes(0)?;
   let ends_with_interactivity = |steps: &[Step]| {
      let read = steps[0].op.load();
      let is_field = read.is_some_and(|(reg, field)| {
         reg == ix.isa.ret()
            && field == Place::word(element, field.disp)
            && field.field() == Some(div.interactivity.at)
      });
      let unframes = |step: &&Step| {
         matches!(step.op, Op::LoadPair {
            regs: [29, 30],
            base: 31,
            ..
         })
      };
      let mut rest = steps[1..].iter().skip_while(unframes);
      is_field && rest.next().is_some_and(|step| step.op == Op::Ret)
   };
   let getters = ix.text_users(CLEARED_ARENA).filter(|func| {
      let steps = func.steps();
      let mut tails = (0..steps.len()).map(|at| &steps[at..]);
      steps.len() <= SHORT && tails.any(ends_with_interactivity)
   });
   let sites = getters
      .iter()
      .flat_map(|getter| ix.call_sites(getter.start));
   let listening = sites.filter_map(|site| {
      let steps = ix.function(site)?.steps();
      let behind = steps.iter().skip_while(|step| step.at != site).skip(1);
      let callee = behind.take(REACH).find_map(|step| step.op.callee())?;
      let func = ix.func(callee).ok()?;
      let is_short = func.steps().len() <= SHORT;
      is_short
         .then(|| runs_on_press(ix, &func, div.interactivity.bytes, false))
         .flatten()
   });
   let listening = listening.collect::<Vec<_>>();
   let ranked = listening.iter().map(|found| found.listeners.at).tally();
   let firsts = ranked.iter().filter_map(|&(count, list)| {
      let mut same = listening.iter().filter(|found| found.listeners.at == list);
      Some((count, *same.next()?))
   });
   let firsts = firsts.collect::<Vec<_>>();
   let Some(&(top, best)) = firsts.first() else {
      return Ok(None);
   };
   let helpers = |found: &CloseWay| (found.hovered, found.lets_through);
   let agree = firsts
      .iter()
      .all(|(_, found)| helpers(found) == helpers(&best));
   let is_lowest = ranked.iter().all(|&(_, list)| best.listeners.at <= list);
   let is_ahead = ranked
      .get(1)
      .is_none_or(|&(next, _)| top >= 3 * next || is_lowest && top > next);
   if agree && is_ahead {
      return Ok(Some(best));
   }
   Err(format!("no single on_mouse_down among {firsts:x?}"))
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Overlay {
   pub draw:  usize,
   pub args:  usize,
   pub scope: Option<Scope>,
}

impl Overlay {
   fn find(ix: &CodeMap<'_>) -> Found<Self> {
      const ARGS: std::ops::RangeInclusive<usize> = 4..=12;
      let overlay = Self::of_main_window(ix)?;
      if ARGS.contains(&overlay.args) {
         return Ok(overlay);
      }
      Err(format!(
         "the overlay is rendered from {} arguments",
         overlay.args
      ))
   }

   fn of_main_window(ix: &CodeMap<'_>) -> Found<Self> {
      const THUNK: usize = 0x40;
      const UNSPILLED: usize = 5;
      let draw = draws_overlay(ix)?;
      let dialogs = ix.text(b"overlay-dialog");
      let names_dialog = |func: &Func<'_>| func.loads().any(|text| dialogs.contains(&text));
      let lists = draw.callers().filter(names_dialog);
      if lists.is_empty() {
         return Ok(Self {
            draw:  draw.start,
            args:  arguments_on_stack(ix, &draw).unwrap_or(UNSPILLED),
            scope: None,
         });
      }
      let list = lists.one("overlay list")?;
      let thunks = list.callers().filter(|func| func.size() <= THUNK);
      let thunk = thunks.one("overlay thunk of the main window")?;
      let setup = thunk.steps();
      let leaves = setup.iter().position(|step| step.op.goes_to().is_some());
      let setup = &setup[..leaves.unwrap_or(setup.len())];
      let args = arguments_on_stack(ix, &list).map(|arity| arity.checked_sub(1));
      let args = args.unwrap_or_else(|| args_moved_by(ix.isa, setup));
      let args = args.ok_or("the overlay list takes unknown arguments")?;
      if let Some(scope) = scope_of_thunk(ix.isa, setup)
         && check_entry_for_hook(ix, list.start).is_ok()
      {
         return Ok(Self {
            draw:  list.start,
            args:  args + 1,
            scope: Some(scope),
         });
      }
      if ix.call_sites(list.start).len() > 2 {
         return Err("the main window overlay thunk is inlined and sets no scope".to_owned());
      }
      check_entry_for_hook(ix, thunk.start)?;
      Ok(Self {
         draw: thunk.start,
         args,
         scope: None,
      })
   }
}

fn scope_of_thunk(isa: Isa, setup: &[Step]) -> Option<Scope> {
   let behind_slot = usize::from(isa == Isa::Aarch64);
   let constants = setup.iter().filter_map(|step| step.op.constant());
   let scopes = constants.filter_map(|(reg, value)| {
      let negative = || i8::try_from(value).map(i8::cast_unsigned);
      Some(Scope {
         arg:   isa.position(reg)? + behind_slot,
         value: u8::try_from(value).or_else(|_| negative()).ok()?,
      })
   });
   scopes.lone()
}

fn args_moved_by(isa: Isa, setup: &[Step]) -> Option<usize> {
   let shifted = setup.iter().filter_map(|step| {
      let Op::Move { dst, src } = step.op else {
         return None;
      };
      let to = isa.position(dst)?;
      (isa.position(src)? + 1 == to).then_some(to)
   });
   let mut shifted = shifted.collect::<Vec<_>>();
   shifted.sort_unstable();
   let in_turn = shifted.windows(2).all(|pair| pair[0] + 1 == pair[1]);
   let args = shifted.last()? + usize::from(isa == Isa::Aarch64);
   in_turn.then_some(args)
}

fn draws_overlay<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   let layer = ix.only_text(b"nav-overlay-popout-layer", "overlay layer")?;
   ix.funcs(ix.uses(layer)).one("overlay draw")
}

fn makes_modal(ix: &CodeMap<'_>) -> Found<usize> {
   const ID: &[u8] = b"mana-modal";
   const CTOR: usize = 0x800;
   const PAGE: usize = 0x4000;
   let ids = ix.text(ID).into_iter();
   let whole = ids.filter(|at| ix.image.read(at + ID.len(), 1) != Some(b"-"));
   let users = whole.map(|at| ix.loaders(at..at + 1));
   let shown = users.filter(|users| users.iter().any(|func| func.size() > PAGE));
   let ctors = shown.flat_map(|users| users.filter(|func| func.size() <= CTOR).starts());
   let ctors = ctors.settled().into_iter();
   let ranked = ctors.map(|ctor| (ix.call_sites(ctor).len(), ctor));
   let makes_modal = ranked.ahead("Modal::new", 4)?;
   if takes_shared_title(ix, makes_modal)? {
      return Ok(makes_modal);
   }
   Err(format!("Modal::new {makes_modal:#x} takes no shared title"))
}

fn takes_shared_title(ix: &CodeMap<'_>, makes_modal: usize) -> Found<bool> {
   let Some(title) = ix.isa.slot_arg(0) else {
      return Ok(false);
   };
   let steps = ix.func(makes_modal)?.plain_steps();
   let titles = RegSet::along(ix.isa, &steps, title);
   Ok(steps
      .iter()
      .zip(&titles)
      .take_while(|(step, _)| !matches!(step.op, Op::Call(_)))
      .any(|(step, held)| {
         matches!(step.op, Op::Load { base, disp: 16, size: 8, .. } if held.has(base))
      }))
}

fn copies(isa: Isa, steps: &[Step], size: usize) -> bool {
   const RCX: Reg = 1;
   let counts =
      |reg: Reg| isa.arg(2) == Some(reg) || matches!(isa, Isa::X86_64 { .. }) && reg == RCX;
   let mut constants = steps.iter().filter_map(|step| step.op.constant());
   constants.any(|(reg, value)| counts(reg) && value == size as u64)
}

type Pusher = (usize, PushToVec, usize);

fn pushers(ix: &CodeMap<'_>, element_into_any: usize, size: usize) -> Vec<Pusher> {
   let func = ix.func(element_into_any).ok();
   let steps = func.map_or_else(Vec::new, |func| func.steps());
   let thunked = match steps[..] {
      [
         Step {
            op: Op::Jump(target),
            ..
         },
      ] => Some(target),
      _ => None,
   };
   let entries = std::iter::once(element_into_any).chain(thunked);
   let entries = entries.collect::<Vec<_>>();
   let callers = entries
      .iter()
      .filter_map(|&entry| ix.func(entry).ok())
      .flat_map(|entry| entry.plain_callers())
      .filter(|func| func.size() <= SETTER_LIMIT && copies(ix.isa, &func.plain_steps(), size))
      .collect::<Vec<_>>();
   let shared = callers.iter().filter_map(shared_pusher).settled();
   if !shared.is_empty() {
      return shared;
   }
   let inlined = callers
      .iter()
      .filter_map(|func| inlined_pusher(ix, func, &entries));
   inlined.settled()
}

fn pushed_vec(disp: isize) -> Option<usize> {
   let vec = usize::try_from(disp).ok();
   vec.filter(|vec| (1..0x100).contains(vec))
}

fn shared_pusher(func: &Func<'_>) -> Option<Pusher> {
   const REACH: usize = 6;
   let list = func.index().isa.arg(0)?;
   let body = func.flat_body();
   body.lines().find_map(|line| {
      let push = line.op().goes_to()?;
      let before = &body.steps[line.at.saturating_sub(REACH)..line.at];
      let Op::Offset { reg, base, disp } = before[newest_write(before, list)?].op else {
         return None;
      };
      let passes =
         matches!(line.arg(1), Val::Stack(_)) && reg == list && line.away_from_stack(base);
      let vec = pushed_vec(disp).filter(|_| passes)?;
      Some((func.start, PushToVec::Call(push), vec))
   })
}

fn inlined_pusher(ix: &CodeMap<'_>, func: &Func<'_>, entries: &[usize]) -> Option<Pusher> {
   const ELEMENT: u64 = 32;
   let (list, element) = (ix.isa.arg(0)?, ix.isa.slot_arg(0)?);
   let steps = func.plain_steps();
   let elements = RegSet::along(ix.isa, &steps, ix.isa.slot_arg(1)?);
   let calls = steps.iter().enumerate();
   let mut calls = calls.filter_map(|(at, step)| Some((at, step.op.callee()?)));
   let ((converted, into_any), (grown, grow)) = (calls.next()?, calls.next()?);
   let between = &steps[converted + 1..grown];
   let vec = handed_list(between, list, ix.isa.sp())?;
   let is_pusher = entries.contains(&into_any)
      && elements[converted].has(element)
      && grows_elements(ix, grow, list, ELEMENT);
   let vec = pushed_vec(vec).filter(|_| is_pusher)?;
   Some((func.start, PushToVec::Grow(grow), vec))
}

fn handed_list(steps: &[Step], list: Reg, sp: Reg) -> Option<isize> {
   const LEN: isize = 16;
   let mut handed = None::<(Reg, isize)>;
   let mut read = Vec::new();
   for step in steps {
      if let Some((_, from)) = step.op.load() {
         let from = match handed {
            Some((base, disp)) if from.base == list => Place::word(base, disp + from.disp),
            _ => from,
         };
         read.push(from);
      }
      handed = match (step.op, step.moved_base, handed) {
         (Op::Offset { reg, base, disp }, ..) if reg == list => Some((base, disp)),
         (Op::Move { dst, src }, ..) if dst == list => Some((src, 0)),
         (_, Some((reg, by)), Some((base, disp))) if reg == list => Some((base, disp + by)),
         (.., handed) => handed.filter(|_| !step.sets(list)),
      };
   }
   let (base, disp) = handed.filter(|&(base, _)| base != sp)?;
   read
      .contains(&Place::word(base, disp + LEN))
      .then_some(disp)
}

pub fn box_name_call(ix: &CodeMap<'_>) -> Found<usize> {
   const CAROUSEL: &[u8] = b"game-server-shop-carousel";
   const NONE: u64 = 0xFF;
   let texts = ix.text(CAROUSEL);
   let users = ix.text_users(CAROUSEL).into_iter();
   let named = users.flat_map(|func| {
      let body = func.flat_body();
      let calls = body.calls().filter(|(line, _)| {
         let is_id = matches!(line.after_slot(1), Val::Addr(text) if texts.contains(&text));
         is_id && line.after_slot(2) == Val::Imm(CAROUSEL.len() as u64)
      });
      calls.map(|(_, callee)| callee).collect::<Vec<_>>()
   });
   let box_name_call = named.agreed("Div::id with the id of the carousel")?;
   let looks_for_none = ix.func(box_name_call)?.has(|op| {
      match op {
         Op::Cmp { value, .. } => value == NONE,
         op => {
            op.compares()
               .is_some_and(|(place, value)| place.size == 1 && value == NONE)
         },
      }
   });
   if looks_for_none {
      return Ok(box_name_call);
   }
   Err(format!(
      "{box_name_call:#x} never looks for an element without an id"
   ))
}

fn subtitle(ix: &CodeMap<'_>, setters: &[Func<'_>], size: usize) -> Found<usize> {
   const STRING: usize = 24;
   let modal = ix.isa.takes(0)?;
   let ranked = setters.iter().filter_map(|setter| {
      let field = replaced_text(ix, &setter.plain_steps(), modal)?;
      let field = usize::try_from(field).ok();
      let field = field.filter(|field| field + STRING <= size)?;
      Some((ix.call_sites(setter.start).len(), field))
   });
   ranked.ahead("giving a Modal its subtitle", 2)
}

fn replaced_text(ix: &CodeMap<'_>, steps: &[Step], modal: Reg) -> Option<isize> {
   (0..steps.len()).find_map(|at| {
      if let Some(tag) = tested_tag(&steps[at..]) {
         let moved = match steps[..at].last().map(|step| step.op) {
            Some(Op::Offset { reg, base, disp }) if [reg, base] == [tag.base; 2] => disp,
            _ => 0,
         };
         return Some(tag.disp + moved);
      }
      let Op::Offset { reg, base, disp } = steps[at].op else {
         return None;
      };
      let helper = steps.get(at + 1)?.op.callee()?;
      let tag = tested_tag(&ix.func(helper).ok()?.head(2))?;
      ([reg, base] == [modal; 2] && tag == Place::byte(modal, 0)).then_some(disp)
   })
}

fn tested_tag(steps: &[Step]) -> Option<Place> {
   const NONE: u64 = 0xFF;
   let [read, test, ..] = steps else {
      return None;
   };
   let (reg, tag) = read.op.load().filter(|(_, tag)| tag.size == 1)?;
   (test.op == Op::Cmp { reg, value: NONE }).then_some(tag)
}

fn runs_on_close(setters: &[Func<'_>], size: usize, sp: Reg) -> Found<usize> {
   const SHORT: usize = 0x140;
   const CLOSURE: usize = 16;
   let short = setters.iter().filter(|setter| setter.size() <= SHORT);
   let closures = short.flat_map(|setter| {
      let body = setter.flat_body();
      let words = body.lines().flat_map(|line| {
         let stores = line.op().stores();
         stores.filter_map(move |(value, place)| {
            let is_word = matches!(value, Value::Reg(_)) && place.size == 8;
            is_word.then(|| (place, matches!(line.value(value), Val::Addr(_))))
         })
      });
      let words = words.collect::<Vec<_>>();
      let closures = words.iter().filter(|(data, _)| {
         let vtable = (data.next(), true);
         data.base != sp && words.contains(&vtable)
      });
      let fields = closures.filter_map(|(data, _)| data.field());
      fields.filter(|field| field + CLOSURE <= size).settled()
   });
   closures
      .tally()
      .into_iter()
      .ahead("where a modal keeps on_close", 4)
}

fn scale(ix: &CodeMap<'_>, makes_modal: usize, size: usize) -> Found<usize> {
   const REACH: usize = 12;
   let callers = ix.func(makes_modal)?.callers().into_iter();
   let set = callers.flat_map(|caller| {
      let body = caller.body();
      let built = body.calls().filter(|&(_, callee)| callee == makes_modal);
      let set = built.flat_map(|(call, _)| {
         let next = body.after(call.at).take(REACH);
         let next = next.take_while(|line| line.op().goes_to().is_none());
         let bytes = next.filter_map(|line| {
            let Val::Stack(modal) = call.reg(ix.isa.sret()) else {
               return None;
            };
            let (_, into) = line.op().store().filter(|(_, into)| into.size == 1)?;
            usize::try_from(line.on_stack(into)? - modal).ok()
         });
         bytes.filter(|&field| field < size).settled()
      });
      set.collect::<Vec<_>>()
   });
   set.tally()
      .into_iter()
      .ahead("keeping how big a Modal is", 4)
}

fn outside_click(
   ix: &CodeMap<'_>,
   overlay: &Func<'_>,
   div: &ShapeOfDiv,
   outlined: bool,
) -> Found<CloseWay> {
   const REACH: usize = 0x400;
   const LEVELS: usize = 3;
   let near = behind_backdrop(ix, overlay, REACH)?;
   let mut ways = ix
      .reached(near, REACH, LEVELS)
      .filter_map(|func| runs_on_press(ix, &func, div.interactivity.bytes, outlined));
   ways
      .next()
      .ok_or_else(|| "no on_mouse_down behind the backdrop".to_owned())
}

fn behind_backdrop(ix: &CodeMap<'_>, overlay: &Func<'_>, reach: usize) -> Found<Vec<usize>> {
   const BACKDROP: &[u8] = b"backdrop";
   let steps = overlay.steps();
   let names_backdrop = |step: &&Step| {
      let address = step.op.address();
      address.is_some_and(|(_, text)| ix.image.read(text, BACKDROP.len()) == Some(BACKDROP))
   };
   let named = steps.iter().filter(names_backdrop).map(|step| step.at);
   let from = named.single("backdrop in the overlay")?;
   let near = steps
      .iter()
      .filter(|step| (from..from + reach).contains(&step.at));
   Ok(near.filter_map(|step| step.op.callee()).collect())
}

fn runs_on_press(
   ix: &CodeMap<'_>,
   func: &Func<'_>,
   input_bytes: usize,
   outlined: bool,
) -> Option<CloseWay> {
   let (vtable, listeners) = registration(ix, func, input_bytes)?;
   let listener = ix.func(ix.image.one_word_from(vtable + 0x28)?).ok()?;
   let code = if outlined {
      listener.plain_steps()
   } else {
      listener.steps()
   };
   heard_by(ix, &code, listeners)
}

fn registration(
   ix: &CodeMap<'_>,
   func: &Func<'_>,
   input_bytes: usize,
) -> Option<(usize, Listeners)> {
   let (element, phase) = (ix.isa.arg(0)?, ix.isa.arg(2)?);
   ix.isa.arg(1)?;
   ix.isa.arg(3)?;
   let steps = func.plain_steps();
   shared_push(ix, func, &steps, [element, phase], input_bytes)
      .or_else(|| inlined_push(ix, &steps, element, input_bytes))
}

fn heard_by(ix: &CodeMap<'_>, code: &[Step], listeners: Listeners) -> Option<CloseWay> {
   const HEAD: usize = 6;
   const NEAR: usize = 3;
   const REACH: usize = 6;
   let isa = ix.isa;
   let (element, event) = (isa.arg(0)?, isa.arg(1)?);
   let (phase, hit_area) = (isa.arg(2)?, isa.arg(3)?);
   if !code
      .iter()
      .take(HEAD)
      .any(|step| tests_register(ix, step, phase))
   {
      return None;
   }
   let passes_hitbox = Op::Move {
      dst: element,
      src: hit_area,
   };
   let passed = code.iter().position(|step| step.op == passes_hitbox)?;
   let (at, hovered) = code
      .iter()
      .enumerate()
      .skip(passed)
      .take(NEAR)
      .find_map(|(at, step)| Some((at, step.op.callee()?)))?;
   let button = code[..at].iter().find_map(|step| {
      let (_, from) = step.op.load()?;
      from
         .field()
         .filter(|_| from.base == event && from.size == 1)
   })?;
   if !ix.image.is_made_of_code(hovered) {
      return None;
   }
   let after = &code[at + 1..code.len().min(at + 1 + REACH)];
   let branch = after.iter().position(|step| step.op.is_branch())?;
   let lets_through = cleared_byte(isa, &after[branch + 1..])?;
   Some(CloseWay {
      listeners,
      hovered,
      lets_through,
      button,
   })
}

fn tests_register(ix: &CodeMap<'_>, step: &Step, wanted: Reg) -> bool {
   match step.native {
      Native::X86(Mnemonic::Test) => {
         ix.x86(step).is_some_and(|insn| {
            let tested = [insn.op0_register(), insn.op1_register()];
            tested.map(gpr) == [Some(wanted); 2]
         })
      },
      Native::Arm64(Insn::Cbz { rt, .. } | Insn::Tbz { rt, bit: 0, .. }) => rt == wanted,
      _ => false,
   }
}

fn cleared_byte(isa: Isa, steps: &[Step]) -> Option<usize> {
   const MOST_WINDOW: usize = 0x10000;
   let mut zeroed = RegSet::default();
   for step in steps {
      if let Some((value, flag)) = step.op.store()
         && flag.size == 1
         && (isa.is_zero(value) || zeroed.holds(value))
         && let Some(field) = flag.field().filter(|&field| field < MOST_WINDOW)
      {
         return Some(field);
      }
      zeroed.lose(isa, step);
      if let Op::Imm { reg, value: 0 } = step.op {
         zeroed.add(reg);
      }
   }
   None
}

fn listeners_at(disp: isize, input_bytes: usize) -> Option<usize> {
   const VEC: usize = 0x18;
   let list = usize::try_from(disp).ok();
   list.filter(|&list| list > 0 && list + VEC <= input_bytes)
}

fn shared_push(
   ix: &CodeMap<'_>,
   func: &Func<'_>,
   steps: &[Step],
   [element, phase]: [Reg; 2],
   input_bytes: usize,
) -> Option<(usize, Listeners)> {
   let passes_vtable = |step: &Step| step.op.address().filter(|&(reg, _)| reg == phase);
   let at = steps
      .iter()
      .rposition(|step| passes_vtable(step).is_some())?;
   let (_, vtable) = passes_vtable(&steps[at])?;
   let held = RegSet::along(ix.isa, steps, element);
   let listeners = steps.iter().zip(held).find_map(|(step, held)| {
      match step.op {
         Op::Offset { base, disp, .. } if held.has(base) => listeners_at(disp, input_bytes),
         _ => None,
      }
   })?;
   let push = steps[at + 1..].iter().find_map(|step| {
      match step.op {
         Op::Jump(target) if func.holds(target) => None,
         op => op.goes_to(),
      }
   })?;
   let listeners = Listeners {
      at:   listeners,
      push: PushToVec::Call(push),
   };
   ix.image
      .is_made_of_code(push)
      .then_some((vtable, listeners))
}

fn inlined_push(
   ix: &CodeMap<'_>,
   steps: &[Step],
   element: Reg,
   input_bytes: usize,
) -> Option<(usize, Listeners)> {
   const LEN: isize = 16;
   let held = RegSet::along(ix.isa, steps, element);
   let (at, listeners, grow) = (1..steps.len()).find_map(|at| {
      let grow = steps[at].op.callee()?;
      let Op::Offset { reg, base, disp } = steps[at - 1].op else {
         return None;
      };
      let listeners = listeners_at(disp, input_bytes)?;
      let mut before = steps[..at - 1].iter().zip(&held);
      let reads_len = before.any(|(step, held)| {
         let read = step.op.load().map(|(_, from)| from);
         read.is_some_and(|from| held.has(from.base) && from == Place::word(from.base, disp + LEN))
      });
      (reg == element && held[at - 1].has(base) && reads_len).then_some((at, listeners, grow))
   })?;
   let mut before = steps[..at].iter().rev();
   let (_, vtable) = before.find_map(|step| step.op.address())?;
   let listeners = Listeners {
      at:   listeners,
      push: pair_push(ix, grow)?,
   };
   Some((vtable, listeners))
}

pub fn frame_of_animation(ix: &CodeMap<'_>) -> Found<usize> {
   const NEAR: usize = 28;
   const INLINED: usize = 64;
   animation_frame_within(ix, NEAR)
      .or_else(|err| animation_frame_within(ix, INLINED).map_err(|_| err))
}

fn animation_frame_within(ix: &CodeMap<'_>, root_steps: usize) -> Found<usize> {
   const LEVELS: usize = 4;
   const SEEN_LIMIT: usize = 96;
   const MOST_FRAME: usize = 260;
   let scrim = ix.only_text(b"modal-layer-scrim", "scrim of a modal")?;
   let is_func = |&callee: &usize| ix.func(callee).is_ok();
   let callees = |caller: usize| {
      let calls = ix
         .func(caller)
         .map_or_else(|_| Vec::new(), |func| func.calls());
      let calls = calls.into_iter().filter(|&callee| callee != caller);
      calls.filter(is_func).settled()
   };
   let near_scrim = ix.uses(scrim).flat_map(|site| {
      let steps = ix.function(site).map_or_else(Vec::new, |func| func.steps());
      let behind = steps.into_iter().skip_while(move |step| step.at != site);
      behind.skip(1).take(root_steps)
   });
   let mut level = near_scrim
      .filter_map(|step| step.op.callee())
      .filter(is_func)
      .settled();
   let mut seen = level.iter().copied().collect::<HashSet<_>>();
   let mut notifying = Vec::new();
   for _ in 0..LEVELS {
      let mut next = Vec::new();
      for caller in level {
         if seen.len() > SEEN_LIMIT {
            break;
         }
         let (notifiers, others): (Vec<_>, Vec<_>) = callees(caller)
            .into_iter()
            .partition(|&callee| notifies(ix, callee));
         notifying.extend(notifiers.into_iter().map(|callee| (caller, callee)));
         next.extend(others.into_iter().filter(|&callee| seen.insert(callee)));
      }
      level = next;
   }
   let notify = notifying
      .iter()
      .map(|&(_, callee)| callee)
      .agreed("on_next_frame_notify")?;
   let parents = notifying.iter().map(|&(caller, _)| caller).settled();
   let siblings = parents.iter().flat_map(|&parent| callees(parent)).settled();
   let is_small = |func: &Func<'_>| func.size() <= MOST_FRAME && !parents.contains(&func.start);
   let frames = ix.func(notify)?.callers().filter(is_small).filter(|func| {
      let calls = callees(func.start);
      (3..=5).contains(&calls.len())
         && calls.contains(&notify)
         && calls.iter().all(|callee| siblings.contains(callee))
         && hands_window_on(func, notify)
   });
   Ok(frames.one("animation_frame")?.start)
}

fn hands_window_on(func: &Func<'_>, notify: usize) -> bool {
   let isa = func.index().isa;
   let steps = func.steps();
   isa.arg(0).is_some_and(|window| {
      let held = RegSet::along(isa, &steps, window);
      let mut lines = steps.iter().zip(held);
      lines.any(|(step, held)| step.op.goes_to() == Some(notify) && held.has(window))
   })
}

pub(super) fn notifies(ix: &CodeMap<'_>, start: usize) -> bool {
   const SIZES: std::ops::RangeInclusive<usize> = 80..=640;
   const ENTITY: [Val; 2] = [Val::Imm(12), Val::Imm(4)];
   let func = ix.func(start).ok();
   let Some(func) = func.filter(|func| SIZES.contains(&func.size())) else {
      return false;
   };
   let body = func.flat_body();
   let is_indirect = |step: &Step| {
      match step.native {
         Native::X86(Mnemonic::Call) => {
            let insn = ix.x86(step);
            insn.is_some_and(|insn| insn.flow_control() == FlowControl::IndirectCall)
         },
         Native::Arm64(insn) => matches!(insn, Insn::Blr { .. }),
         _ => false,
      }
   };
   let mut calls = body.calls();
   calls.any(|(line, _)| [line.arg(0), line.arg(1)] == ENTITY) && body.steps.iter().any(is_indirect)
}
