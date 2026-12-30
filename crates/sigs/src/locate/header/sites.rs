use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Isa,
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
   locate::rows::hookable,
   pick::Pick,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpotInHeader {
   pub add_name:   usize,
   pub builder:    usize,
   pub make_name:  usize,
   pub id_slot:    usize,
   pub add_extras: Option<usize>,
}

pub(super) struct Search<'a> {
   pub ix:         &'a CodeMap<'a>,
   pub builders:   &'a [usize],
   pub child_node: usize,
   pub template:   usize,
}

#[derive(Clone, Copy)]
struct Producer {
   start: usize,
   users: usize,
}

struct PutsNameIn {
   call:     Step,
   producer: Producer,
   frame:    Option<isize>,
}

fn frame(isa: Isa, line: Line<'_>) -> Option<isize> {
   const RBP: Reg = 5;
   let is_win64 = matches!(isa, Isa::X86_64 { win64: true });
   line.reg(if is_win64 { RBP } else { isa.sp() }).stack()
}

fn maker(body: &Body, at: usize, reg: Reg) -> Option<(usize, usize)> {
   let call = body.call_behind(at, reg)?;
   Some((call.at, call.op().callee()?))
}

impl Search<'_> {
   fn producer(&self, start: usize) -> Option<Producer> {
      let callers = self.ix.func(start).ok()?.plain_callers();
      let foreign = |start: usize| !self.builders.contains(&start);
      if callers.is_empty() || callers.iter().any(|caller| foreign(caller.start)) {
         return None;
      }
      Some(Producer {
         start,
         users: callers.len(),
      })
   }

   fn wrapped(&self, body: &Body, at: usize, reg: Reg) -> Option<Producer> {
      let (from, wrapper) = maker(body, at, reg)?;
      self.producer(wrapper).or_else(|| {
         let (_, start) = maker(body, from, self.ix.isa.arg(0)?)?;
         self.producer(start)
      })
   }

   fn names(&self, body: &Body, producer: impl Fn(usize) -> Option<Producer>) -> Vec<PutsNameIn> {
      let adds = body
         .calls()
         .filter(|&(_, callee)| callee == self.child_node);
      let names = adds.filter_map(|(line, _)| {
         Some(PutsNameIn {
            call:     *line.step,
            producer: producer(line.at)?,
            frame:    frame(self.ix.isa, line),
         })
      });
      names.collect()
   }

   fn in_helpers(
      &self,
      builder: usize,
      body: &Body,
      wanted: impl Fn(&Producer) -> bool,
   ) -> Found<Vec<PutsNameIn>> {
      const ARGS: std::ops::Range<usize> = 1..4;
      let isa = self.ix.isa;
      let (node, child) = (isa.takes(0)?, isa.takes(1)?);
      let mut names = Vec::new();
      for (line, helper) in body.calls() {
         let Ok(helper) = self.ix.func(helper) else {
            continue;
         };
         if helper.plain_callers().starts() != [builder] {
            continue;
         }
         let direct = maker(body, line.at, child).and_then(|(_, start)| self.producer(start));
         let direct = direct.filter(&wanted).map(|producer| (child, producer));
         let passed = direct.or_else(|| {
            let mut wrapped = ARGS.filter_map(|index| {
               let arg = isa.arg(index)?;
               Some((arg, self.wrapped(body, line.at, arg)?))
            });
            wrapped.next().filter(|(_, producer)| wanted(producer))
         });
         let Some((entry, producer)) = passed else {
            continue;
         };
         let inner = helper.flat_body();
         let holds = RegSet::along(isa, &inner.steps, entry);
         let from_entry = |at: usize| {
            let wraps = || maker(&inner, at, child).is_some_and(|(from, _)| holds[from].has(node));
            (holds[at].has(child) || wraps()).then_some(producer)
         };
         let outer = line
            .reg(isa.sp())
            .stack()
            .map(|sp| sp - isa.pushed_by_call());
         names.extend(self.names(&inner, from_entry).into_iter().map(|name| {
            PutsNameIn {
               frame: outer.zip(name.frame).map(|(outer, frame)| outer + frame),
               ..name
            }
         }));
      }
      Ok(names)
   }

   pub(super) fn site(&self, builder: usize, body: &Body) -> Found<SpotInHeader> {
      let child = self.ix.isa.takes(1)?;
      let is_shared = |producer: &Producer| producer.users == self.builders.len();
      let any_shared = |names: &[PutsNameIn]| names.iter().any(|name| is_shared(&name.producer));
      let mut names = self.names(body, |at| self.producer(maker(body, at, child)?.1));
      let alone = names.is_empty();
      let wanted = |producer: &Producer| alone || is_shared(producer);
      if !any_shared(&names) {
         names.extend(self.in_helpers(builder, body, wanted)?);
      }
      if names.is_empty() || !alone && !any_shared(&names) {
         names.extend(self.names(body, |at| self.wrapped(body, at, child).filter(wanted)));
      }
      let most = names.iter().map(|name| name.producer.users).max();
      let name = names
         .into_iter()
         .filter(|name| Some(name.producer.users) == most)
         .single("adding the name to a header")?;
      let site = name.call.at;
      if matches!(self.ix.isa, Isa::X86_64 { .. }) && !hookable(self.ix, &name.call) {
         return Err(format!(
            "no room for a hook at the header name add {site:#x}"
         ));
      }
      let frame = name.frame.ok_or("no frame at the header name add")?;
      let id = self.message_id(body)?;
      Ok(SpotInHeader {
         add_name: site,
         builder,
         make_name: name.producer.start,
         id_slot: usize::try_from(id - frame).map_err(|_| {
            format!("{id:#x} holds the message's id, that's outside the frame of {frame:#x}")
         })?,
         add_extras: self.extras(&name.call),
      })
   }

   fn message_id(&self, body: &Body) -> Found<isize> {
      const REACH: usize = 8;
      let at = body
         .loading(self.template)
         .ok_or("no load of the header app tag template")?;
      let stored = body.lines().take(at).rev().take(REACH);
      let mut slots = stored.filter_map(|line| {
         let mut values = line.op().stores().map(|(value, _)| line.value(value));
         values.find_map(Val::stack)
      });
      slots
         .next()
         .ok_or_else(|| "no message id before the header app tag".to_owned())
   }

   fn extras(&self, call: &Step) -> Option<usize> {
      const REACH: usize = 32;
      const COUNT: isize = 0x10;
      const COUNTS: std::ops::RangeInclusive<u64> = 2..=6;
      let steps = self.ix.function(call.at)?.plain_steps();
      let mut after = steps
         .iter()
         .skip_while(|step| step.at != call.at)
         .skip(1)
         .take(REACH);
      let mut listed = false;
      let next = after.find(|step| {
         listed |= step.op.store().is_some_and(|(value, place)| {
            let counts = matches!(value, Value::Imm(count) if COUNTS.contains(&count));
            counts && (place.disp, place.size) == (COUNT, 8)
         });
         flow::calls(step)
      })?;
      (listed && matches!(next.op, Op::Call(_)) && hookable(self.ix, next)).then_some(next.at)
   }
}
