use phoenix_hook::arm64::Insn;

use super::{
   ARM_FRAME,
   CHILD_SPAN,
   Code,
   NEAR,
   has_same_code,
   hookable,
   names,
   users,
   where_it_returns,
   x86_frame,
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
      Reg,
      RegSet,
      Step,
   },
   locate::{
      Frame,
      gpui,
   },
};

const NAME_IN_DIRECT: &[u8] = b"dm-name-bounds";
const STATUS_IN_DIRECT: &[u8] = b"dm-status";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RowOfDirect {
   pub draw:   usize,
   pub call:   usize,
   pub user:   UserSlot,
   pub window: Option<usize>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct UserSlot {
   pub known: usize,
   pub id:    usize,
   pub held:  Recipient,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub enum Recipient {
   Frame(Frame),
   Props { child: usize },
}

struct Render<'ix> {
   row:        Func<'ix>,
   name_frame: Func<'ix>,
   boxes:      Vec<usize>,
   status:     Vec<usize>,
}

impl<'ix> Render<'ix> {
   fn find(ix: &'ix CodeMap<'ix>) -> Found<Self> {
      let boxes = ix.text(NAME_IN_DIRECT);
      let name_frame = users(ix, &boxes).one("what holds the name in a DM row")?;
      let status = ix.text_uses(STATUS_IN_DIRECT).collect::<Vec<_>>();
      let shows_status = |func: &Func<'_>| status.iter().any(|&site| func.holds(site));
      let row = if shows_status(&name_frame) {
         name_frame
      } else {
         name_frame.plain_callers().one("DM row")?
      };
      if !shows_status(&row) {
         return Err(format!("the DM row {:#x} shows no status", row.start));
      }
      Ok(Self {
         row,
         name_frame,
         boxes,
         status,
      })
   }

   const fn is_inlined(&self) -> bool {
      self.row.start == self.name_frame.start
   }

   fn child_call(&self, ix: &CodeMap<'_>, code: &Code) -> Found<(usize, usize)> {
      let element = ix.isa.takes_after_slot(1)?;
      let anchor = code.body.lines().find(|line| {
         if self.is_inlined() {
            names(line.op(), &self.boxes)
         } else {
            line.op().callee() == Some(self.name_frame.start)
         }
      });
      let anchor = anchor.ok_or("the DM row holds no name box")?.at;
      let box_steps = self.name_frame.plain_steps();
      let mut next = code.body.after(anchor).take(CHILD_SPAN);
      let child = next.find_map(|line| {
         let child = line.op().callee()?;
         where_it_returns(ix, code, anchor..line.at, code.passed(line, element)?)?;
         let in_box = if self.is_inlined() {
            &code.body.steps[anchor..line.at]
         } else {
            &box_steps
         };
         let mut others = in_box.iter().filter_map(|step| step.op.callee());
         let is_shared = others.any(|other| other == child || has_same_code(ix, other, child));
         (is_shared && is_child(ix, child)).then_some((line.at, child))
      });
      child.ok_or_else(|| "the DM row adds no name".to_owned())
   }
}

pub fn app_in_direct(ix: &CodeMap<'_>) -> Option<usize> {
   gpui::app_from_context(ix, &Render::find(ix).ok()?.row)
}

pub fn row_of_direct(ix: &CodeMap<'_>) -> Found<RowOfDirect> {
   const BL: usize = 4;
   let render = Render::find(ix)?;
   let row = &render.row;
   let code = Code::new(ix, row.plain_steps());
   let steps = &code.body.steps;
   let (call, child) = render.child_call(ix, &code)?;
   let site = if row.holds(steps[call].at) {
      steps[call].at
   } else {
      let mut before = steps[..call].iter().rev();
      let outlined = before.find(|step| row.holds(step.at));
      outlined.ok_or("the DM row adds its name elsewhere")?.at + BL
   };
   let undecoded = || format!("no recipient is decoded in the DM row {:#x}", row.start);
   let Some((base, frame)) = x86_frame(ix.isa) else {
      let (some, user) = passed_user(ix.isa, &code).ok_or_else(undecoded)?;
      return Ok(RowOfDirect {
         draw:   row.start,
         call:   site,
         user:   UserSlot {
            known: some,
            id:    user,
            held:  Recipient::Props { child },
         },
         window: None,
      });
   };
   if !hookable(ix, &steps[call]) {
      return Err(format!(
         "nothing fits over the name of a DM row at {site:#x}"
      ));
   }

   let shown = steps
      .iter()
      .position(|step| render.status.contains(&step.at));
   let (some, user) = shown
      .and_then(|shown| framed_user(steps, shown, base))
      .ok_or_else(undecoded)?;
   let window = || {
      gpui::app_from_context(ix, row)?;
      gpui::spill_of_argument(ix, steps, call, base, ix.isa.slot_arg(2)?)
   };
   Ok(RowOfDirect {
      draw:   row.start,
      call:   site,
      user:   UserSlot {
         known: some,
         id:    user,
         held:  Recipient::Frame(frame),
      },
      window: window(),
   })
}

fn is_child(ix: &CodeMap<'_>, child: usize) -> bool {
   const HEAD: usize = 10;
   const MOST: usize = 256;
   const KEPT: [Reg; 2] = [0, 8];
   if ix.isa != Isa::Aarch64 {
      return true;
   }
   let Some(child) = ix.func(child).ok().filter(|child| child.size() <= MOST) else {
      return false;
   };
   let head = child.head(HEAD);
   KEPT.into_iter().all(|reg| {
      head.iter().any(|step| {
         let spilled = step.op.stores_word();
         matches!(step.op, Op::Move { src, .. } if src == reg)
            || spilled.is_some_and(|(value, into)| value == reg && into.base == ARM_FRAME)
      })
   })
}

fn framed_user(steps: &[Step], shown: usize, frame: Reg) -> Option<(usize, usize)> {
   const REACH: usize = 8;
   let framed = |held: Option<(Reg, Place)>| {
      let (reg, place) = held?;
      (place.base == frame).then_some((reg, place.disp))
   };
   let loaded_before = |reg: Reg| {
      let mut before = steps[..shown].iter().rev();
      let set = before.find(|step| {
         let reads_byte = step.op.load().is_some_and(|(_, from)| from.size == 1);
         step.sets(reg) && !reads_byte
      })?;
      framed(set.op.loads_word())
   };
   let after = || steps[shown..].iter().take(REACH);
   let loaded = after().find_map(|step| framed(step.op.loads_word()));
   let stored = after().filter_map(|step| {
      let (value, into) = step.op.stores_word()?;
      (into.base != frame).then(|| loaded_before(value))?
   });
   loaded.into_iter().chain(stored).find_map(|(_, user)| {
      let spilled_at = |step: &Step| framed(step.op.stores_word()).filter(|&(_, at)| at == user);
      let at = steps.iter().position(|step| spilled_at(step).is_some())?;
      let (id, _) = spilled_at(&steps[at])?;
      let read = at.checked_sub(1)?;
      let (_, from) = steps[read].op.loads_word().filter(|&(reg, _)| reg == id)?;
      if from != Place::word(from.base, 8) {
         return None;
      }
      let near = at.saturating_sub(NEAR);
      let reads_tag = |step: &Step| {
         step
            .op
            .loads_word()
            .filter(|&(_, tag)| tag == Place::word(from.base, 0))
      };
      let tagged = steps[near..read]
         .iter()
         .rposition(|step| reads_tag(step).is_some())?;
      let (tag, _) = reads_tag(&steps[near + tagged])?;
      let next = &steps[near + tagged + 1..];
      let live = next.iter().take_while(|step| !step.sets(tag));
      let (gap, some) = live.enumerate().find_map(|(gap, step)| {
         let (reg, some) = framed(step.op.stores_word())?;
         (reg == tag).then_some((gap, some))
      })?;
      let tests = (Place::word(frame, some), 0);
      let is_option = gap > NEAR || steps.iter().any(|step| step.op.compares() == Some(tests));
      let slots = (usize::try_from(some).ok()?, usize::try_from(user).ok()?);
      is_option.then_some(slots)
   })
}

fn passed_user(isa: Isa, code: &Code) -> Option<(usize, usize)> {
   const PROPS: Reg = 1;
   let held = RegSet::along(isa, &code.body.steps, PROPS);
   let mut lines = code.body.lines().zip(held);
   lines.find_map(|(line, held)| {
      let Op::LoadPair {
         regs: [some, _],
         base,
         disp,
         size: 8,
      } = line.op()
      else {
         return None;
      };
      let some_at = usize::try_from(disp).ok()?;
      (held.has(base) && was_tested(isa, code, line.at, some)).then_some((some_at, some_at + 8))
   })
}

fn was_tested(isa: Isa, code: &Code, at: usize, tag: Reg) -> bool {
   const KEPT: usize = 0x200;
   const NEXT: usize = 4;
   let steps = &code.body.steps;
   let tested = |at: usize, tag: Reg, reach: usize| {
      let mut held = RegSet::of(tag);
      steps[at + 1..].iter().take(reach).any(|step| {
         let is_test = matches!(
            step.native,
            Native::Arm64(Insn::Tbz { rt, bit: 0, .. } | Insn::Cbz { rt, .. }) if held.has(rt)
         );
         held.pass(isa, step);
         is_test
      })
   };
   if tested(at, tag, KEPT) {
      return true;
   }
   let mut live = code
      .body
      .after(at)
      .take_while(|line| line.step.keeps(isa, tag));
   let spilled = live.find_map(|line| {
      let mut words = line.op().stores().filter(|(_, into)| into.size == 8);
      let (_, into) = words.find(|(value, _)| RegSet::of(tag).holds(*value))?;
      code.slot(line, into)
   });
   spilled.is_some_and(|spilled| {
      code.body.after(at).any(|line| {
         let loaded = code.loads(line).filter(|&(_, from)| from == spilled);
         loaded.is_some_and(|(tag, _)| tested(line.at, tag, NEXT))
      })
   })
}
