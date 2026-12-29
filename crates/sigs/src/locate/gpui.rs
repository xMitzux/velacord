mod borrow;
pub mod composer_input;
mod keys;
mod views;
mod window;

use iced_x86::Mnemonic;

pub(crate) use self::views::{
   argument_spill,
   context_app_accessor,
   current_view,
   direct_arg,
   render_args,
   shared_window_arg,
   window_arg,
};
pub use self::{
   borrow::{
      AfterUpdate,
      AppBorrow,
      EntitySlots,
      LinuxEventLoop,
      app_borrow,
      linux_event_loop,
   },
   keys::{
      HeldKeys,
      KEY_DOWN,
      KeyDown,
      KeystrokeDispatch,
      keystroke_dispatch,
   },
   views::{
      PaintArgs,
      ViewNotify,
      view_notify,
   },
   window::{
      WindowValidation,
      window_validation,
   },
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Place,
      RegSet,
      Step,
      flow::{
         self,
         Val,
      },
   },
   locate::gpui_layout::{
      GpuiLayout,
      handler_store,
      option_string_field,
   },
   pick::Pick,
};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Gpui {
   pub caller: usize,
   pub row:    usize,
   pub div:    DivCalls,
   pub text:   TextCalls,
   pub alloc:  usize,
   pub switch: SwitchCalls,
   pub button: ButtonCalls,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DivCalls {
   pub make:        usize,
   pub flex:        usize,
   pub down:        usize,
   pub style:       usize,
   pub with_div:    usize,
   pub with_button: usize,
   pub finish:      usize,
   pub push:        Option<usize>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TextCalls {
   pub block:  usize,
   pub finish: Option<usize>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SwitchCalls {
   pub make:    usize,
   pub label:   usize,
   pub about:   usize,
   pub changed: usize,
   pub finish:  usize,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ButtonCalls {
   pub make:    usize,
   pub clicked: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct HoverStyle {
   pub at:   usize,
   pub init: Option<usize>,
}

const NONE_TAG: u64 = 0xFF;

pub fn hover_style(ix: &CodeMap<'_>, gpui: &Gpui, layout: &GpuiLayout) -> Found<HoverStyle> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("hover style needs x86-64 code".to_owned());
   }
   let boxes = layout.div.interactivity.bytes;
   let style = base_style(ix, gpui.div.style, layout.div.interactivity.at)?;
   let cursor = isize::try_from(layout.style.cursor).map_err(|err| err.to_string())?;
   let mut slots = Vec::new();
   for func in ix.source("div.rs").iter() {
      let mut steps = func.steps();
      let frame = RegSet::frame(ix.isa, &steps);
      steps.retain(|step| {
         let from = step.op.load().map(|(_, place)| place.base);
         !matches!(step.op, Op::Move { .. }) && from.is_none_or(|base| !frame.has(base))
      });
      let read = steps
         .windows(6)
         .filter_map(|steps| hover_slot(ix, steps, style, cursor));
      slots.extend(read.filter(|slot| slot.is_multiple_of(8) && slot + 8 <= boxes));
   }
   let slot = slots.into_iter().agreed("hover style box")?;
   let interactivity = boxed_init(ix, gpui.div.make, boxes)?;
   Ok(HoverStyle {
      at:   slot,
      init: boxed_init(ix, interactivity, layout.style.bytes).ok(),
   })
}

fn base_style(ix: &CodeMap<'_>, style_mut: usize, interactivity: usize) -> Found<isize> {
   let div = ix.isa.takes(0)?;
   let steps = ix.func(style_mut)?.steps();
   let field = steps.windows(2).find_map(|pair| {
      let (boxed, from) = pair[0].op.load()?;
      let (returned, field) = pair[1].op.load()?;
      let chained = from == Place::word(div, isize::try_from(interactivity).ok()?)
         && (returned, field.base, field.size) == (ix.isa.ret(), boxed, 8);
      chained.then_some(field.disp)
   });
   field.ok_or_else(|| "Div::style_mut no longer reads the base style box".to_owned())
}

fn hover_slot(ix: &CodeMap<'_>, steps: &[Step], style: isize, cursor: isize) -> Option<usize> {
   let [hover, test, present, base, unset, absent] = steps else {
      return None;
   };
   let (tested, slot) = hover.op.load()?;
   let (styled, own) = base.op.load()?;
   let is = |step: &Step, wanted| matches!(step.native, Native::X86(found) if found == wanted);
   let branches = is(test, Mnemonic::Test)
      && is(present, Mnemonic::Jne)
      && is(absent, Mnemonic::Je)
      && present.op == Op::Fork(absent.end());
   let reads = own == Place::word(slot.base, style)
      && slot.size == 8
      && slot.disp != style
      && unset.op.compares() == Some((Place::byte(styled, cursor), NONE_TAG));
   let insn = ix.x86(test).filter(|_| branches && reads)?;
   let reg = insn.op0_register();
   let itself = reg.is_gpr64() && reg.number() == usize::from(tested) && insn.op1_register() == reg;
   itself.then(|| slot.field())?
}

fn boxed_init(ix: &CodeMap<'_>, ctor: usize, bytes: usize) -> Found<usize> {
   const REACH: usize = 14;
   let [size, align, len] = [ix.isa.takes(0)?, ix.isa.takes(1)?, ix.isa.takes(2)?];
   let sized = |reg| {
      Op::Imm {
         reg,
         value: bytes as u64,
      }
   };
   let aligned = Op::Imm {
      reg:   align,
      value: 8,
   };
   let steps = ix.func(ctor)?.steps();
   let filled = steps.windows(3).enumerate().filter_map(|(at, alloc)| {
      if alloc[0].op != sized(size) || alloc[1].op != aligned {
         return None;
      }
      alloc[2].op.callee()?;
      let rest = steps[at + 3..].iter().take(REACH).collect::<Vec<_>>();
      let init = rest.iter().position(|step| step.op.callee().is_some())?;
      let Op::Offset { reg, base, disp } = rest.get(init.checked_sub(1)?)?.op else {
         return None;
      };
      let source = Op::Offset {
         reg: align,
         base,
         disp,
      };
      let rest = &rest[init..];
      let copy = rest[1..].iter().position(|step| flow::calls(step))?;
      let sets = |wanted| rest[1..=copy].iter().any(|step| step.op == wanted);
      (reg == size && sets(source) && sets(sized(len))).then(|| rest[0].op.callee())?
   });
   filled.single("boxed default initializer")
}

pub(crate) struct Landmark<'ix> {
   pub func: Func<'ix>,
   pub site: usize,
   pub text: usize,
}

impl<'ix> Landmark<'ix> {
   pub fn of(ix: &'ix CodeMap<'ix>, words: &[u8]) -> Found<Self> {
      let name = String::from_utf8_lossy(words);
      let func = ix.literal(words).one(&name)?;
      let text = ix.text(words).into_iter().single(&name)?;
      let site = ix
         .uses(text)
         .find(|site| (func.start..func.end).contains(site))
         .ok_or_else(|| format!("{name} is loaded elsewhere"))?;
      Ok(Self { func, site, text })
   }
}

struct Row<'ix> {
   ix:    &'ix CodeMap<'ix>,
   named: Landmark<'ix>,
   calls: Vec<(usize, usize)>,
}

impl<'ix> Row<'ix> {
   fn of(ix: &'ix CodeMap<'ix>, id: &[u8]) -> Found<Self> {
      const GLUE: usize = 32;
      const LARGE: usize = 0x40;
      let named = Landmark::of(ix, id)?;
      let body = named.func.body();
      let moves = body.copies(ix).filter(|copy| copy.len >= LARGE);
      let copiers = moves
         .filter_map(|copy| body.steps[copy.at].op.callee())
         .collect::<Vec<_>>();
      let mut calls = named.func.calls_at();
      calls.retain(|&(site, callee)| {
         site > named.site
            && !copiers.contains(&callee)
            && !ix.is_block_copy(callee)
            && ix.function(callee).is_some_and(|func| func.size() > GLUE)
      });
      Ok(Self { ix, named, calls })
   }

   fn hands_id_to(&self, call: usize) -> bool {
      const BLOB: usize = 0x400;
      let Landmark { func, text, .. } = &self.named;
      let sites = func.calls_at().into_iter().map(|(site, _)| site);
      let previous = sites.take_while(|&site| site < call).last();
      let since = previous.unwrap_or(func.start)..call;
      let ids = text + 1..text + BLOB;
      let mut loads = self.ix.each_load(ids);
      loads.any(|(site, _)| since.contains(&site))
   }
}

struct Toggle {
   new:       usize,
   label:     usize,
   on_change: usize,
   into_div:  usize,
   child_div: usize,
}

impl Toggle {
   fn locate(ix: &CodeMap<'_>) -> Found<Self> {
      let row = Row::of(ix, b"a11y-hide-compact-avatars")?;
      let Some((&(_, new), rest)) = row.calls.split_first() else {
         return Err("the avatar switch row makes no calls".to_owned());
      };
      let setters = rest.iter().filter(|&&(site, _)| !row.hands_id_to(site));
      let setters = setters.map(|&(_, callee)| callee).collect::<Vec<_>>();
      let handler = setters
         .iter()
         .position(|&callee| handler_store(ix, callee).is_some())
         .ok_or("the avatar switch row sets no handler")?;
      let (texts, ends) = setters.split_at(handler);
      let &[on_change, into_div, child_div, ..] = ends else {
         return Err("the avatar switch row no longer ends in a Div child".to_owned());
      };
      let mut labels = texts
         .iter()
         .filter(|&&callee| option_string_field(ix, callee).is_some());
      Ok(Self {
         new,
         label: *labels.next().ok_or("the avatar switch row sets no label")?,
         on_change,
         into_div,
         child_div,
      })
   }

   fn description(&self, ix: &CodeMap<'_>) -> Found<usize> {
      const STRING: usize = 24;
      let label = option_string_field(ix, self.label).ok_or("Switch::label writes no string")?;
      let row = Row::of(ix, b"dp-persistent-codes")?;
      let calls = row.calls.iter().map(|&(_, callee)| callee);
      if !calls.clone().any(|callee| callee == self.new) {
         return Err("the persistent codes switch has no constructor".to_owned());
      }
      let mut calls = calls.skip_while(|&callee| callee != self.label);
      calls
         .next()
         .ok_or("the persistent codes switch has no label")?;
      calls
         .take_while(|&callee| handler_store(ix, callee).is_none())
         .filter(|&callee| option_string_field(ix, callee) == Some(label + STRING))
         .agreed("Switch::description")
   }
}

fn allocator(ix: &CodeMap<'_>, on_change: usize) -> Found<usize> {
   const SMALL: usize = 0x80;
   const LARGEST: u64 = 0x100;
   const ALIGN: u64 = 8;
   let body = ix.func(on_change)?.flat_body();
   let allocation = body.lines().find_map(|line| {
      let callee = line.op().callee()?;
      let (Val::Imm(first), Val::Imm(second)) = (line.arg(0), line.arg(1)) else {
         return None;
      };
      let sized = (first == ALIGN) != (second == ALIGN) && first.max(second) < LARGEST;
      sized.then_some((callee, first == ALIGN))
   });
   let (callee, align_first) = allocation.ok_or("Switch::on_change allocates nothing")?;
   if align_first {
      return Ok(callee);
   }
   let wrappers = ix.func(callee)?.callers();
   let wrappers = wrappers.filter(|func| func.size() < SMALL && swaps_into(ix, func, callee));
   let wrapper = wrappers.iter().next();
   wrapper
      .map(|func| func.start)
      .ok_or_else(|| format!("no function allocates (align, size) through {callee:#x}"))
}

fn swaps_into(ix: &CodeMap<'_>, func: &Func<'_>, callee: usize) -> bool {
   let (Some(first), Some(second)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
      return false;
   };
   let calls = func.calls();
   if !matches!(calls[..], [call, _] | [_, call, _] if call == callee) {
      return false;
   }
   let (mut align, mut size) = (RegSet::of(first), RegSet::of(second));
   for step in func.steps() {
      if step.op == Op::Call(callee) {
         return size.has(first) && align.has(second);
      }
      align.pass(ix.isa, &step);
      size.pass(ix.isa, &step);
   }
   false
}

struct LogRow {
   button_new:      usize,
   button_on_click: usize,
   caller_loc:      usize,
   div_new:         usize,
   div_flex:        usize,
   div_flex_col:    usize,
   action_row:      usize,
}

impl LogRow {
   fn locate(ix: &CodeMap<'_>) -> Found<Self> {
      let id = Landmark::of(ix, b"phoenix-upload-logs")?;
      let steps = id.func.steps();
      let mut calls = id.func.calls_at();
      calls.retain(|&(site, _)| site > id.site);
      let column = |at: usize| {
         let [before, div_new, div_flex, div_flex_col] = *calls[at..].first_chunk::<4>()?;
         let args = steps
            .iter()
            .filter(|step| (before.0..div_new.0).contains(&step.at));
         let caller_loc = args
            .filter_map(|step| step.op.address())
            .map(|(_, target)| target)
            .filter(|&target| ix.location_at(target).is_some())
            .last()?;
         let mut later = calls[at + 4..].iter().map(|&(_, callee)| callee);
         let action_row = later.find(|&callee| opens_row(ix, callee, div_new.1, div_flex.1))?;
         let handlers = calls[1..=at].iter().map(|&(_, callee)| callee);
         Some((handlers, caller_loc, [
            div_new.1,
            div_flex.1,
            div_flex_col.1,
            action_row,
         ]))
      };
      let (handlers, caller_loc, [div_new, div_flex, div_flex_col, action_row]) = (0..calls.len())
         .find_map(column)
         .ok_or("no flex column leads to an ActionRow that calls div_new and flex first")?;
      Ok(Self {
         button_new: calls[0].1,
         button_on_click: handlers
            .filter(|&callee| handler_store(ix, callee).is_some())
            .agreed("Button::on_click")?,
         caller_loc,
         div_new,
         div_flex,
         div_flex_col,
         action_row,
      })
   }
}

fn opens_row(ix: &CodeMap<'_>, row: usize, div_new: usize, div_flex: usize) -> bool {
   let calls = ix
      .func(row)
      .map_or_else(|_| Vec::new(), |func| func.calls());
   let Some((first, rest)) = calls.split_first() else {
      return false;
   };
   *first == div_new
      && calls.iter().take(4).any(|&call| call == div_flex)
      && rest.contains(&div_new)
}

fn into_any_element(ix: &CodeMap<'_>, action_row: usize) -> Found<usize> {
   let island = |callee: usize| {
      let steps = ix
         .func(callee)
         .map_or_else(|_| Vec::new(), |func| func.steps());
      match steps[..] {
         [
            Step {
               op: Op::Jump(tail), ..
            },
         ] if ix.isa == Isa::Aarch64 => tail,
         _ => callee,
      }
   };
   let sites = ix.func(action_row)?.flat_call_sites().into_iter();
   let follows = sites.filter_map(|site| {
      let calls = ix.function(site)?.calls_at();
      let next = calls.into_iter().find(|&(at, _)| at > site)?;
      Some(island(next.1))
   });
   follows.leading("Div::into_any_element", 1)
}

fn pushes_any(ix: &CodeMap<'_>, child_div: usize) -> Found<Option<usize>> {
   let first = ix.isa.takes(0)?;
   let func = ix.func(child_div)?;
   let steps = func.steps();
   let frame = RegSet::frame(ix.isa, &steps);
   let takes_children = |site: usize| {
      let before = steps.iter().take_while(|step| step.at < site);
      let set = before.filter(|step| step.sets(first)).last();
      matches!(set.map(|step| step.op), Some(Op::Offset { reg, base, disp })
         if reg == first && !frame.has(base) && disp > 0)
   };
   let mut calls = func.calls_at().into_iter();
   let push = calls.find(|&(site, _)| takes_children(site));
   Ok(push.map(|(_, callee)| callee))
}

fn drops_shared_string(ix: &CodeMap<'_>, callee: usize) -> bool {
   const HEAP_TAG: u64 = 0x19;
   let steps = ix
      .func(callee)
      .map_or_else(|_| Vec::new(), |func| func.steps());
   steps.iter().enumerate().any(|(at, step)| {
      let mut next = steps[at + 1..].iter().take(2);
      matches!(step.op, Op::Cmp {
         value: NONE_TAG,
         ..
      }) && next.any(|step| {
         matches!(step.op, Op::Cmp {
            value: HEAP_TAG,
            ..
         })
      })
   })
}

fn string_into_any(ix: &CodeMap<'_>, push_any: usize) -> Option<usize> {
   let sites = ix.call_sites(push_any).into_iter();
   let made = sites.filter_map(|site| {
      let calls = ix.function(site)?.calls_at().into_iter();
      let before = calls.take_while(|&(at, _)| at < site);
      before.lone().map(|(_, callee)| callee)
   });
   made
      .settled()
      .into_iter()
      .filter(|&callee| drops_shared_string(ix, callee))
      .lone()
}

pub fn gpui(ix: &CodeMap<'_>) -> Found<Gpui> {
   let toggle = Toggle::locate(ix)?;
   let logs = LogRow::locate(ix)?;
   let row = ix.func(logs.action_row)?.calls();
   let mut divs = row.iter().skip(1);
   let column = divs
      .position(|&callee| callee == logs.div_new)
      .ok_or("ActionRow builds one Div")?
      + 1;
   let (head, tail) = row.split_at(column);
   let &[.., text_block, _, _, div_child_div] = head else {
      return Err("ActionRow's text column moved".to_owned());
   };
   if toggle.child_div != div_child_div {
      return Err("the avatar switch is not added with div_child_div".to_owned());
   }
   if !ix.func(toggle.into_div)?.calls().contains(&logs.div_new) {
      return Err("Switch::into_div builds no Div".to_owned());
   }
   let last = tail
      .iter()
      .rposition(|&callee| callee == div_child_div)
      .filter(|&at| at > 1)
      .ok_or("ActionRow no longer adds its children with div_child_div")?;
   let mut firsts = Vec::new();
   for &setter in head.iter().filter(|&&callee| callee != logs.div_new) {
      firsts.extend(ix.func(setter)?.calls().first().copied());
   }
   let push = pushes_any(ix, div_child_div)?;
   Ok(Gpui {
      caller: logs.caller_loc,
      row:    logs.action_row,
      div:    DivCalls {
         make: logs.div_new,
         flex: logs.div_flex,
         down: logs.div_flex_col,
         style: firsts.into_iter().leading("Div::style_mut", 2)?,
         with_div: div_child_div,
         with_button: tail[last - 1],
         finish: into_any_element(ix, logs.action_row)?,
         push,
      },
      text:   TextCalls {
         block:  text_block,
         finish: push.and_then(|push| string_into_any(ix, push)),
      },
      alloc:  allocator(ix, toggle.on_change)?,
      switch: SwitchCalls {
         make:    toggle.new,
         label:   toggle.label,
         about:   toggle.description(ix)?,
         changed: toggle.on_change,
         finish:  toggle.into_div,
      },
      button: ButtonCalls {
         make:    logs.button_new,
         clicked: logs.button_on_click,
      },
   })
}
