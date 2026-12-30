use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
      flow::Val,
      newest_write,
   },
   locate::arguments_on_stack,
   pick::Pick,
};

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct UserPanel {
   pub anchor:       String,
   pub args:         usize,
   pub render:       usize,
   pub wrapper:      usize,
   pub wrap:         usize,
   pub account_pair: bool,
}

const PANELS: &str = "user-panels";
const WIN64: Isa = Isa::X86_64 { win64: true };

pub fn panels_by_user(ix: &CodeMap<'_>, box_name_call: usize) -> Found<UserPanel> {
   let (mut fits, mut misses) = (Vec::new(), Vec::new());
   for render in ix.literal(PANELS.as_bytes()).iter() {
      match read(ix, render, box_name_call) {
         Ok(found) => fits.push(found),
         Err(err) => misses.push(format!("{render:?} should draw the user panel: {err}")),
      }
   }
   if fits.is_empty() && !misses.is_empty() {
      return Err(misses.join("; "));
   }
   let found = fits.into_iter().single("render that names user-panels")?;
   Ok(UserPanel {
      account_pair: names_account_pair(ix, box_name_call),
      ..found
   })
}

fn read(ix: &CodeMap<'_>, render: &Func<'_>, box_name_call: usize) -> Found<UserPanel> {
   let steps = render.plain_steps();
   render.callers().one("its caller")?;
   let call = Wrap::locate(ix.isa, &steps)?;
   let wrapper = call
      .op
      .callee()
      .and_then(|target| render.past_split_parts(target));
   Ok(UserPanel {
      render:       render.start,
      wrap:         call.at,
      wrapper:      wrapper.ok_or_else(|| format!("the call at {:#x} reaches nothing", call.at))?,
      args:         args(ix, render)?,
      anchor:       anchor(ix, render, box_name_call)?,
      account_pair: true,
   })
}

fn anchor(ix: &CodeMap<'_>, render: &Func<'_>, box_name_call: usize) -> Found<String> {
   const LONGEST: u64 = 32;
   let body = render.flat_body();
   let named = body
      .lines()
      .filter(|line| line.op() == Op::Call(box_name_call))
      .filter_map(|line| {
         let (Val::Addr(text), Val::Imm(len @ ..=LONGEST)) =
            (line.after_slot(1), line.after_slot(2))
         else {
            return None;
         };
         let id = str::from_utf8(ix.image.read(text, usize::try_from(len).ok()?)?).ok()?;
         let plain = id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'-');
         (plain && id.starts_with(PANELS)).then(|| id.to_owned())
      });
   named.alike("id of the panel stack")
}

fn args(ix: &CodeMap<'_>, render: &Func<'_>) -> Found<usize> {
   const IN_REGS: usize = 4;
   const MOST: usize = 8;
   const HOMES: isize = 0x20;
   if ix.isa != WIN64 {
      return Ok(IN_REGS + 1);
   }
   let arity = arguments_on_stack(ix, render).ok_or("the render reads no stack argument")?;
   if arity <= IN_REGS || arity > MOST {
      return Err(format!("the render takes {arity} arguments"));
   }
   let site = ix
      .call_sites(render.start)
      .into_iter()
      .single("call of the render")?;
   let caller = ix
      .function(site)
      .ok_or("the call that draws belongs to no function")?;
   let steps = caller.steps();
   let at = steps
      .iter()
      .position(|step| step.at == site)
      .ok_or("the render's call is no step")?;
   let from = steps[..at]
      .iter()
      .rposition(|step| step.op.callee().is_some());
   let from = from.map_or(0, |call| call + 1);
   let passed = (from..at).filter_map(|at| {
      let (Value::Reg(reg), place) = steps[at].op.store()? else {
         return None;
      };
      let is_arg = place == Place::word(ix.isa.sp(), place.disp) && place.disp >= HOMES;
      is_arg.then_some((place.disp, at, reg))
   });
   let mut passed = passed.collect::<Vec<_>>();
   passed.sort_unstable();
   passed.dedup_by_key(|&mut (slot, ..)| slot);
   let slots = passed.iter().map(|&(slot, ..)| slot);
   let expected = (0..)
      .map(|spilled| HOMES + 8 * spilled)
      .take(arity - IN_REGS);
   if !slots.eq(expected) {
      return Err(format!(
         "the caller passes {passed:x?} for {arity} arguments"
      ));
   }
   let &(_, store, reg) = passed.last().ok_or("the caller passes no stack argument")?;
   let sets = |step: &&Step| step.sets(reg) && step.op != Op::Other;
   let near = steps[from..store].iter().rfind(sets);
   let loaded = near.or_else(|| steps[..from].iter().filter(sets).lone());
   let load = loaded.and_then(|step| step.op.load());
   if load.is_some_and(|(_, place)| place == Place::word(place.base, 0)) {
      return Ok(arity);
   }
   Err("the last render argument is not read out of the context".to_owned())
}

fn names_account_pair(ix: &CodeMap<'_>, box_name_call: usize) -> bool {
   const PAIR: &[u8] = b"account-input-pair";
   ix.text(PAIR).into_iter().any(|text| {
      let id = (Val::Addr(text), Val::Imm(PAIR.len() as u64));
      ix.funcs(ix.uses(text)).iter().any(|func| {
         let body = func.flat_body();
         let mut calls = body
            .lines()
            .filter(|line| line.op() == Op::Call(box_name_call));
         calls.any(|line| (line.after_slot(1), line.after_slot(2)) == id)
      })
   })
}

struct Wrap<'s> {
   isa:   Isa,
   frame: Reg,
   slot:  Place,
   steps: &'s [Step],
}

impl<'s> Wrap<'s> {
   fn locate(isa: Isa, steps: &'s [Step]) -> Found<&'s Step> {
      const PROLOGUE: usize = 1024;
      const RBP: Reg = 5;
      let regs = [
         isa.returns_through()?,
         isa.takes_after_slot(0)?,
         isa.takes_after_slot(1)?,
      ];
      let prologue = &steps[..steps.len().min(PROLOGUE)];
      let mut frames = RegSet::of(isa.sp());
      if isa == WIN64 {
         frames.add(RBP);
      }
      let copies = prologue.iter().filter_map(|step| {
         match step.op {
            Op::Move { dst, src } if src == isa.sp() && isa == Isa::Aarch64 => Some(dst),
            _ => None,
         }
      });
      copies.take(1).for_each(|reg| frames.add(reg));
      let held = RegSet::along(isa, prologue, regs[0]);
      let saves = prologue.iter().zip(held).filter_map(|(step, held)| {
         let (value, place) = step.op.store()?;
         (place.size == 8 && held.holds(value) && frames.has(place.base)).then_some(place)
      });
      let slot = saves.single("save of the return slot")?;
      let wrap = Self {
         isa,
         frame: slot.base,
         slot,
         steps,
      };
      let calls = (0..steps.len()).filter(|&at| wrap.is_wrapped(at, regs));
      calls.single("wrap call").map(|at| &steps[at])
   }

   fn is_wrapped(&self, at: usize, [slot, div, rc]: [Reg; 3]) -> bool {
      const SETUP: usize = 16;
      const LENGTHS_OF_CALL: [u8; 2] = [5, 6];
      let call = &self.steps[at];
      if call.op.callee().is_none()
         || self.isa != Isa::Aarch64 && !LENGTHS_OF_CALL.contains(&call.len)
      {
         return false;
      }
      let near = at.saturating_sub(SETUP);
      let last = self.steps[near..at]
         .iter()
         .rposition(|step| step.op.callee().is_some());
      let setup = last.map_or(near, |last| near + last + 1)..at;
      let setup = &self.steps[setup];
      let before = &self.steps[..at];
      self.reloads(before, setup, slot)
         && [div, rc].iter().all(|&reg| self.local(before, setup, reg))
   }

   const fn survives(&self, reg: Reg) -> bool {
      self.isa.caller_saved() & 1 << reg == 0
   }

   fn framed(&self, mut steps: &[Step], reg: Reg) -> bool {
      while let Some(at) = newest_write(steps, reg) {
         match steps[at].op {
            Op::Offset { base, .. } if base == self.frame => return true,
            Op::Offset { base, .. } if base == reg => steps = &steps[..at],
            _ => return false,
         }
      }
      false
   }

   fn local(&self, before: &[Step], setup: &[Step], reg: Reg) -> bool {
      match newest_write(setup, reg).map(|at| setup[at].op) {
         Some(Op::Move { src, .. }) if self.survives(src) => self.framed(before, src),
         _ => self.framed(setup, reg),
      }
   }

   fn reloads(&self, before: &[Step], setup: &[Step], reg: Reg) -> bool {
      let loads = |steps: &[Step], reg: Reg| {
         let last = newest_write(steps, reg).and_then(|at| steps[at].op.load());
         last == Some((reg, self.slot))
      };
      if loads(setup, reg) {
         return true;
      }
      match newest_write(setup, reg).map(|at| setup[at].op) {
         Some(Op::Move { src, .. }) => {
            (self.isa == Isa::Aarch64 || self.survives(src)) && loads(before, src)
         },
         _ => false,
      }
   }
}
