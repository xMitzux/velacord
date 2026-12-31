use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
      Native,
      Op,
      Place,
      Reg,
      flow,
   },
   locate::{
      check_entry_for_hook,
      scroll::{
         Listeners,
         PushToVec,
         grown_list,
         grows_elements,
      },
      terms::{
         Term,
         evaluate,
         evaluate_flat,
      },
   },
   pick::Pick,
};

pub const HOME: &[u8] = b"rail-home";
pub const FOLDER: &[u8] = b"rail-folder";
pub const LIST: &[u8] = b"rail-list";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct List {
   pub measure_anew: usize,
   pub borrow:       isize,
   pub field:        isize,
   pub render:       usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RailTips {
   pub shown: usize,
   pub moved: usize,
}

fn hooked(ix: &CodeMap<'_>, func: usize) -> Found<usize> {
   check_entry_for_hook(ix, func).map(|()| func)
}

pub(crate) fn loader(ix: &CodeMap<'_>, key: &[u8]) -> Found<usize> {
   let name = String::from_utf8_lossy(key);
   let users = ix.text_uses(key).map(|site| {
      let func = ix.function(site).map(|func| func.start);
      func.ok_or_else(|| format!("{site:#x} reads {name}, but no function is there"))
   });
   let users = users.collect::<Found<Vec<_>>>()?;
   users.into_iter().agreed(&format!("{name} loader"))
}

pub fn tips(ix: &CodeMap<'_>) -> Found<RailTips> {
   const EDGES: isize = 0x60;
   const REQUEST: u64 = 0x160;
   let layer = ix.source("tooltip_layer.rs");
   let asks = layer.iter().filter_map(|func| {
      let steps = func.steps();
      let touched = steps.iter().flat_map(|step| ix.touches(step));
      let touched = touched.map(|touch| touch.place).collect::<Vec<_>>();
      let edge = |flag: Place, edge: isize| {
         Place {
            disp: flag.disp - EDGES + edge * 4,
            size: 4,
            ..flag
         }
      };
      let mut flags = touched.iter().filter(|place| place.size == 1);
      let is_ask = flags.any(|&flag| {
         let edges = (0..4).all(|side| touched.contains(&edge(flag, side)));
         edges && touched.contains(&flag.next())
      });
      let whole = steps
         .iter()
         .any(|step| matches!(step.op, Op::Imm { value: REQUEST, .. }));
      is_ask.then_some((whole, func.start))
   });
   let asks = asks.collect::<Vec<_>>();
   let ask = |whole: bool, what: &str| {
      let asks = asks.iter().filter(|ask| ask.0 == whole);
      hooked(ix, asks.single(what)?.1)
   };
   Ok(RailTips {
      shown: ask(true, "the tooltip layer's show")?,
      moved: ask(false, "the tooltip layer's move")?,
   })
}

pub fn item(ix: &CodeMap<'_>) -> Found<usize> {
   let (home, folder) = (loader(ix, HOME)?, loader(ix, FOLDER)?);
   let draws_for_home = ix
      .func(folder)?
      .callers()
      .iter()
      .all(|func| func.start == home);
   if home != folder && !draws_for_home {
      return Err(format!(
         "two places draw the server list, Home at {home:#x} and folders at {folder:#x}"
      ));
   }
   if ix.func(home)?.callers().is_empty() {
      return Err(format!("nothing draws the server list entries {home:#x}"));
   }
   if !indexes_entries(ix, home)? {
      return Err(format!(
         "{home:#x} never looks an index up in the server list's entries"
      ));
   }
   hooked(ix, home)
}

fn indexes_entries(ix: &CodeMap<'_>, func: usize) -> Found<bool> {
   const HEAD: usize = 64;
   let this = Term::Arg(ix.isa.takes_after_slot(0)?);
   let index = Term::Arg(ix.isa.takes_after_slot(1)?);
   let mut head = ix.func(func)?.plain_steps();
   head.truncate(HEAD);
   let (mut words, mut lengths) = (Vec::new(), Vec::new());
   evaluate(ix, &head, |now| {
      let loads = now.step.op.loads().filter(|(_, place)| place.size == 8);
      words.extend(loads.filter_map(|(_, place)| {
         let past = now.reg(place.base).past(&this)?;
         Some(past + place.disp)
      }));
      if let Some((left, right)) = now.compared() {
         let limit = match (left == index, right == index) {
            (true, false) => right,
            (false, true) => left,
            _ => return,
         };
         lengths.extend(limit.field_of(&this, 8));
      }
   });
   Ok(lengths.iter().any(|length| words.contains(&(length - 8))))
}

pub fn drop_zone(ix: &CodeMap<'_>) -> Found<usize> {
   let drag = ix.source("rail/dnd.rs");
   let marks_alone = |mark: usize, zone: usize| {
      let users = ix.func(mark).map(|mark| mark.callers().starts());
      drag.starts_with(mark) && users.is_ok_and(|users| users == [zone])
   };
   let mut zones = drag.iter().map(|func| func.start).collect::<Vec<_>>();
   zones.retain(|&zone| {
      let Ok(func) = ix.func(zone) else {
         return false;
      };
      func.callers().len() >= 2 && func.calls().iter().any(|&mark| marks_alone(mark, zone))
   });
   if zones.len() > 1 {
      zones.retain(|&zone| keeps_floats(ix, zone));
   }
   hooked(ix, zones.into_iter().single("the server list's drop zone")?)
}

pub fn drops(ix: &CodeMap<'_>, render: usize) -> Found<Listeners> {
   const HEAD: usize = 64;
   const TYPE_AND_LISTENER: u64 = 32;
   let vec = ix.isa.takes(0)?;
   let typed = |push: usize| {
      let (list, grow) = grown_list(&ix.func(push).ok()?.head(HEAD), vec)?;
      grows_elements(ix, grow, vec, TYPE_AND_LISTENER).then_some((list, grow))
   };
   let render = ix.func(render)?;
   let lists = render.calls().into_iter().flat_map(|added| {
      let inner = ix.func(added).map(|func| func.calls()).unwrap_or_default();
      inner.into_iter().chain([added]).filter_map(typed)
   });
   let (list, grow) = lists.agreed("where the server list keeps what is dropped on it")?;
   Ok(Listeners {
      at:   usize::try_from(list).map_err(|err| err.to_string())?,
      push: PushToVec::Grow(grow),
   })
}

fn keeps_floats(ix: &CodeMap<'_>, zone: usize) -> bool {
   const HEAD: usize = 40;
   const POINT: [Reg; 2] = [0, 1];
   let head = ix
      .func(zone)
      .map_or_else(|_| Vec::new(), |func| func.head(HEAD));
   let stored = head.iter().flat_map(|step| {
      match step.op {
         Op::VecStore { value, size: 4, .. } => vec![value],
         Op::StoreWidePair {
            values, size: 4, ..
         } => values.to_vec(),
         _ => Vec::new(),
      }
   });
   let stored = stored.collect::<Vec<_>>();
   POINT.iter().all(|float| stored.contains(float))
}

pub fn list(ix: &CodeMap<'_>) -> Found<List> {
   let render = ix.func(loader(ix, LIST)?)?;
   render.callers().one("who draws the server list")?;
   let this = Term::Arg(ix.isa.takes_after_slot(0)?);
   let mut borrowed = Vec::new();
   evaluate_flat(ix, &render, |now| {
      let field = now.arg(0).past(&this).filter(|&field| field != 0);
      if let (Some(field), Some(method)) = (field, now.step.op.callee())
         && let Some(borrow) = Borrow::first_in(ix, ix.past_thunk(method))
      {
         borrowed.push((field, borrow.flag));
      }
   });
   let (field, borrow) = borrowed
      .into_iter()
      .agreed("the list inside the server list")?;
   let states = ix.source("virtual_list/state.rs");
   let remeasures = states.iter().map(|func| func.start).filter(|&func| {
      let borrows = Borrow::first_in(ix, func);
      borrows.is_some_and(|found| found.mutable && found.flag == borrow) && empties_map(ix, func)
   });
   Ok(List {
      render: hooked(ix, render.start)?,
      field,
      borrow,
      measure_anew: remeasures.single("measuring the server list once more")?,
   })
}

struct Borrow {
   flag:    isize,
   mutable: bool,
}

impl Borrow {
   fn first_in(ix: &CodeMap<'_>, func: usize) -> Option<Self> {
      const HEAD: usize = 24;
      const MOST_SHARED: u64 = isize::MAX.cast_unsigned() as u64;
      const TAKEN: u64 = u64::MAX;
      let cell = Term::given(ix.isa, 0).word(0);
      let head = ix.func(func).ok()?.head(HEAD);
      let (mut unborrowed, mut found) = (None, None::<Self>);
      evaluate(ix, &head, |now| {
         if found.is_some() {
            return;
         }
         if let Native::Arm64(Insn::Cbz { rt, .. }) = now.step.native {
            unborrowed = now.reg(rt).field_of(&cell, 8).or(unborrowed);
         }
         if let Some((left, right)) = now.compared() {
            let limits = [(&left, right.number()), (&right, left.number())];
            for (count, limit) in limits {
               match (count.field_of(&cell, 8), limit) {
                  (Some(flag), Some(MOST_SHARED)) => {
                     found = Some(Self {
                        flag,
                        mutable: false,
                     });
                  },
                  (Some(flag), Some(0)) => unborrowed = Some(flag),
                  _ => {},
               }
            }
         }
         if let Some((value, place)) = now.step.op.store()
            && place.size == 8
            && unborrowed == Some(place.disp)
            && now.reg(place.base) == cell
            && now.value(value).number() == Some(TAKEN)
         {
            found = Some(Self {
               flag:    place.disp,
               mutable: true,
            });
         }
      });
      found
   }
}

fn empties_map(ix: &CodeMap<'_>, func: usize) -> bool {
   const EMPTY: Term = Term::Number(0xFF);
   let group = if ix.isa == Isa::Aarch64 { 8 } else { 16 };
   let state = Term::given(ix.isa, 0).word(0);
   let Ok(func) = ix.func(func) else {
      return false;
   };
   let mut empties = false;
   evaluate(ix, &func.steps(), |now| {
      let leaves = flow::calls(now.step) || now.step.op.goes_to().is_some();
      if !leaves || now.arg(1) != EMPTY {
         return;
      }
      let control = now.arg(0).field_of(&state, 8);
      let mask = control.map(|control| state.word(control + 8));
      empties |= mask.is_some_and(|mask| now.arg(2) == mask.moved(group + 1));
   });
   empties
}
