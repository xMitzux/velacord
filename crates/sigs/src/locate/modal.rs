use std::collections::{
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
      Func,
      Index,
      Isa,
      Native,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
      flow::Val,
      last_write,
   },
   layout,
   locate::{
      entry_hookable,
      fields,
      gpui_layout::DivLayout,
      hosted_type,
      scroll::{
         Listeners,
         VecPush,
         grows_elements,
         pair_push,
      },
      stack_arity,
      terms::gpr,
   },
   pick::Pick,
};

const BUTTON_TYPE: &[u8] = b"mana_gpui::components::button::Button";
const MOST_SETTER: usize = 0x180;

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
   pub push:     VecPush,
   pub window:   WindowCalls,
   pub name_div: usize,
   pub dismiss:  Dismiss,
   pub places:   ModalLayout,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ModalLayout {
   pub subtitle: usize,
   pub closed:   usize,
   pub scale:    usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Scope {
   pub arg:   usize,
   pub value: u8,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Dismiss {
   pub listeners: Listeners,
   pub hovered:   usize,
   pub passes_on: usize,
   pub button:    usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct HitboxBehavior {
   pub offset:        usize,
   pub should_insert: usize,
   pub insert_hitbox: usize,
}

pub fn hitbox_behavior(
   ix: &Index<'_>,
   div: &DivLayout,
   mouse_down_listeners: usize,
) -> Found<HitboxBehavior> {
   const HEAD: usize = 3;
   const MAX_SIZE: usize = 0x300;
   const MIN_CHECKS: usize = 8;
   const AFTER_CHECK: usize = 16;
   const BEFORE_INSERT: usize = 6;
   let first = ix.isa.arg(0).ok_or("no argument registers")?;
   let behavior_check = |step: &Step| -> Option<usize> {
      let offset = match step.op {
         Op::CmpMem {
            base,
            offset,
            size: 1,
            value: 0,
         }
         | Op::Load {
            base,
            offset,
            size: 1,
            ..
         } if base == first => offset,
         _ => return None,
      };
      usize::try_from(offset)
         .ok()
         .filter(|&offset| offset > mouse_down_listeners && offset < div.interactivity.bytes)
   };
   let listener_len = mouse_down_listeners..mouse_down_listeners + 0x18;
   let checks_listeners = |steps: &[Step]| {
      let mut wide = HashSet::new();
      let mut down = false;
      for step in steps {
         if let Op::CmpMem {
            base,
            offset,
            size: 8 | 4,
            value: 0,
         }
         | Op::Load {
            base,
            offset,
            size: 8 | 4,
            ..
         } = step.op
            && base == first
            && let Ok(offset) = usize::try_from(offset)
            && offset < div.interactivity.bytes
         {
            down |= listener_len.contains(&offset);
            wide.insert(offset);
         }
      }
      down && wide.len() >= MIN_CHECKS
   };
   let candidates = ix
      .heads(HEAD, |head| {
         head
            .iter()
            .take(2)
            .any(|step| behavior_check(step).is_some())
      })
      .filter(|func| func.size() <= MAX_SIZE && checks_listeners(&func.steps()));
   let mut found = Vec::new();
   for func in candidates.iter() {
      let Some(offset) = func.head(HEAD).iter().take(2).find_map(behavior_check) else {
         continue;
      };
      let mut inserts = BTreeSet::new();
      for caller in func.callers().iter() {
         let steps = caller.steps();
         for (at, step) in steps.iter().enumerate() {
            if step.op != Op::Call(func.start) {
               continue;
            }
            let window = &steps[at + 1..steps.len().min(at + 1 + AFTER_CHECK)];
            let Some(load) = window.iter().position(|step| {
               matches!(step.op, Op::Load { reg, offset: read, size: 1, .. }
                  if usize::try_from(read) == Ok(offset)
                     && ix.isa.position(reg).is_some())
            }) else {
               continue;
            };
            let insert = window[load + 1..]
               .iter()
               .take(BEFORE_INSERT)
               .find_map(|step| {
                  match step.op {
                     Op::Call(target) if target != func.start => Some(target),
                     _ => None,
                  }
               });
            inserts.extend(insert);
         }
      }
      if let [insert_hitbox] = inserts.into_iter().collect::<Vec<_>>()[..] {
         found.push(HitboxBehavior {
            offset,
            should_insert: func.start,
            insert_hitbox,
         });
      }
   }
   let offsets = found
      .iter()
      .map(|found| found.offset)
      .collect::<BTreeSet<_>>();
   if offsets.len() != 1 {
      return Err(format!("hitbox behavior: {found:x?}"));
   }
   found
      .first()
      .copied()
      .ok_or_else(|| "hitbox behavior not found".to_owned())
}

pub fn modal(ix: &Index<'_>, div_into_any: usize, div: &DivLayout) -> Found<Modal> {
   let modal_new = modal_new(ix)?;
   let (modal_into_any, size) = fields::boxed(ix, &hosted_type(ix, "modal::Modal"), "Modal")?;
   let (button_into_any, _) = fields::boxed(ix, &ix.text(BUTTON_TYPE), "Button")?;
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
   let builders = ix.func(modal_new)?.callers();
   let called = builders.iter().flat_map(Func::calls).settled();
   let setters = called.into_iter().filter_map(|callee| {
      let setter = ix.func(callee).ok()?;
      let fits = callee != modal_new && setter.size() <= MOST_SETTER;
      (fits && copies(ix.isa, &setter.flat_steps(), size)).then_some(setter)
   });
   let setters = setters.collect::<Vec<_>>();
   let overlay = Overlay::find(ix)?;
   Ok(Modal {
      name_div: div_id(ix)?,
      dismiss: dismiss(ix, div)?,
      places: ModalLayout {
         subtitle: subtitle(ix, &setters, size)?,
         closed:   on_close(&setters, size, ix.isa.sp())?,
         scale:    scale(ix, modal_new, size)?,
      },
      overlay,
      push: vec_push_any,
      window: WindowCalls {
         make:   modal_new,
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

pub fn deferred(ix: &Index<'_>) -> Found<Deferred> {
   const TOP_BAND: u64 = 0x5000_0000;
   const REACH: usize = 60;
   let child = ix.isa.slot_arg(0).ok_or("no argument registers")?;
   let mut found = BTreeSet::new();
   for func in ix.literal(b"overlay-dialog").iter() {
      let steps = func.steps();
      for (at, step) in steps.iter().enumerate() {
         let Op::Imm {
            reg: band,
            value: TOP_BAND,
         } = step.op
         else {
            continue;
         };
         let (mut priority, mut element) = (None, None);
         for step in steps[at + 1..].iter().take(REACH) {
            match step.op {
               Op::Store {
                  value: Value::Reg(value),
                  base,
                  offset,
                  size: 8,
               } if value == band => priority = Some((base, offset)),
               Op::Offset { reg, base, offset } if reg == child => element = Some((base, offset)),
               Op::Move { dst, src } if dst == child => element = Some((src, 0)),
               Op::Call(target) => {
                  if let (Some((base, at)), Some((from, start))) = (priority, element)
                     && base == from
                     && let Ok(priority) = usize::try_from(at - start)
                  {
                     found.insert((target, priority));
                  }
                  break;
               },
               _ => {},
            }
         }
      }
   }
   let (into_any, priority) = found.into_iter().single("deferred element")?;
   if priority != layout::ANY_ELEMENT {
      return Err(format!(
         "deferred element keeps its priority at {priority:#x}"
      ));
   }
   Ok(Deferred { into_any, priority })
}

pub fn dismiss(ix: &Index<'_>, div: &DivLayout) -> Found<Dismiss> {
   let of_backdrop = |outlined: bool| {
      let draw = overlay_draw(ix)?;
      backdrop_dismiss(ix, &draw, div, outlined)
   };
   let of_div = |err: String| interactivity_dismiss(ix, div)?.ok_or(err);
   of_backdrop(false)
      .or_else(of_div)
      .or_else(|err| of_backdrop(true).map_err(|_| err))
}

fn interactivity_dismiss(ix: &Index<'_>, div: &DivLayout) -> Found<Option<Dismiss>> {
   const CLEARED_ARENA: &[u8] = b"attempted to dereference an ArenaRef after its Arena was cleared";
   const SHORT: usize = 24;
   const REACH: usize = 5;
   let element = ix.isa.takes(0)?;
   let ends_with_interactivity = |steps: &[Step]| {
      let read = steps[0].op.load();
      let is_field = read.is_some_and(|(reg, field)| {
         reg == ix.isa.ret()
            && field == Place::word(element, field.offset)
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
         .then(|| on_mouse_down(ix, &func, div.interactivity.bytes, false))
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
   let helpers = |found: &Dismiss| (found.hovered, found.passes_on);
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
   fn find(ix: &Index<'_>) -> Found<Self> {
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

   fn of_main_window(ix: &Index<'_>) -> Found<Self> {
      const THUNK: usize = 0x40;
      const UNSPILLED: usize = 5;
      let draw = overlay_draw(ix)?;
      let dialogs = ix.text(b"overlay-dialog");
      let names_dialog = |func: &Func<'_>| {
         let loads = func.loads();
         loads.iter().any(|text| dialogs.contains(text))
      };
      let lists = draw.callers().filter(names_dialog);
      if lists.is_empty() {
         return Ok(Self {
            draw:  draw.start,
            args:  stack_arity(ix, &draw).unwrap_or(UNSPILLED),
            scope: None,
         });
      }
      let list = lists.one("overlay list")?;
      let thunks = list.callers().filter(|func| func.size() <= THUNK);
      let thunk = thunks.one("overlay thunk of the main window")?;
      let setup = thunk.steps();
      let leaves = setup.iter().position(|step| step.op.goes_to().is_some());
      let setup = &setup[..leaves.unwrap_or(setup.len())];
      let args = stack_arity(ix, &list).map(|arity| arity.checked_sub(1));
      let args = args.unwrap_or_else(|| shifted_args(ix.isa, setup));
      let args = args.ok_or("the overlay list takes unknown arguments")?;
      if let Some(scope) = thunk_scope(ix.isa, setup)
         && entry_hookable(ix, list.start).is_ok()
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
      entry_hookable(ix, thunk.start)?;
      Ok(Self {
         draw: thunk.start,
         args,
         scope: None,
      })
   }
}

fn thunk_scope(isa: Isa, setup: &[Step]) -> Option<Scope> {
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

fn shifted_args(isa: Isa, setup: &[Step]) -> Option<usize> {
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

fn overlay_draw<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   const LAYER: &[u8] = b"nav-overlay-popout-layer";
   let layer = ix.text(LAYER).into_iter().single("overlay layer")?;
   ix.loaders(layer..layer + 1).one("overlay draw")
}

fn modal_new(ix: &Index<'_>) -> Found<usize> {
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
   let modal_new = ranked.ahead("Modal::new", 4)?;
   if takes_shared_title(ix, modal_new)? {
      return Ok(modal_new);
   }
   Err(format!("Modal::new {modal_new:#x} takes no shared title"))
}

fn takes_shared_title(ix: &Index<'_>, modal_new: usize) -> Found<bool> {
   let Some(title) = ix.isa.slot_arg(0) else {
      return Ok(false);
   };
   let steps = ix.func(modal_new)?.flat_steps();
   let titles = RegSet::along(ix.isa, &steps, title);
   Ok(steps
      .iter()
      .zip(&titles)
      .take_while(|(step, _)| !matches!(step.op, Op::Call(_)))
      .any(|(step, held)| {
         matches!(step.op, Op::Load { base, offset: 16, size: 8, .. } if held.has(base))
      }))
}

fn copies(isa: Isa, steps: &[Step], size: usize) -> bool {
   const RCX: Reg = 1;
   let counts =
      |reg: Reg| isa.arg(2) == Some(reg) || matches!(isa, Isa::X86_64 { .. }) && reg == RCX;
   let mut constants = steps.iter().filter_map(|step| step.op.constant());
   constants.any(|(reg, value)| counts(reg) && value == size as u64)
}

type Pusher = (usize, VecPush, usize);

fn pushers(ix: &Index<'_>, element_into_any: usize, size: usize) -> Vec<Pusher> {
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
      .flat_map(|entry| entry.flat_callers())
      .filter(|func| func.size() <= MOST_SETTER && copies(ix.isa, &func.flat_steps(), size))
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

fn pushed_vec(offset: isize) -> Option<usize> {
   let vec = usize::try_from(offset).ok();
   vec.filter(|vec| (1..0x100).contains(vec))
}

fn shared_pusher(func: &Func<'_>) -> Option<Pusher> {
   const REACH: usize = 6;
   let list = func.index().isa.arg(0)?;
   let body = func.flat_body();
   body.lines().find_map(|line| {
      let push = line.op().goes_to()?;
      let before = &body.steps[line.at.saturating_sub(REACH)..line.at];
      let Op::Offset { reg, base, offset } = before[last_write(before, list)?].op else {
         return None;
      };
      let passes = matches!(line.arg(1), Val::Stack(_)) && reg == list && line.off_stack(base);
      let vec = pushed_vec(offset).filter(|_| passes)?;
      Some((func.start, VecPush::Call(push), vec))
   })
}

fn inlined_pusher(ix: &Index<'_>, func: &Func<'_>, entries: &[usize]) -> Option<Pusher> {
   const ELEMENT: u64 = 32;
   const LEN: isize = 16;
   let (list, element) = (ix.isa.arg(0)?, ix.isa.slot_arg(0)?);
   let steps = func.flat_steps();
   let elements = RegSet::along(ix.isa, &steps, ix.isa.slot_arg(1)?);
   let calls = steps.iter().enumerate();
   let mut calls = calls.filter_map(|(at, step)| Some((at, step.op.callee()?)));
   let ((converted, into_any), (grown, grow)) = (calls.next()?, calls.next()?);
   let Op::Offset { reg, base, offset } = steps[grown - 1].op else {
      return None;
   };
   let reads_len = steps[converted..grown].iter().any(|step| {
      let read = step.op.load().map(|(_, from)| from);
      read.is_some_and(|from| {
         from.base != ix.isa.sp() && from == Place::word(from.base, offset + LEN)
      })
   });
   let is_pusher = entries.contains(&into_any)
      && elements[converted].has(element)
      && reg == list
      && base != ix.isa.sp()
      && reads_len
      && grows_elements(ix, grow, list, ELEMENT);
   let vec = pushed_vec(offset).filter(|_| is_pusher)?;
   Some((func.start, VecPush::Grow(grow), vec))
}

pub fn div_id(ix: &Index<'_>) -> Found<usize> {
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
   let div_id = named.agreed("Div::id with the id of the carousel")?;
   let looks_for_none = ix.func(div_id)?.has(|op| {
      match op {
         Op::Cmp { value, .. } => value == NONE,
         op => {
            op.compares()
               .is_some_and(|(place, value)| place.size == 1 && value == NONE)
         },
      }
   });
   if looks_for_none {
      return Ok(div_id);
   }
   Err(format!(
      "{div_id:#x} never looks for an element without an id"
   ))
}

fn subtitle(ix: &Index<'_>, setters: &[Func<'_>], size: usize) -> Found<usize> {
   const STRING: usize = 24;
   let modal = ix.isa.takes(0)?;
   let ranked = setters.iter().filter_map(|setter| {
      let field = replaced_text(ix, &setter.flat_steps(), modal)?;
      let field = usize::try_from(field).ok();
      let field = field.filter(|field| field + STRING <= size)?;
      Some((ix.call_sites(setter.start).len(), field))
   });
   ranked.ahead("Modal subtitle setter", 2)
}

fn replaced_text(ix: &Index<'_>, steps: &[Step], modal: Reg) -> Option<isize> {
   (0..steps.len()).find_map(|at| {
      if let Some(tag) = tested_tag(&steps[at..]) {
         let moved = match steps[..at].last().map(|step| step.op) {
            Some(Op::Offset { reg, base, offset }) if [reg, base] == [tag.base; 2] => offset,
            _ => 0,
         };
         return Some(tag.offset + moved);
      }
      let Op::Offset { reg, base, offset } = steps[at].op else {
         return None;
      };
      let helper = steps.get(at + 1)?.op.callee()?;
      let tag = tested_tag(&ix.func(helper).ok()?.head(2))?;
      ([reg, base] == [modal; 2] && tag == Place::byte(modal, 0)).then_some(offset)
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

fn on_close(setters: &[Func<'_>], size: usize, sp: Reg) -> Found<usize> {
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
      .ahead("Modal on_close store", 4)
}

fn scale(ix: &Index<'_>, modal_new: usize, size: usize) -> Found<usize> {
   const REACH: usize = 12;
   let callers = ix.func(modal_new)?.callers().into_iter();
   let set = callers.flat_map(|caller| {
      let body = caller.body();
      let built = body.calls().filter(|&(_, callee)| callee == modal_new);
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
   set.tally().into_iter().ahead("Modal size store", 4)
}

fn backdrop_dismiss(
   ix: &Index<'_>,
   overlay: &Func<'_>,
   div: &DivLayout,
   outlined: bool,
) -> Found<Dismiss> {
   const REACH: usize = 0x400;
   const LEVELS: usize = 3;
   let mut level = behind_backdrop(ix, overlay, REACH)?;
   let mut seen = HashSet::new();
   for _ in 0..LEVELS {
      let mut deeper = Vec::new();
      for callee in level {
         if !seen.insert(callee) {
            continue;
         }
         let small = ix.func(callee).ok().filter(|func| func.size() <= REACH);
         let Some(func) = small else {
            continue;
         };
         if let Some(found) = on_mouse_down(ix, &func, div.interactivity.bytes, outlined) {
            return Ok(found);
         }
         deeper.extend(func.calls());
      }
      level = deeper;
   }
   Err("no on_mouse_down behind the backdrop".to_owned())
}

fn behind_backdrop(ix: &Index<'_>, overlay: &Func<'_>, reach: usize) -> Found<Vec<usize>> {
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

fn on_mouse_down(
   ix: &Index<'_>,
   func: &Func<'_>,
   interactivity_size: usize,
   outlined: bool,
) -> Option<Dismiss> {
   let (vtable, listeners) = registration(ix, func, interactivity_size)?;
   let listener = ix.func(ix.image.read_usize(vtable + 0x28)?).ok()?;
   let code = if outlined {
      listener.flat_steps()
   } else {
      listener.steps()
   };
   heard_by(ix, &code, listeners)
}

fn registration(
   ix: &Index<'_>,
   func: &Func<'_>,
   interactivity_size: usize,
) -> Option<(usize, Listeners)> {
   let (element, phase) = (ix.isa.arg(0)?, ix.isa.arg(2)?);
   ix.isa.arg(1)?;
   ix.isa.arg(3)?;
   let steps = func.flat_steps();
   shared_push(ix, func, &steps, [element, phase], interactivity_size)
      .or_else(|| inlined_push(ix, &steps, element, interactivity_size))
}

fn heard_by(ix: &Index<'_>, code: &[Step], listeners: Listeners) -> Option<Dismiss> {
   const HEAD: usize = 6;
   const NEAR: usize = 3;
   const REACH: usize = 6;
   let isa = ix.isa;
   let (element, event) = (isa.arg(0)?, isa.arg(1)?);
   let (phase, hitbox) = (isa.arg(2)?, isa.arg(3)?);
   if !code
      .iter()
      .take(HEAD)
      .any(|step| tests_register(ix, step, phase))
   {
      return None;
   }
   let passes_hitbox = Op::Move {
      dst: element,
      src: hitbox,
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
   if !ix.image.is_code(hovered) {
      return None;
   }
   let after = &code[at + 1..code.len().min(at + 1 + REACH)];
   let branch = after.iter().position(|step| step.op.is_branch())?;
   let passes_on = cleared_byte(isa, &after[branch + 1..])?;
   Some(Dismiss {
      listeners,
      hovered,
      passes_on,
      button,
   })
}

fn tests_register(ix: &Index<'_>, step: &Step, wanted: Reg) -> bool {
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

fn listeners_at(offset: isize, interactivity_size: usize) -> Option<usize> {
   const VEC: usize = 0x18;
   let list = usize::try_from(offset).ok();
   list.filter(|&list| list > 0 && list + VEC <= interactivity_size)
}

fn shared_push(
   ix: &Index<'_>,
   func: &Func<'_>,
   steps: &[Step],
   [element, phase]: [Reg; 2],
   interactivity_size: usize,
) -> Option<(usize, Listeners)> {
   let passes_vtable = |step: &Step| step.op.address().filter(|&(reg, _)| reg == phase);
   let at = steps
      .iter()
      .rposition(|step| passes_vtable(step).is_some())?;
   let (_, vtable) = passes_vtable(&steps[at])?;
   let held = RegSet::along(ix.isa, steps, element);
   let listeners = steps.iter().zip(held).find_map(|(step, held)| {
      match step.op {
         Op::Offset { base, offset, .. } if held.has(base) => {
            listeners_at(offset, interactivity_size)
         },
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
      push: VecPush::Call(push),
   };
   ix.image.is_code(push).then_some((vtable, listeners))
}

fn inlined_push(
   ix: &Index<'_>,
   steps: &[Step],
   element: Reg,
   interactivity_size: usize,
) -> Option<(usize, Listeners)> {
   const LEN: isize = 16;
   let held = RegSet::along(ix.isa, steps, element);
   let (at, listeners, grow) = (1..steps.len()).find_map(|at| {
      let grow = steps[at].op.callee()?;
      let Op::Offset { reg, base, offset } = steps[at - 1].op else {
         return None;
      };
      let listeners = listeners_at(offset, interactivity_size)?;
      let mut before = steps[..at - 1].iter().zip(&held);
      let reads_len = before.any(|(step, held)| {
         let read = step.op.load().map(|(_, from)| from);
         read
            .is_some_and(|from| held.has(from.base) && from == Place::word(from.base, offset + LEN))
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

pub fn animation_frame(ix: &Index<'_>) -> Found<usize> {
   const NEAR: usize = 28;
   const INLINED: usize = 64;
   animation_frame_within(ix, NEAR)
      .or_else(|err| animation_frame_within(ix, INLINED).map_err(|_| err))
}

fn animation_frame_within(ix: &Index<'_>, root_steps: usize) -> Found<usize> {
   const LEVELS: usize = 4;
   const MOST_SEEN: usize = 96;
   const MOST_FRAME: usize = 260;
   let scrim = ix
      .text(b"modal-layer-scrim")
      .into_iter()
      .single("scrim of a modal")?;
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
         if seen.len() > MOST_SEEN {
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
   let siblings = parents
      .iter()
      .flat_map(|&parent| callees(parent))
      .collect::<HashSet<_>>();
   let frames = ix.func(notify)?.callers().filter(|func| {
      let calls = callees(func.start);
      !parents.contains(&func.start)
         && func.size() <= MOST_FRAME
         && (3..=5).contains(&calls.len())
         && calls.contains(&notify)
         && calls.iter().all(|callee| siblings.contains(callee))
         && passes_window(func, notify)
   });
   Ok(frames.one("animation_frame")?.start)
}

fn passes_window(func: &Func<'_>, notify: usize) -> bool {
   let isa = func.index().isa;
   let steps = func.steps();
   isa.arg(0).is_some_and(|window| {
      let held = RegSet::along(isa, &steps, window);
      let mut lines = steps.iter().zip(held);
      lines.any(|(step, held)| step.op.goes_to() == Some(notify) && held.has(window))
   })
}

pub(super) fn notifies(ix: &Index<'_>, start: usize) -> bool {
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
