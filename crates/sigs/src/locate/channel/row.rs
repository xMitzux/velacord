use iced_x86::Register;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Line,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      Frame,
      rows::hookable,
   },
   pick::Pick,
};

const ROW_ID: &[u8] = b"sidebar-channel";
const NAME_ID: &[u8] = b"ch-name";
const ROW_FILE: &str = "list_item.rs";
const SETTER_BYTES: usize = 0x100;
const ID_SPAN: usize = 8;
const RBP: Reg = 5;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ChannelRow {
   pub draw:   usize,
   pub naming: Naming,
   pub state:  RowState,
   pub name:   usize,
   pub label:  usize,
   pub start:  Option<SlotAtStart>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Naming {
   pub call: usize,
   pub func: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RowState {
   pub frame:   Frame,
   pub channel: usize,
   pub args:    Option<PaintArgs>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SlotAtStart {
   pub call: usize,
   pub slot: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PaintArgs {
   pub window: usize,
   pub app:    usize,
}

pub fn channel_row(ix: &CodeMap<'_>) -> Found<ChannelRow> {
   let read = match ix.isa {
      Isa::X86_64 { win64: true } => row_in_frame,
      _ => row_on_stack,
   };
   ix.literal(ROW_ID)
      .iter()
      .decoded("channel row", |func| read(ix, func))
}

pub fn start_of_channel_row(ix: &CodeMap<'_>) -> Found<SlotAtStart> {
   let ChannelRow {
      draw,
      naming,
      label,
      ..
   } = channel_row(ix)?;
   let steps = ix.func(draw)?.steps();
   let label_at = steps.iter().position(|step| step.at == naming.call);
   let label_at = label_at.ok_or("the row never sets its label")?;
   slot_at_start(ix, &steps, label_at, naming.func, label)
}

fn row_in_frame(ix: &CodeMap<'_>, func: &Func<'_>) -> Found<ChannelRow> {
   let steps = func.steps();
   let names = ix.text(NAME_ID);
   let loads = steps.iter().enumerate().filter_map(|(at, step)| {
      let (reg, text) = step.op.address()?;
      names.contains(&text).then_some((at, reg))
   });
   let (name_at, name) = loads.single("reading a channel name's id")?;
   let stores = || {
      let next = steps.iter().enumerate().skip(name_at + 1).take(ID_SPAN);
      next.filter_map(|(at, step)| {
         let (value, into) = step.op.stores_word()?;
         Some((at, value, into))
      })
   };
   let ids = stores().filter(|&(at, value, _)| {
      value == name && set_before(ix.isa, &steps, at, value) == Some(name_at)
   });
   let id = ids
      .map(|(_, _, into)| into.base)
      .single("keeping a channel name's id")?;
   let channels = stores().filter(|&(_, _, into)| into == Place::word(id, 8));
   let (stored_at, channel, _) = channels.single("keeping a channel's id")?;
   let loaded = set_before(ix.isa, &steps, stored_at, channel).and_then(|at| {
      let (_, from) = steps[at].op.loads_word()?;
      (from.base == RBP && from.disp >= 0).then_some((at, from.disp))
   });
   let (loaded_at, channel) = loaded.ok_or("the channel's id comes from outside the frame")?;

   let setters = steps.iter().enumerate().filter_map(|(at, step)| {
      let setter = step.op.callee()?;
      Some((at, setter, slot_for_label(ix, setter)?))
   });
   let (call_at, setter, label) = setters.single("setting the label of a channel row")?;
   let call = &steps[call_at];
   if call_at < stored_at {
      return Err(format!("{:#x} sets the label ahead of the name", call.at));
   }
   let framed = |at: usize, index: usize| framed_arg(ix.isa, &steps, at, ix.isa.arg(index)?);
   let args = [0, 1, 2].map(|index| framed(call_at, index));
   let [Some(_), Some(_), Some(name)] = args else {
      return Err(format!("{:#x} sets the label without frame slots", call.at));
   };
   let mut between = stored_at + 1..call_at;
   if !between.any(|at| flow::calls(&steps[at]) && framed(at, 0) == Some(name)) {
      return Err(format!("{:#x} sets the label without the name", call.at));
   }
   let mut between = steps[loaded_at + 1..call_at].iter();
   if let Some(step) = between.find(|step| changes_slot(step, channel)) {
      return Err(format!(
         "{:#x} writes over the slot of the channel's id",
         step.at
      ));
   }
   if !hookable(ix, call) {
      return Err(format!("nothing fits over the label at {:#x}", call.at));
   }
   Ok(ChannelRow {
      draw: func.start,
      naming: Naming {
         call: call.at,
         func: setter,
      },
      state: RowState {
         frame:   Frame::Reg(Register::RBP),
         channel: channel.cast_unsigned(),
         args:    spilled_args(ix.isa, &steps[..call_at]),
      },
      name: usize::try_from(name).map_err(|_| "the name is kept outside the frame")?,
      label,
      start: slot_at_start(ix, &steps, call_at, setter, label).ok(),
   })
}

fn set_before(isa: Isa, steps: &[Step], at: usize, reg: Reg) -> Option<usize> {
   const REACH: usize = 64;
   let from = at.saturating_sub(REACH);
   let before = &steps[from..at];
   let set = before.iter().rposition(|step| !step.keeps(isa, reg))?;
   let is_clobbered = flow::calls(&before[set]) && isa.caller_saved() & 1 << reg != 0;
   (!is_clobbered).then_some(from + set)
}

fn framed_arg(isa: Isa, steps: &[Step], at: usize, reg: Reg) -> Option<isize> {
   let mut set = set_before(isa, steps, at, reg)?;
   if let Op::Move { src, .. } = steps[set].op {
      set = set_before(isa, steps, set, src)?;
   }
   match steps[set].op {
      Op::Offset {
         base: RBP, disp, ..
      } => Some(disp),
      _ => None,
   }
}

fn changes_slot(step: &Step, slot: isize) -> bool {
   let overlaps = |into: Place| into.base == RBP && into.disp < slot + 8 && slot < into.next().disp;
   let is_passed = matches!(step.op, Op::Offset { base: RBP, disp, .. } if disp == slot);
   is_passed || step.op.stores().any(|(_, into)| overlaps(into))
}

fn spilled_args(isa: Isa, steps: &[Step]) -> Option<PaintArgs> {
   const PROLOGUE: usize = 32;
   let spill = |index: usize| {
      let arg = isa.arg(index)?;
      let mut head = steps.iter().take(PROLOGUE).enumerate();
      let (at, slot) = head.find_map(|(at, step)| {
         let (value, into) = step.op.stores_word()?;
         (value == arg && into.base == RBP).then_some((at, into.disp))
      })?;
      let is_kept = !steps[..at].iter().any(|step| step.sets(arg))
         && !steps[at + 1..].iter().any(|step| changes_slot(step, slot));
      usize::try_from(slot).ok().filter(|_| is_kept)
   };
   Some(PaintArgs {
      window: spill(2)?,
      app:    spill(3)?,
   })
}

fn row_on_stack(ix: &CodeMap<'_>, func: &Func<'_>) -> Found<ChannelRow> {
   const UNDER_CHANNEL_NAME: isize = 0x10;
   let isa = ix.isa;
   let body = func.flat_body();
   let names = ix.text(NAME_ID);
   let stores = || {
      body.lines().filter_map(|line| {
         let (value, into) = line.op().stores_word()?;
         Some((line.at, line.on_stack(into)?, line.reg(value)))
      })
   };
   let ids =
      stores().filter(|(_, _, value)| matches!(value, Val::Addr(text) if names.contains(text)));
   let (name_at, name_field, _) = ids.single("keeping a channel name's id")?;
   let channels = stores().filter_map(|(at, slot, value)| {
      let is_field = at.abs_diff(name_at) <= ID_SPAN && slot == name_field - UNDER_CHANNEL_NAME;
      match value {
         Val::Parked { slot, shift_by: 0 } if is_field => Some((at, slot)),
         _ => None,
      }
   });
   let (stored_at, channel) = channels.single("keeping a channel's id")?;
   let setters = body
      .calls()
      .filter_map(|(line, setter)| Some((line, setter, slot_for_label(ix, setter)?)));
   let (call, setter, label) = setters.single("setting the label of a channel row")?;
   let site = call.step.at;
   if call.at < stored_at || !func.holds(site) {
      return Err(format!(
         "after the name, {site:#x} isn't where this row sets its label"
      ));
   }
   let Val::Stack(sp) = call.reg(isa.sp()) else {
      return Err(format!("at {site:#x} the stack can't be followed any more"));
   };
   let passed = [call.reg(isa.sret()), call.after_slot(0), call.after_slot(1)];
   let [Val::Stack(_), Val::Stack(_), Val::Stack(name)] = passed else {
      return Err(format!("{site:#x} sets the label without stack slots"));
   };
   if matches!(isa, Isa::X86_64 { .. }) && !hookable(ix, call.step) {
      return Err(format!("nothing fits over the label at {site:#x}"));
   }
   let changes = |slot: isize, from: usize| {
      let mut lines = body.lines().take(call.at).skip(from);
      lines.any(|line| overwrites(line, slot))
   };
   if changes(channel, stored_at) {
      return Err("the slot of the channel's id is written over too early".to_owned());
   }
   let from_sp = |slot: isize| usize::try_from(slot - sp).ok();
   let spill = |index: usize| {
      let held = RegSet::along(isa, &body.steps, isa.slot_arg(index)?);
      let mut before = body.lines().take(call.at).zip(held);
      let (at, slot) = before.find_map(|(line, held)| {
         let (value, into) = line.op().stores_word()?;
         Some((line.at, line.on_stack(into).filter(|_| held.has(value))?))
      })?;
      from_sp(slot).filter(|_| !changes(slot, at + 1))
   };
   let args = spill(1)
      .zip(spill(2))
      .map(|(window, app)| PaintArgs { window, app });
   Ok(ChannelRow {
      draw: func.start,
      naming: Naming {
         call: site,
         func: setter,
      },
      state: RowState {
         frame: Frame::Stack,
         channel: from_sp(channel).ok_or("the channel's id is kept outside the stack")?,
         args,
      },
      name: from_sp(name).ok_or("the name is kept outside the stack")?,
      label,
      start: None,
   })
}

fn overwrites(line: Line<'_>, slot: isize) -> bool {
   if let Op::Offset { base, disp, .. } = line.op()
      && line.on_stack(Place::word(base, disp)) == Some(slot)
   {
      return true;
   }
   line.op().stores().any(|(_, into)| {
      let at = line.on_stack(into);
      at.is_some_and(|at| at < slot + 8 && slot < at + isize::from(into.size))
   })
}

fn slot_for_label(ix: &CodeMap<'_>, setter: usize) -> Option<usize> {
   let func = ix.func(setter).ok()?;
   if func.size() > SETTER_BYTES {
      return None;
   }
   let body = func.flat_body();
   let is_list_item = body.steps.iter().any(|step| {
      let (Op::Addr { target, .. } | Op::Global { target, .. }) = step.op else {
         return false;
      };
      let location = ix.source_place(target);
      location.is_some_and(|location| ix.words_behind(location.file).ends_with(ROW_FILE))
   });
   if !is_list_item {
      return None;
   }
   if ix.isa == (Isa::X86_64 { win64: true }) {
      return Some(ReplacedField::read(ix, &func)?.field);
   }
   replaced_field(ix.isa, &body)
}

fn replaced_field(isa: Isa, body: &Body) -> Option<usize> {
   let held = RegSet::along(isa, &body.steps, isa.slot_arg(0)?);
   let fields = body.steps.iter().zip(held).filter_map(|(step, held)| {
      match step.op {
         Op::Offset { base, disp, .. } if held.has(base) && disp > 0 => usize::try_from(disp).ok(),
         _ => None,
      }
   });
   fields.settled().into_iter().lone()
}

struct ReplacedField {
   field: usize,
   drop:  Option<usize>,
}

impl ReplacedField {
   fn read(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Self> {
      let steps = func.steps();
      let item = ix.isa.arg(1).filter(|_| returns_slot(ix.isa, &steps))?;
      let stores = steps.iter().filter_map(|step| step.op.stores_word());
      let (_, saved) = stores.filter(|&(value, _)| value == item).lone()?;
      let fields = steps.windows(2).enumerate().filter_map(|(at, pair)| {
         let (item, from) = pair[0].op.loads_word()?;
         match pair[1].op {
            Op::Offset { base, disp, .. } if base == item && from == saved => {
               Some((at + 1, usize::try_from(disp).ok()?))
            },
            _ => None,
         }
      });
      let fields = fields.collect::<Vec<_>>();
      let &(at, field) = fields.first()?;
      let is_only = fields.iter().all(|&(_, other)| other == field);
      is_only.then(|| {
         Self {
            field,
            drop: steps[at + 1..].iter().find_map(|step| step.op.callee()),
         }
      })
   }
}

fn returns_slot(isa: Isa, steps: &[Step]) -> bool {
   let moved = |at: usize, reg: Reg| {
      let set = set_before(isa, steps, at, reg)?;
      match steps[set].op {
         Op::Move { dst, src } if dst == reg => Some((set, src)),
         _ => None,
      }
   };
   let is_ret = |&at: &usize| steps[at].op == Op::Ret;
   let ret = (0..steps.len()).filter(is_ret).lone();
   let kept = ret.and_then(|ret| moved(ret, isa.ret()));
   let given = kept.and_then(|(at, kept)| moved(at, kept));
   given.is_some_and(|(_, given)| given == isa.sret())
}

fn slot_at_start(
   ix: &CodeMap<'_>,
   steps: &[Step],
   label_at: usize,
   sets_label: usize,
   label: usize,
) -> Found<SlotAtStart> {
   let element_drop = ReplacedField::read(ix, &ix.func(sets_label)?)
      .and_then(|replaced| replaced.drop)
      .ok_or("the label setter drops no element")?;
   let setters = steps[label_at + 1..].iter().filter_map(|step| {
      let setter = ix.func(step.op.callee()?).ok()?;
      let setter = Some(setter).filter(|setter| setter.size() <= SETTER_BYTES)?;
      let replaced = ReplacedField::read(ix, &setter)?;
      let is_start = replaced.drop == Some(element_drop) && replaced.field != label;
      is_start.then_some((step, replaced.field))
   });
   let (call, slot) = setters.single("setting the space before a channel row")?;
   if hookable(ix, call) {
      return Ok(SlotAtStart {
         call: call.at,
         slot,
      });
   }
   Err(format!("nothing fits over the space at {:#x}", call.at))
}
