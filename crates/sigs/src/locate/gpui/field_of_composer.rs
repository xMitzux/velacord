use phoenix_hook::arm64::Insn;

use super::views::{
   view_in_use,
   window_to_render,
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
      Step,
      Value,
   },
   locate::{
      composer,
      fields,
      terms::{
         Moment,
         Term,
         evaluate,
      },
   },
   pick::Pick,
};

const RICH: &[u8] = b"mana_gpui::components::rich_text::state::RichTextState";
const FOCUS_LOG: &[u8] = b"caret focus state changed";

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub struct FieldOfComposer {
   pub editor: usize,
   pub active: usize,
   pub insert: Insertion,
   pub field:  Option<usize>,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub enum Insertion {
   Call(usize),
   Update(InsertUpdate),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct InsertUpdate {
   pub update:    usize,
   pub table:     usize,
   pub name:      usize,
   pub name_size: usize,
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub struct FocusOfRichText {
   pub changed:  usize,
   pub given:    ArgsForObserver,
   pub editor:   usize,
   pub handle:   usize,
   pub in_focus: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum ArgsForObserver {
   Captures,
   Context,
}

fn body(ix: &CodeMap<'_>, func: &Func<'_>) -> Vec<Step> {
   if ix.isa == Isa::Aarch64 {
      func.plain_steps()
   } else {
      func.steps()
   }
}

fn callback_body(ix: &CodeMap<'_>, callback: usize) -> Vec<Step> {
   const VENEER: usize = 48;
   let func = ix.func(callback);
   let mut steps = func.map_or_else(|_| Vec::new(), |func| body(ix, &func));
   if ix.isa != Isa::Aarch64 {
      return steps;
   }
   let setup = |step: &Step| {
      let veneer = ix.func(step.op.callee()?).ok()?;
      let mut steps = Some(veneer)
         .filter(|veneer| veneer.size() <= VENEER)?
         .steps();
      let Native::Arm64(Insn::Br { rn }) = steps.pop()?.native else {
         return None;
      };
      let opens = |step: &Step| step.op.load() == Some((rn, Place::word(2, 24)));
      steps.iter().any(opens).then_some(steps)
   };
   for at in (0..steps.len()).rev() {
      if let Some(setup) = setup(&steps[at]) {
         steps.splice(at..at, setup);
      }
   }
   steps
}

fn focus_observer<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   ix.literal(FOCUS_LOG)
      .one("the caret of rich text changes its focus")
}

fn window_in_use(ix: &CodeMap<'_>) -> Found<usize> {
   let given = |position| Term::given(ix.isa, position);
   let steps = body(ix, &focus_observer(ix)?);
   let logs = |step: &Step| {
      let text = step.op.address();
      text.is_some_and(|(_, at)| ix.image.read(at, FOCUS_LOG.len()) == Some(FOCUS_LOG))
   };
   let before = steps
      .iter()
      .position(logs)
      .ok_or("the caret never logs its focus")?;
   let windows = [given(0).word(0).word(0), given(1)];
   let apps = [given(3), given(2).word(0)];
   let (mut cells, mut checks) = (Vec::new(), Vec::new());
   evaluate(ix, &steps[..before], |now| {
      cells.extend(
         windows
            .iter()
            .filter_map(|window| activation_cell(now, window)),
      );
      if windows.contains(&now.arg(0)) && apps.contains(&now.arg(1)) {
         checks.extend(now.step.op.callee());
      }
   });
   for check in checks {
      let getter = ix.func(check)?.calls().into_iter().next();
      let Some(getter) = getter.and_then(|getter| ix.func(getter).ok()) else {
         continue;
      };
      evaluate(ix, &getter.steps(), |now| {
         cells.extend(activation_cell(now, &given(0)));
      });
   }
   cells
      .into_iter()
      .alike("where rich text notes that its window is active")
}

fn activation_cell(now: &Moment<'_>, window: &Term) -> Option<usize> {
   const ACTIVE: isize = 16;
   let (_, place) = now.step.op.load()?;
   let cell = now.reg(place.base).field_of(window, 8)?;
   let cell = usize::try_from(cell).ok()?;
   (place == Place::byte(place.base, ACTIVE)).then_some(cell)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Opened {
   entity: usize,
   by:     usize,
   source: usize,
}

pub fn focus(ix: &CodeMap<'_>) -> Found<FocusOfRichText> {
   let given = |position| Term::given(ix.isa, position);
   let observer = focus_observer(ix)?;
   let forms = [
      (
         ArgsForObserver::Captures,
         given(1),
         given(0).word(0).word(0),
      ),
      (ArgsForObserver::Context, given(0), given(1)),
   ];
   let (mut opened, mut tests) = (Vec::new(), Vec::new());
   evaluate(ix, &body(ix, &observer), |now| {
      let Some(callee) = now.step.op.callee() else {
         return;
      };
      let test = forms.iter().find_map(|(args, state, window)| {
         let handle = now.arg(0).past(state).filter(|&by| by != 0)?;
         let handle = usize::try_from(handle).ok()?;
         (now.arg(1) == *window).then_some((*args, handle, callee))
      });
      match test {
         Some(test) => tests.push(test),
         None => opened.extend(captured(ix, now, callee)),
      }
   });
   let (args, handle, test) = tests
      .into_iter()
      .alike("the focus check of the rich text")?;
   let weak = match args {
      ArgsForObserver::Captures => {
         opened
            .into_iter()
            .next()
            .ok_or("no rich-text entity is opened")?
      },
      ArgsForObserver::Context => entity_in_context(ix, &observer)?,
   };
   if !reads_id(ix, weak) {
      return Err("a weak entity can't be opened with its id any more".to_owned());
   }
   let mut focused = None;
   evaluate(ix, &body(ix, &ix.func(test)?), |now| {
      let load = now.step.op.load().filter(|(_, place)| place.size == 4);
      let field = load.and_then(|(_, place)| {
         let field = now
            .reg(place.base)
            .past(&given(1))?
            .checked_add(place.disp)?;
         usize::try_from(field).ok()
      });
      focused = focused.or(field);
   });
   Ok(FocusOfRichText {
      changed: observer.start,
      given: args,
      editor: weak.entity,
      handle,
      in_focus: focused.ok_or("the focus test reads nothing from the window")?,
   })
}

fn captured(ix: &CodeMap<'_>, now: &Moment<'_>, by: usize) -> Option<Opened> {
   let captures = Term::given(ix.isa, 0);
   [0, 1].into_iter().find_map(|source| {
      let entity = now
         .arg(source)
         .field_of(&captures, 8)
         .filter(|&at| at > 0)?;
      Some(Opened {
         entity: usize::try_from(entity).ok()?,
         by,
         source,
      })
   })
}

fn entity_in_context(ix: &CodeMap<'_>, observer: &Func<'_>) -> Found<Opened> {
   let mut found = Vec::new();
   for callback in observer.callers().iter() {
      let mut opened = Vec::new();
      evaluate(ix, &body(ix, callback), |now| {
         let Some(callee) = now.step.op.callee() else {
            return;
         };
         if callee != observer.start {
            let into = now.reg(ix.isa.sret());
            opened.extend(captured(ix, now, callee).map(|weak| (into, weak)));
            return;
         }
         let Term::Stack(context) = now.arg(2) else {
            return;
         };
         found.extend(opened.iter().filter_map(|&(ref into, weak)| {
            let Term::Stack(into) = *into else {
               return None;
            };
            let entity = usize::try_from(into - context).ok()?;
            Some(Opened { entity, ..weak })
         }));
      });
   }
   found
      .into_iter()
      .alike("the context entity of the rich text")
}

fn reads_id(ix: &CodeMap<'_>, weak: Opened) -> bool {
   let Ok(func) = ix.func(weak.by) else {
      return false;
   };
   let source = Term::given(ix.isa, weak.source);
   let mut reads = false;
   evaluate(ix, &body(ix, &func), |now| {
      let load = now.step.op.load();
      reads |= load.is_some_and(|(_, place)| {
         place == Place::word(place.base, 8) && now.reg(place.base) == source
      });
   });
   reads
}

struct Update {
   editor:   Term,
   app:      Term,
   capture:  Term,
   callback: usize,
   table:    usize,
   target:   usize,
}

fn updates(ix: &CodeMap<'_>, func: &Func<'_>) -> Vec<Update> {
   let mut updates = Vec::new();
   evaluate(ix, &body(ix, func), |now| {
      updates.extend(update_at(ix, now));
   });
   updates
}

fn update_at(ix: &CodeMap<'_>, now: &Moment<'_>) -> Option<Update> {
   const CLOSURE: (usize, usize) = (24, 8);
   const CALL: usize = 32;
   let target = now.step.op.callee()?;
   let address = |position| usize::try_from(now.arg(position).number()?).ok();
   let (name, size, table) = (address(2)?, address(3)?, address(5)?);
   let layout = ix.vtable(table).map(|table| (table.size, table.align));
   let named = size == RICH.len() && ix.image.read(name, size) == Some(RICH);
   if !named || layout != Some(CLOSURE) {
      return None;
   }
   let (editor, closure) = (now.arg(1), now.arg(4));
   (now.read(&closure, 8, 8) == editor).then_some(Update {
      editor,
      app: now.arg(0),
      capture: now.read(&now.read(&closure, 0, 8), 0, 8),
      callback: ix.image.one_word_from(table + CALL)?,
      table,
      target,
   })
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Mention {
   editor: usize,
   update: usize,
   insert: usize,
}

fn mention(ix: &CodeMap<'_>) -> Found<Mention> {
   let given = |position| Term::given(ix.isa, position);
   let author = ix.source("chat/author_mention.rs").one("mention author")?;
   let mut found = Vec::new();
   for update in updates(ix, &author) {
      let editor = update.editor.past(&given(0)).filter(|&at| at != 0);
      let Some(editor) = editor.and_then(|at| usize::try_from(at).ok()) else {
         continue;
      };
      if update.app != given(3).word(0) {
         continue;
      }
      evaluate(ix, &callback_body(ix, update.callback), |now| {
         let context = now.arg(3);
         if let Some(insert) = now.step.op.callee()
            && matches!(context, Term::Stack(_))
            && now.arg(0) == given(1)
            && now.read(&context, 0, 8) == given(3)
         {
            found.push(Mention {
               editor,
               update: update.target,
               insert,
            });
         }
      });
   }
   found
      .into_iter()
      .alike("mentioning an author in the editor")
}

type Slot = (Reg, isize);

struct Pane {
   reg:    Reg,
   editor: isize,
   homes:  Vec<Reg>,
   spills: Vec<Slot>,
   first:  Vec<Slot>,
}

impl Pane {
   fn of(ix: &CodeMap<'_>, steps: &[Step], editor: usize) -> Option<Self> {
      const HEAD: usize = 95;
      let reg = ix.isa.slot_arg(0)?;
      let frame = [ix.isa.sp(), if ix.isa == Isa::Aarch64 { 29 } else { 5 }];
      let stored = |step: &Step| {
         let (value, place) = step.op.store()?;
         let Value::Reg(value) = value else {
            return None;
         };
         let framed = place.size == 8 && frame.contains(&place.base);
         framed.then_some((value, (place.base, place.disp)))
      };
      let pane = Term::Arg(reg);
      let (mut homes, mut first) = (Vec::new(), Vec::new());
      evaluate(ix, &steps[..steps.len().min(HEAD)], |now| {
         let spill = stored(now.step).filter(|&(value, _)| value == reg && now.reg(reg) == pane);
         first.extend(spill.map(|(_, slot)| slot));
         if let Op::Move { dst, src } = now.step.op
            && now.reg(src) == pane
            && kept(ix.isa, dst)
         {
            homes.push(dst);
         }
      });
      let spills = steps.iter().filter_map(stored);
      let spills = spills.filter(|(value, _)| homes.contains(value));
      Some(Self {
         reg,
         editor: isize::try_from(editor).ok()?,
         spills: spills.map(|(_, slot)| slot).collect(),
         homes,
         first,
      })
   }

   fn loaded(&self, before: &[Step], step: &Step) -> Option<Reg> {
      let (reg, place) = step.op.load().filter(|(_, place)| place.size == 8)?;
      let slot = (place.base, place.disp);
      let is_slot = |step: &&Step| {
         let stored = step.op.store();
         stored.is_some_and(|(_, place)| (place.base, place.disp) == slot)
      };
      let holds = self.spills.contains(&slot)
         || self.first.contains(&slot) && before.iter().filter(is_slot).count() == 1;
      holds.then_some(reg)
   }

   fn reloaded(&self, isa: Isa, before: &[Step], step: &Step) -> Vec<Reg> {
      const REACH: usize = 3;
      if let Op::Offset { base, .. } = step.op {
         let near = before.iter().rev().take(REACH);
         let last = near.clone().find(|step| step.sets(base));
         let reg = last.and_then(|step| self.loaded(before, step));
         return reg.filter(|&reg| reg == base).into_iter().collect();
      }
      let (mut written, mut regs) = (0_u32, Vec::new());
      for step in before.iter().rev() {
         let reg = self.loaded(before, step);
         regs.extend(reg.filter(|&reg| written & 1 << reg == 0 && kept(isa, reg)));
         written |= step.writes;
      }
      regs
   }

   const fn names_editor(&self, step: &Step) -> bool {
      match step.op {
         Op::Offset { disp, .. } => disp == self.editor,
         Op::Imm { value, .. } => value.cast_signed() == self.editor as i64,
         _ => false,
      }
   }
}

const fn kept(isa: Isa, reg: Reg) -> bool {
   isa.caller_saved() & 1 << reg == 0
}

fn paints_editor(ix: &CodeMap<'_>, render: &Func<'_>, editor: usize, map: Option<usize>) -> bool {
   const REACH: usize = 20;
   let steps = body(ix, render);
   let (Some(slot), Some(pane)) = (ix.isa.slot(), Pane::of(ix, &steps, editor)) else {
      return false;
   };
   let sites = (0..steps.len()).filter(|&at| pane.names_editor(&steps[at]));
   sites.into_iter().any(|at| {
      let holders = pane.reloaded(ix.isa, &steps[..at], &steps[at]);
      let editors = holders.iter().chain(&pane.homes);
      let editors = editors
         .map(|&reg| Term::Arg(reg).moved(pane.editor))
         .collect::<Vec<_>>();
      let (mut handle, mut asked, mut looked_up) = (None::<Term>, None, false);
      evaluate(ix, &steps[at..steps.len().min(at + REACH)], |now| {
         let Some(callee) = now.step.op.callee() else {
            return;
         };
         let before = handle.take();
         if let Some(handle) = &before {
            let id = [(0, 1), (4, 2)].map(|(field, position)| {
               let given = now.arg(position);
               given != Term::Unknown && given == now.read(handle, field, 4)
            });
            looked_up |= map == Some(callee) && id == [true; 2];
         }
         if before.is_some_and(|handle| now.arg(0) == handle) {
            asked = Some(callee);
         } else if editors.contains(&now.reg(pane.reg)) {
            handle = Some(now.reg(slot));
         }
      });
      let names_state = |func: Func<'_>| {
         let steps = body(ix, &func);
         let mut loaded = steps.iter().filter_map(|step| step.op.address());
         loaded.any(|(_, text)| ix.image.read(text, RICH.len()) == Some(RICH))
      };
      looked_up || asked.is_some_and(|asked| ix.func(asked).is_ok_and(names_state))
   })
}

pub fn locate(ix: &CodeMap<'_>) -> Found<FieldOfComposer> {
   let mention = mention(ix)?;
   let view = view_in_use(ix)?;
   let map = fields::entity_map(ix).ok().map(|(_, get)| get);
   let draws = |render: &Func<'_>| {
      window_to_render(ix, render.start, view) == Ok(3)
         && paints_editor(ix, render, mention.editor, map)
   };
   let bar = ix.func(composer::buttons_of_composer(ix)?)?;
   let field = if draws(&bar) {
      None
   } else {
      let fields = ix.literal(b"composer-field").filter(draws);
      Some(fields.one("drawing the message box")?.start)
   };
   let insert = match insert_by_borrow(ix, mention)? {
      Some(insert) => Insertion::Call(insert),
      None => Insertion::Update(insert_update(ix)?),
   };
   Ok(FieldOfComposer {
      editor: mention.editor,
      active: window_in_use(ix)?,
      insert,
      field,
   })
}

fn insert_by_borrow(ix: &CodeMap<'_>, mention: Mention) -> Found<Option<usize>> {
   const WRAPPER: usize = 192;
   let given = [0, 1, 2].map(|position| Term::given(ix.isa, position));
   let mut wrappers = Vec::new();
   for site in ix.func(mention.update)?.plain_call_places() {
      let Some(func) = ix.function(site).filter(|func| func.size() <= WRAPPER) else {
         continue;
      };
      let steps = body(ix, &func);
      let straight = steps.iter().take_while(|step| step.op != Op::Ret);
      let calls = straight.filter_map(|step| step.op.callee());
      if !calls.eq([mention.update]) {
         continue;
      }
      let lets_through = updates(ix, &func).into_iter().any(|update| {
         update.target == mention.update
            && inserts_string(ix, update.callback, mention.insert)
            && [update.editor, update.app, update.capture] == given
      });
      wrappers.extend(lets_through.then_some(func.start));
   }
   if wrappers.is_empty() {
      return Ok(None);
   }
   wrappers
      .into_iter()
      .alike("inserting into a message box that is in use")
      .map(Some)
}

fn inserts_string(ix: &CodeMap<'_>, callback: usize, insert: usize) -> bool {
   let string = Term::given(ix.isa, 0).word(0).word(0);
   let wanted = [Term::given(ix.isa, 1), string.word(8), string.word(16)];
   let mut inserts = Vec::new();
   evaluate(ix, &callback_body(ix, callback), |now| {
      if now.is_call_to(insert) {
         inserts.push([0, 1, 2].map(|position| now.arg(position)) == wanted);
      }
   });
   inserts == [true]
}

fn reports_done(ix: &CodeMap<'_>, callback: usize) -> bool {
   let done = Term::given(ix.isa, 0).word(16);
   let mut reports = false;
   evaluate(ix, &callback_body(ix, callback), |now| {
      let store = now.step.op.store();
      reports |= store.is_some_and(|(_, place)| {
         place == Place::byte(place.base, 0) && now.reg(place.base) == done
      });
   });
   reports
}

pub fn insert_update(ix: &CodeMap<'_>) -> Found<InsertUpdate> {
   let mention = mention(ix)?;
   let mut found = Vec::new();
   for name in ix.text(RICH) {
      for func in ix.funcs(ix.uses(name)).iter() {
         if !func.calls().contains(&mention.update) {
            continue;
         }
         let inserts = updates(ix, func).into_iter().filter(|held| {
            held.target == mention.update
               && inserts_string(ix, held.callback, mention.insert)
               && reports_done(ix, held.callback)
         });
         found.extend(inserts.map(|held| (held.callback, held.table, name)));
      }
   }
   let callbacks = found
      .iter()
      .filter_map(|&(callback, ..)| ix.func(callback).ok());
   callbacks
      .map(|callback| callback.calls())
      .alike("what runs after inserting into a message box in use")?;
   let (_, table, name) = found
      .into_iter()
      .min()
      .ok_or("nothing inserts into a message box that is in use")?;
   Ok(InsertUpdate {
      update: mention.update,
      table,
      name,
      name_size: RICH.len(),
   })
}
