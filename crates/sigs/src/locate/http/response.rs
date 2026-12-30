use std::collections::{
   HashMap,
   HashSet,
};

use super::{
   PIECES_BODY,
   PIECES_RESULT_SIZE,
   ShapeOfResponse,
   WHOLE_RESULT_SIZE,
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Line,
      Op,
      Reg,
      Step,
      flow::{
         self,
         Val,
      },
   },
   pick::Pick,
};

const WORD: usize = 8;

struct Written {
   at:    isize,
   len:   usize,
   value: Val,
}

impl Written {
   fn overlaps(&self, slot: isize) -> bool {
      let end = isize::try_from(self.len).map_or(isize::MAX, |len| self.at.saturating_add(len));
      self.at < slot + WORD.cast_signed() && slot < end
   }

   const fn is_word(&self, slot: isize) -> bool {
      self.at == slot && self.len == WORD
   }
}

pub(super) struct Followed {
   pub body: Body,
   parked:   HashMap<isize, isize>,
}

impl Followed {
   pub(super) fn new(ix: &CodeMap<'_>, steps: Vec<Step>, reg: Reg) -> Self {
      let given = [(reg, 0)];
      let mut body = Body::given(ix, steps, &given);
      let reloads = reloads(ix, &body);
      if !reloads.is_empty() {
         let mut steps = body.steps;
         for (at, op) in reloads {
            steps[at].op = op;
         }
         body = Body::given(ix, steps, &given);
      }
      let parked = parked(ix, &body);
      Self { body, parked }
   }

   pub(super) fn offset(&self, value: Val) -> Option<isize> {
      match value {
         Val::Parked { slot, shift_by } => self.parked.get(&slot).map(|at| at + shift_by),
         _ => value.given(),
      }
   }
}

fn writes(ix: &CodeMap<'_>, body: &Body, into: impl Fn(Val) -> Option<isize>) -> Vec<Written> {
   let mut writes = Vec::new();
   for line in body.lines() {
      let mut add = |to: Val, disp: isize, len: usize, value: Val| {
         let at = into(to).map(|to| to + disp);
         writes.extend(at.map(|at| Written { at, len, value }));
      };
      if let Some(copy) = line.copies(ix) {
         add(copy.to, 0, copy.len, Val::Unknown);
      }
      for (value, place) in line.op().stores() {
         let to = line.reg(place.base);
         add(to, place.disp, usize::from(place.size), line.value(value));
      }
      for lane in ix.lanes(line.step).into_iter().filter(|lane| lane.writes) {
         let (to, place) = (line.reg(lane.place.base), lane.place);
         add(to, place.disp, usize::from(place.size), Val::Unknown);
      }
   }
   writes
}

fn parked(ix: &CodeMap<'_>, body: &Body) -> HashMap<isize, isize> {
   let writes = writes(ix, body, Val::stack);
   let mut parked = HashMap::new();
   for write in writes.iter().filter(|write| write.len == WORD) {
      if let Some(at) = write.value.given() {
         parked.entry(write.at).or_insert(at);
      }
   }
   parked.retain(|&slot, at| {
      let mut over = writes.iter().filter(|write| write.overlaps(slot));
      over.all(|write| write.is_word(slot) && write.value.given() == Some(*at))
   });
   parked
}

fn reloads(ix: &CodeMap<'_>, body: &Body) -> Vec<(usize, Op)> {
   let targets = body.steps.iter().filter_map(|step| {
      match step.op {
         Op::Fork(target) | Op::Jump(target) => Some(target),
         _ => None,
      }
   });
   let targets = targets.collect::<HashSet<_>>();
   let mut held = HashMap::<isize, isize>::new();
   let mut reloads = Vec::new();
   for line in body.lines() {
      if targets.contains(&line.step.at) {
         held.clear();
      }
      if let Some((reg, from)) = line.op().loads_word()
         && let Some(&at) = line.on_stack(from).and_then(|slot| held.get(&slot))
      {
         reloads.extend(pointer(ix, line, at).map(|op| (line.at, op(reg))));
      }
      let stored = line.op().stores().filter_map(|(value, place)| {
         Some(Written {
            at:    line.on_stack(place)?,
            len:   usize::from(place.size),
            value: line.value(value),
         })
      });
      for write in stored {
         held.retain(|&slot, _| !write.overlaps(slot));
         if let Some(at) = write.value.given().filter(|_| write.len == WORD) {
            held.insert(write.at, at);
         }
      }
      if matches!(line.op(), Op::Jump(_) | Op::Ret) || flow::jumps_away(line.step) {
         held.clear();
      }
   }
   reloads
}

fn pointer(ix: &CodeMap<'_>, line: Line<'_>, at: isize) -> Option<impl Fn(Reg) -> Op> {
   let base = ix.isa.sp();
   match (Val::from_given(at), line.reg(base)) {
      (Val::Stack(given), Val::Stack(top)) => {
         let disp = given - top;
         Some(move |reg| Op::Offset { reg, base, disp })
      },
      _ => None,
   }
}

pub(super) fn shape_of_response(ix: &CodeMap<'_>, steps: Vec<Step>) -> Found<ShapeOfResponse> {
   const STATUSES: usize = PIECES_BODY + 0x28;
   let result = Followed::new(ix, steps, ix.isa.returns_through()?);
   let writes = writes(ix, &result.body, |value| result.offset(value));
   let writes = writes.iter().filter_map(|write| {
      let at = usize::try_from(write.at).ok()?;
      Some((at, write.len, write.value))
   });
   let writes = writes.collect::<Vec<_>>();
   let size = writes.iter().map(|(at, len, _)| at + len).max();
   let size = size.ok_or("polling leaves the result slot empty")?;
   if size <= WHOLE_RESULT_SIZE {
      return Ok(ShapeOfResponse::Buffered);
   }
   let word = |index: usize| {
      let at = PIECES_BODY + index * WORD;
      let mut words = writes.iter().filter(|(_, len, _)| *len == WORD);
      words.find_map(|&(to, _, value)| (to == at).then_some(value))
   };
   let [data, state, vtable] = [0, 1, 2].map(word);
   let is_stream = matches!(vtable, Some(Val::Addr(vtable)) if is_stream(ix, vtable));
   if data.is_none() || state.is_none() || !is_stream || size > PIECES_RESULT_SIZE {
      return Err(format!(
         "poll writes {size:#x} bytes, with {data:x?}, {state:x?}, {vtable:x?} as the stream"
      ));
   }
   let halves = writes
      .iter()
      .filter(|(at, len, _)| *len == 2 && *at >= STATUSES);
   let status = halves.map(|(at, ..)| *at).agreed("the response status")?;
   if !status.is_multiple_of(2) {
      return Err(format!("the response status is at {status:#x}"));
   }
   Ok(ShapeOfResponse::Streamed { status })
}

fn is_stream(ix: &CodeMap<'_>, at: usize) -> bool {
   const LARGEST: usize = 0x1000;
   let [next, hint] = [24, 32].map(|slot| at.checked_add(slot).and_then(|slot| ix.code_at(slot)));
   let Some(((vtable, next), _)) = ix.vtable(at).zip(next).zip(hint) else {
      return false;
   };
   ix.image.is_made_of_code(vtable.drop)
      && ix.image.is_function(next)
      && (1..=LARGEST).contains(&vtable.size)
      && vtable.align <= 64
}
