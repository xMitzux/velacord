use std::collections::HashMap;

use iced_x86::{
   Instruction,
   InstructionInfoFactory,
   Mnemonic,
   OpAccess,
   OpKind,
   Register,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      FuncList,
      Isa,
      Line,
      Location,
      Native,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
      flow::Val,
   },
   layout,
   locate::parts::{
      Element,
      Tag,
   },
   pick::Pick,
};

const SOURCE: &str = "components/selectable.rs";
const SHORT: usize = 0x100;
const WORD: usize = 8;
const RCX: Reg = 1;
const RSI: Reg = 6;
const RDI: Reg = 7;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ShapeOfText {
   pub bytes:    usize,
   pub keyed:    usize,
   pub key:      usize,
   pub marks_at: usize,
   pub text:     usize,
   pub caller:   usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SpanLayout {
   pub bytes:  usize,
   pub child:  usize,
   pub handle: usize,
   pub key:    usize,
   pub tag:    Option<Tag<u64>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Handle {
   Pair,
   Triple,
}

impl Handle {
   #[must_use]
   pub const fn words(self) -> usize {
      if matches!(self, Self::Triple) { 3 } else { 2 }
   }
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Selectable {
   pub text:   SelectableText,
   pub handle: SelectionHandle,
   pub scope:  SpanLayout,
   pub region: Element,
   pub caller: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SelectableText {
   pub finish: usize,
   pub places: ShapeOfText,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SelectionHandle {
   pub make:  usize,
   pub shape: Handle,
}

fn only_x86(ix: &CodeMap<'_>) -> Found<()> {
   if matches!(ix.isa, Isa::X86_64 { .. }) {
      return Ok(());
   }
   Err("only x86-64 copies show how text is selected".to_owned())
}

pub fn selectable(ix: &CodeMap<'_>) -> Found<Selectable> {
   only_x86(ix)?;
   let (out, this) = (ix.isa.takes(0)?, ix.isa.takes(1)?);
   let text_as_any = text_as_any(ix)?;
   let text = shape_of_text(ix, &text_as_any)?;
   let read = extent(ix, &text_as_any, this, Way::Read);
   if read != text.caller + WORD {
      return Err(format!(
         "{read:#x} bytes of a SelectableText are read, but {text:x?} was built"
      ));
   }
   let makes_handle = makes_handle(ix)?;
   let handle = match extent(ix, &makes_handle, out, Way::Written) / WORD {
      3 => Handle::Triple,
      _ => Handle::Pair,
   };
   let scope_news = ix
      .source(SOURCE)
      .filter(|func| clones_both(ix, func) && calls_from_source(ix, func));
   let scopes = scope_news
      .iter()
      .map(|scope_new| shape_of_scope(ix, scope_new, handle))
      .collect::<Found<Vec<_>>>()?;
   let scope = scopes.into_iter().alike("selection scope layout")?;
   let makes_region = makes_region(ix, &scope_news)?;
   let scope_into_any = makes_region.call(0)?;
   if extent(ix, &scope_into_any, this, Way::Read) != scope.bytes {
      return Err(format!(
         "{scope_into_any:?} boxes something other than {scope:x?}"
      ));
   }
   let bytes = extent(ix, &makes_region, out, Way::Written).next_multiple_of(WORD);
   let mut locations = ix.locations();
   let location = locations.find(|location| is_source(ix, location));
   Ok(Selectable {
      text: SelectableText {
         finish: text_as_any.start,
         places: text,
      },
      handle: SelectionHandle {
         make:  makes_handle.start,
         shape: handle,
      },
      scope,
      region: Element {
         make: makes_region.start,
         finish: region_as_any(ix, &makes_region, bytes)?,
         bytes,
      },
      caller: location
         .ok_or("no Location lies in the selectable source")?
         .file
         .slot,
   })
}

pub fn copies_selection(ix: &CodeMap<'_>) -> Found<usize> {
   const LISTENER: usize = 0x80;
   only_x86(ix)?;
   let tests_niche = |func: &Func<'_>| {
      let steps = func.steps();
      let mut pairs = steps.windows(2);
      pairs.any(|pair| {
         matches!(pair[0].op, Op::Cmp { value, .. } if value == u64::MAX)
            && matches!(pair[1].native, Native::X86(Mnemonic::Setne))
      })
   };
   let copies = ix.source(SOURCE).filter(tests_niche);
   let copies = copies.filter(|func| {
      let callers = func.callers();
      callers.iter().any(|caller| caller.size() < LISTENER)
   });
   Ok(copies.one("selection copy")?.start)
}

fn is_source(ix: &CodeMap<'_>, location: &Location) -> bool {
   let file = ix.words_behind(location.file).replace('\\', "/");
   file.ends_with(SOURCE)
}

fn location_in(ix: &CodeMap<'_>, line: &Line<'_>, index: usize) -> Option<Location> {
   match line.arg(index) {
      Val::Addr(at) => ix.source_place(at),
      _ => None,
   }
}

fn text_as_any<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   const TYPE_NAME: &[u8] = b"mana_gpui::components::selectable::SelectableText";
   const CALLER: usize = 2;
   let boxes = ix.literal(TYPE_NAME).filter(|func| {
      func.callers().iter().any(|parent| {
         let body = parent.body();
         let mut calls = body
            .lines()
            .filter(|line| line.op().goes_to() == Some(func.start));
         calls.any(|call| location_in(ix, &call, CALLER).is_some())
      })
   });
   boxes.one("SelectableText into_any_element")
}

fn calls_from_source(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const CALLER: usize = 2;
   let body = func.body();
   body.calls().any(|(call, _)| {
      let location = location_in(ix, &call, CALLER);
      location.is_some_and(|location| is_source(ix, &location))
   })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
   Read,
   Written,
}

fn repeated(ix: &CodeMap<'_>, line: &Line<'_>) -> Option<usize> {
   const REP: [u8; 1] = [0xF3];
   const MOVES: [Mnemonic; 4] = [
      Mnemonic::Movsb,
      Mnemonic::Movsw,
      Mnemonic::Movsd,
      Mnemonic::Movsq,
   ];
   let Native::X86(mnemonic) = line.step.native else {
      return None;
   };
   let width = 1 << MOVES.iter().position(|&moves| moves == mnemonic)?;
   match line.reg(RCX) {
      Val::Imm(count) if ix.bytes(line.step.at) == Some(REP) => {
         usize::try_from(count).ok()?.checked_mul(width)
      },
      _ => None,
   }
}

fn extent(ix: &CodeMap<'_>, func: &Func<'_>, owner: Reg, way: Way) -> usize {
   let walked = if way == Way::Read { RSI } else { RDI };
   let body = func.body();
   let held = RegSet::along(ix.isa, &body.steps, owner);
   let ends = body.lines().zip(held).flat_map(|(line, held)| {
      let touched = ix.touches(line.step).into_iter();
      let touched = touched.filter(|touch| touch.writes == (way == Way::Written));
      let touched = touched.filter_map(|touch| {
         let Place { base, size, .. } = touch.place;
         Some((base, touch.place.field()? + usize::from(size)))
      });
      let block = repeated(ix, &line).map(|len| (walked, len));
      let spans = touched.chain(block);
      let spans = spans.filter(move |&(base, _)| held.has(base));
      spans.map(|(_, end)| end)
   });
   ends.max().unwrap_or(0)
}

fn shape_of_text(ix: &CodeMap<'_>, into_any: &Func<'_>) -> Found<ShapeOfText> {
   let parents = into_any.callers();
   let grandparents = parents.callers();
   let near = parents.iter().chain(grandparents.iter());
   let near = near.flat_map(Func::calls).settled().into_iter();
   let news = near
      .filter_map(|start| ix.func(start).ok())
      .filter(|func| func.size() <= SHORT);
   news
      .filter_map(|new| TextStores::of(ix, &new)?.layout())
      .agreed("layout SelectableText::new builds")
}

#[derive(Default)]
struct TextStores {
   zeroed:   Vec<isize>,
   dangling: Vec<isize>,
   caller:   Vec<isize>,
   words:    Vec<isize>,
   wide:     Vec<isize>,
   inner:    Option<isize>,
}

impl TextStores {
   fn of(ix: &CodeMap<'_>, new: &Func<'_>) -> Option<Self> {
      let (out, caller) = (ix.isa.arg(0)?, ix.isa.arg(2)?);
      let body = new.body();
      let outs = RegSet::along(ix.isa, &body.steps, out).into_iter();
      let callers = RegSet::along(ix.isa, &body.steps, caller);
      let mut found = Self::default();
      for (line, (outs, callers)) in body.lines().zip(outs.zip(callers)) {
         let inside = |place: Place| outs.has(place.base).then_some(place.disp);
         match line.op() {
            Op::Offset { reg, base, disp } if reg == out && disp > 0 => {
               let inner = inside(Place::word(base, disp));
               found.inner = found.inner.or(inner);
            },
            Op::Other => {
               let cleared = ix.cleared(line.step);
               let cleared = cleared.filter(|place| usize::from(place.size) == WORD);
               found.zeroed.extend(cleared.and_then(inside));
               let touched = ix.touches(line.step).into_iter();
               let wide = touched.filter(|touch| touch.writes && touch.place.size == 16);
               found
                  .wide
                  .extend(wide.filter_map(|touch| inside(touch.place)));
            },
            op => {
               let store = op
                  .store()
                  .filter(|(_, into)| usize::from(into.size) == WORD);
               if let Some((value, into)) = store
                  && let Some(at) = inside(into)
               {
                  found.put(at, value, line.number(value), callers);
               }
            },
         }
      }
      Some(found)
   }

   fn put(&mut self, at: isize, value: Value, number: Option<u64>, callers: RegSet) {
      match (number, value) {
         (Some(0), _) => self.zeroed.push(at),
         (Some(8), _) => self.dangling.push(at),
         (_, Value::Reg(_)) => self.words.push(at),
         _ => {},
      }
      if callers.holds(value) {
         self.caller.push(at);
      }
   }

   fn string(&self) -> Option<isize> {
      let ends = |start: isize| self.words.contains(&(start + 16));
      let moved = self.wide.iter().copied().filter(|&start| ends(start));
      moved.lone().or_else(|| {
         let own = self.words.iter().copied();
         let mut own = own
            .filter(|at| !self.caller.contains(at))
            .collect::<Vec<_>>();
         own.sort_unstable();
         let data = *own.first()?;
         (own == [data, data + 8, data + 16]).then_some(data)
      })
   }

   fn layout(mut self) -> Option<ShapeOfText> {
      self.caller.sort_unstable();
      let ([key, caller], [pointer]) = (&self.caller[..], &self.dangling[..]) else {
         return None;
      };
      let (key_tag, marks_at) = (key - 8, pointer - 8);
      let empty = [key_tag, marks_at, marks_at + 16];
      if !empty.iter().all(|at| self.zeroed.contains(at)) {
         return None;
      }
      let text = self.inner.or_else(|| self.string())?;
      let [key_tag, key, marks_at, text, caller] =
         [key_tag, *key, marks_at, text, *caller].map(|at| usize::try_from(at).ok());
      Some(ShapeOfText {
         bytes:    caller? + WORD,
         keyed:    key_tag?,
         key:      key?,
         marks_at: marks_at?,
         text:     text?,
         caller:   caller?,
      })
   }
}

fn makes_handle<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   const CELLS: usize = 3;
   const LONGEST: usize = 0x400;
   let source = ix.source(SOURCE);
   let callers = source.callers();
   let near = ix.funcs(source.iter().chain(callers.iter()).map(|func| func.start));
   let near = || near.iter().copied().filter(|func| func.size() <= LONGEST);
   let with_helpers = |func: &Func<'_>| {
      let helpers = func.calls().into_iter().settled().into_iter();
      let helpers = helpers.filter_map(|start| ix.func(start).ok());
      let helpers = helpers.filter(|helper| {
         helper.size() <= LONGEST && super::header::needs_no_argument(ix, helper.start)
      });
      let made = helpers.flat_map(|helper| allocators(&helper));
      seen_most_often(made.chain(allocators(func)))
   };
   let what = "making the handle of a selection";
   let mut own = near().filter(|func| allocations(func) >= CELLS).peekable();
   if own.peek().is_some() {
      return own.single(what);
   }
   near()
      .filter(|func| with_helpers(func) >= CELLS)
      .single(what)
}

pub(super) fn allocations(func: &Func<'_>) -> usize {
   seen_most_often(allocators(func).into_iter())
}

fn allocators(func: &Func<'_>) -> Vec<usize> {
   let body = func.body();
   let allocates =
      |line: &Line<'_>| matches!((line.arg(0), line.arg(1)), (Val::Imm(1..), Val::Imm(8)));
   let calls = body.calls().filter(|(line, _)| allocates(line));
   calls.map(|(_, callee)| callee).collect()
}

fn seen_most_often(called: impl Iterator<Item = usize>) -> usize {
   called.tally().first().map_or(0, |&(times, _)| times)
}

fn clones_both(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   let [first, pair] = ix.isa.first_args();
   let steps = func.steps();
   if is_cloned_from(ix, &steps, pair) {
      return true;
   }
   let held = RegSet::along(ix.isa, &steps, pair);
   let calls = steps
      .iter()
      .zip(held)
      .filter_map(|(step, held)| Some((ix.func(step.op.callee()?).ok()?, held)));
   let mut passed = calls.flat_map(|(callee, held)| {
      let passed = [first, pair].into_iter().filter(move |&reg| held.has(reg));
      passed.map(move |reg| (callee, reg))
   });
   passed.any(|(callee, reg)| is_cloned_from(ix, &callee.steps(), reg))
}

fn is_cloned_from(ix: &CodeMap<'_>, steps: &[Step], pair: Reg) -> bool {
   const REACH: usize = 4;
   let held = RegSet::along(ix.isa, steps, pair);
   let clones = |word: isize| {
      let mut loads = steps.iter().zip(&held).enumerate();
      loads.any(|(at, (step, held))| {
         let Some((cell, from)) = step.op.load() else {
            return false;
         };
         let is_word = from == Place::word(from.base, word) && held.has(from.base);
         let next = steps[at + 1..].iter().take(REACH);
         let mut next = next.take_while(|step| !step.sets(cell));
         is_word && next.any(|step| counts_up(ix, step, cell))
      })
   };
   clones(0) && clones(8)
}

fn counts_up(ix: &CodeMap<'_>, step: &Step, cell: Reg) -> bool {
   matches!(step.native, Native::X86(Mnemonic::Inc))
      && ix.changed(step) == Some(Place::word(cell, 0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
   Key,
   Zero,
   Handle,
   Called,
   Other,
   Imm(u64),
   Moved(isize),
}

#[derive(Clone, Copy, Debug)]
struct Piece {
   at:   isize,
   size: usize,
   kind: Field,
}

impl Piece {
   const fn end(&self) -> isize {
      self.at + self.size.cast_signed()
   }
}

struct StoresOfScope<'a> {
   ix:      &'a CodeMap<'a>,
   info:    InstructionInfoFactory,
   handles: RegSet,
   words:   RegSet,
   loaded:  HashMap<Register, isize>,
   frame:   Vec<Piece>,
   scope:   Vec<Piece>,
}

impl<'a> StoresOfScope<'a> {
   fn of(ix: &'a CodeMap<'a>, scope_new: &Func<'_>) -> Found<Self> {
      let args = [ix.isa.takes(0)?, ix.isa.takes(1)?, ix.isa.takes(2)?];
      let body = scope_new.body();
      let [outs, handles, keys] = args.map(|arg| RegSet::along(ix.isa, &body.steps, arg));
      let mut found = Self {
         ix,
         info: InstructionInfoFactory::new(),
         handles: RegSet::default(),
         words: RegSet::default(),
         loaded: HashMap::new(),
         frame: Vec::new(),
         scope: Vec::new(),
      };
      for (line, out) in body.lines().zip(outs) {
         found.handles = handles[line.at];
         found.pass(&line, out, keys[line.at]);
      }
      found.scope.sort_by_key(|piece| piece.at);
      Ok(found)
   }

   fn pass(&mut self, line: &Line<'_>, out: RegSet, keys: RegSet) {
      let words = self.words;
      self.follow_words(line);
      let Some(insn) = self.ix.x86(line.step) else {
         return;
      };
      if self.ix.isa.arg(1).is_some_and(|arg| self.handles.has(arg)) {
         self.frame.extend(handle_after_clone(self.ix, line));
      }
      let access = self.info.info(&insn).op0_access();
      let writes = matches!(
         access,
         OpAccess::Write | OpAccess::ReadWrite | OpAccess::CondWrite
      );
      let sets_register = writes && insn.op0_kind() == OpKind::Register;
      let written = sets_register.then(|| insn.op0_register().full_register());
      let calls = line.op().callee().is_some();
      self.loaded.retain(|&reg, _| {
         let survives = general(reg).map(|reg| !line.step.sets(reg));
         survives.unwrap_or_else(|| !calls && written != Some(reg))
      });
      if out.has(RDI)
         && let Some(head) = head_it_copies(self.ix, line)
      {
         self.scope.push(head);
         return;
      }
      let base = general(insn.memory_base()).filter(|_| insn.memory_index() == Register::None);
      let disp = isize::try_from(insn.memory_displacement64().cast_signed()).ok();
      let place = base.zip(disp);
      let place = place.map(|(base, disp)| Place::word(base, disp));
      let slot = place.and_then(|place| line.on_stack(place));
      let moves = matches!(
         insn.mnemonic(),
         Mnemonic::Mov | Mnemonic::Movups | Mnemonic::Movaps | Mnemonic::Movdqu
      );
      if insn.op_count() != 2 || insn.op0_kind() != OpKind::Memory || !writes {
         if moves && insn.op1_kind() == OpKind::Memory {
            self.loaded.extend(written.zip(slot));
         }
         return;
      }
      let kind = match (stored(&insn, keys), line.op().store()) {
         (Field::Other, Some((value, into))) if into.size == 8 && words.holds(value) => {
            Field::Handle
         },
         (kind, _) => kind,
      };
      let size = insn.memory_size().size();
      let into_scope = place.filter(|place| out.has(place.base) && place.disp >= 0);
      if let Some(place) = into_scope {
         let source = self.loaded.get(&insn.op1_register().full_register());
         let source = source.filter(|_| moves).copied();
         self.scope.push(Piece {
            at: place.disp,
            size,
            kind: source.map_or(kind, Field::Moved),
         });
      } else {
         self.frame.extend(slot.map(|at| Piece { at, size, kind }));
      }
   }

   fn follow_words(&mut self, line: &Line<'_>) {
      let word = line.op().load().filter(|(_, from)| {
         let is_word = from.size == 8 && [0, 8, 16].contains(&from.disp);
         is_word && self.handles.has(from.base)
      });
      self.words.lose(self.ix.isa, line.step);
      if let Some((reg, _)) = word {
         self.words.add(reg);
      }
   }

   fn fields(&self) -> Found<Vec<Piece>> {
      let mut end = 0;
      let mut fields = Vec::new();
      for piece in &self.scope {
         if piece.at != end {
            return Err(format!("the selection scope has a gap at {end:#x}"));
         }
         end = piece.end();
         let Field::Moved(from) = piece.kind else {
            fields.push(*piece);
            continue;
         };
         let until = from + piece.size.cast_signed();
         let held = self
            .frame
            .iter()
            .filter(|held| held.at >= from && held.end() <= until);
         let known = fields.len();
         fields.extend(held.map(|held| {
            Piece {
               at: piece.at + held.at - from,
               ..*held
            }
         }));
         if fields.len() == known {
            fields.push(Piece {
               kind: Field::Called,
               ..*piece
            });
         }
      }
      Ok(fields)
   }
}

fn general(register: Register) -> Option<Reg> {
   if register.is_gpr64() {
      Reg::try_from(register.number()).ok()
   } else {
      None
   }
}

fn handle_after_clone(ix: &CodeMap<'_>, line: &Line<'_>) -> Vec<Piece> {
   let clone = line.op().callee().and_then(|callee| ix.func(callee).ok());
   let (Some(clone), Val::Stack(at), Some(out)) = (clone, line.arg(0), ix.isa.arg(0)) else {
      return Vec::new();
   };
   let words = 0..extent(ix, &clone, out, Way::Written) / WORD;
   let words = words.map(|word| {
      Piece {
         at:   at + (word * WORD).cast_signed(),
         size: WORD,
         kind: Field::Handle,
      }
   });
   words.collect()
}

fn head_it_copies(ix: &CodeMap<'_>, line: &Line<'_>) -> Option<Piece> {
   match (line.reg(RSI), line.reg(RCX)) {
      (Val::Stack(from), Val::Imm(len)) if ix.repeats_movsb(line.step) => {
         Some(Piece {
            at:   0,
            size: usize::try_from(len).ok()?,
            kind: Field::Moved(from),
         })
      },
      _ => None,
   }
}

fn stored(insn: &Instruction, keys: RegSet) -> Field {
   let is_mov = insn.mnemonic() == Mnemonic::Mov;
   match (insn.op1_kind(), insn.try_immediate(1)) {
      (OpKind::Register, _) => {
         let key = general(insn.op1_register().full_register());
         match key.filter(|&key| keys.has(key)) {
            Some(_) => Field::Key,
            None => Field::Other,
         }
      },
      (_, Ok(0)) if is_mov || insn.mnemonic() == Mnemonic::And => Field::Zero,
      (OpKind::Immediate8to64 | OpKind::Immediate32to64, Ok(value)) if is_mov => Field::Imm(value),
      _ => Field::Other,
   }
}

fn shape_of_scope(ix: &CodeMap<'_>, scope_new: &Func<'_>, shape: Handle) -> Found<SpanLayout> {
   let stores = StoresOfScope::of(ix, scope_new)?;
   let fields = stores.fields()?;
   let size = stores.scope.last().map_or(0, Piece::end);
   laid_out(&fields, size, shape)
      .ok_or_else(|| format!("{scope_new:?} fills a selection scope with {fields:x?}"))
}

fn laid_out(fields: &[Piece], size: isize, shape: Handle) -> Option<SpanLayout> {
   let of = |kind: Field| fields.iter().filter(move |field| field.kind == kind);
   let key = of(Field::Key).lone().filter(|key| key.size == WORD)?;
   let (words, tag) = words_of_handle(fields, shape)?;
   let handle = *words.first()?;
   let word_after = |(nth, &at): (usize, &isize)| at == handle + (nth * WORD).cast_signed();
   if words.len() != shape.words() || !words.iter().enumerate().all(word_after) {
      return None;
   }
   let called = of(Field::Called).collect::<Vec<_>>();
   let child = called.first()?;
   let joined = called.windows(2).all(|pair| pair[0].end() == pair[1].at);
   let span = called.iter().map(|piece| piece.size).sum::<usize>();
   if !joined || span != layout::ELEMENT_SPACE {
      return None;
   }
   let [size, child, handle, key] =
      [size, child.at, handle, key.at].map(|at| usize::try_from(at).ok());
   Some(SpanLayout {
      bytes: size?,
      child: child?,
      handle: handle?,
      key: key?,
      tag,
   })
}

fn words_of_handle(fields: &[Piece], shape: Handle) -> Option<(Vec<isize>, Option<Tag<u64>>)> {
   let whole = || fields.iter().filter(|field| field.size == WORD);
   let words = |kinds: &[Field]| {
      let words = whole().filter(|field| kinds.contains(&field.kind));
      words.map(|field| field.at).collect::<Vec<_>>()
   };
   let cloned = words(&[Field::Handle]);
   let unknown = fields.iter().filter(|field| field.kind == Field::Other);
   let unknown = unknown.count();
   if shape == Handle::Pair {
      let mut both = words(&[Field::Handle, Field::Other]);
      both.sort_unstable();
      let is_pair = both.len() == 2 && cloned.len() + unknown == 2;
      return is_pair.then_some((both, None));
   }
   let tags = whole().filter_map(|field| {
      match field.kind {
         Field::Imm(value) => Some((field.at, value)),
         _ => None,
      }
   });
   let (at, value) = tags.lone().filter(|_| unknown == 0)?;
   let at = usize::try_from(at).ok()?;
   Some((cloned, Some(Tag { at, value })))
}

fn makes_region<'ix>(ix: &'ix CodeMap<'ix>, scope_news: &FuncList<'_>) -> Found<Func<'ix>> {
   const NAME: &[u8] = b"scope";
   let mut takers = Vec::new();
   for scope_new in scope_news.iter() {
      for parent in scope_new.callers() {
         let body = parent.body();
         let mut built = Vec::new();
         for (call, callee) in body.calls() {
            if callee == scope_new.start {
               built.extend(Some(call.arg(0)).filter(|out| matches!(out, Val::Stack(_))));
            } else if built.contains(&call.arg(2)) {
               takers.push(callee);
            }
         }
      }
   }
   let takers = takers.into_iter().settled().into_iter();
   let takers = takers.filter_map(|start| ix.func(start).ok());
   let named = takers.filter(|func| {
      func
         .loads()
         .any(|at| ix.image.read(at, NAME.len()) == Some(NAME))
   });
   named.single("making the region of a selection")
}

fn region_as_any(ix: &CodeMap<'_>, makes_region: &Func<'_>, size: usize) -> Found<usize> {
   let this = ix.isa.takes(1)?;
   let after = |parent: Func<'_>| {
      let steps = parent.steps();
      let calls = steps.iter().filter_map(|step| step.op.callee());
      calls.skip_while(|&call| call != makes_region.start).nth(1)
   };
   let boxes_region = |start: &usize| {
      ix.func(*start).is_ok_and(|func| {
         let is_box = func.size() <= SHORT && func.calls().len() == 1;
         is_box && moved(ix, &func, this) == size
      })
   };
   let next = makes_region.callers().into_iter().filter_map(after);
   next
      .filter(boxes_region)
      .agreed("into_any_element of a selection region")
}

fn moved(ix: &CodeMap<'_>, func: &Func<'_>, this: Reg) -> usize {
   let body = func.body();
   let blocks = body.lines().filter(|line| ix.repeats_movsb(line.step));
   let lens = blocks.filter_map(|line| {
      match line.reg(RCX) {
         Val::Imm(len) => usize::try_from(len).ok(),
         _ => None,
      }
   });
   lens
      .last()
      .unwrap_or_else(|| extent(ix, func, this, Way::Read))
}
