use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Native,
      Op,
      Place,
      Reg,
      RegSet,
      Step,
      Value,
   },
   locate::{
      fields,
      hosted::{
         Built,
         Page,
      },
      parts::Element,
   },
   pick::Pick,
};

pub const MARK_EDGE: usize = 32;
pub const VALUE_OF_MARK: usize = 24;
pub const LABEL_OF_MARK: usize = 0;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Slider {
   pub element:   Element,
   pub state:     SliderParts,
   pub marks:     usize,
   pub percent:   usize,
   pub no_bubble: usize,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct SliderParts {
   pub make:   usize,
   pub places: ShapeOfState,
}

#[derive(
   Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct ShapeOfState {
   pub kind:  usize,
   pub value: usize,
   pub least: usize,
   pub most:  usize,
   pub step:  usize,
}

pub fn slider(ix: &CodeMap<'_>) -> Found<Option<Slider>> {
   const ANCHORS: [&str; 3] = ["menu-saturation", "image-crop-zoom", "checkpoint-volume"];
   let (mut misses, mut inlined, mut news) = (Vec::new(), false, Vec::new());
   for anchor in ANCHORS {
      match made_on(ix, anchor.as_bytes()) {
         Ok(None) => inlined = true,
         Ok(Some(found)) => news.extend(found),
         Err(err) => misses.push(format!("{anchor}: {err}")),
      }
   }
   if news.is_empty() {
      return if inlined {
         Ok(None)
      } else {
         Err(misses.join("; "))
      };
   }
   let (finish, bytes) = fields::into_any(ix, "slider::Slider")?;
   let mut built = Vec::new();
   for new in news.into_iter().settled() {
      match Filled::by(ix, new, bytes) {
         Ok(filled) => built.push((new, filled)),
         Err(err) => misses.push(format!("{new:#x}: {err}")),
      }
   }
   if built.is_empty() {
      return Err(misses.join("; "));
   }
   let (make, filled) = built.into_iter().single("Slider::new")?;
   Ok(Some(Slider {
      element:   Element {
         make,
         finish,
         bytes,
      },
      state:     makes_state(ix)?,
      marks:     filled.marks,
      percent:   filled.percent,
      no_bubble: filled.no_bubble,
   }))
}

fn made_on(ix: &CodeMap<'_>, anchor: &[u8]) -> Found<Option<Vec<usize>>> {
   let texts = ix.text(anchor);
   let (mut news, mut inlined) = (Vec::new(), false);
   for (text, func) in texts.iter().flat_map(|&text| {
      let users = ix.funcs(ix.uses(text)).into_iter();
      users.map(move |func| (text, func))
   }) {
      match Page::loading(func, text, anchor.len()) {
         Ok(None) => inlined = true,
         Ok(Some(page)) => {
            news.extend(page.builder("a Slider").map(|at| page.calls[at].callee));
         },
         Err(_) => {},
      }
   }
   match news.is_empty() {
      false => Ok(Some(news)),
      true if inlined => Ok(None),
      true if texts.is_empty() => Err("there's no text any more".to_owned()),
      true => Err("no page makes a Slider".to_owned()),
   }
}

struct Filled {
   marks:     usize,
   percent:   usize,
   no_bubble: usize,
}

impl Filled {
   fn by(ix: &CodeMap<'_>, new: usize, size: usize) -> Found<Self> {
      const ALIGN_OF_MARK: u64 = 8;
      const FLAGS: usize = 7;
      let built = Built::by(ix, new)?;
      let filled = built.extent(8)?;
      if filled > size {
         return Err(format!(
            "only {filled:#x} of {size:#x} bytes are filled by Slider::new"
         ));
      }
      let marks = built.vec_without_items(ALIGN_OF_MARK);
      let marks = marks.or_else(|_| built.dangling_vec(ALIGN_OF_MARK).single("Vec of a Slider"))?;
      let percent = built.with(1, 1).single("true flag of a Slider")?;
      let no_bubble = percent
         .checked_sub(FLAGS)
         .ok_or("a Slider opens with its flags")?;
      let zeroes = [1, 2, 4].map(|size| built.with(size, 0).map(move |at| at..at + size));
      let mut zeroes = zeroes.into_iter().flatten().collect::<Vec<_>>();
      let steps = ix.func(new)?.steps();
      let cleared = steps.iter().filter_map(|step| ix.cleared(step));
      let cleared = cleared.filter(|place| place.base != ix.isa.sp() && place.size <= 4);
      zeroes.extend(cleared.filter_map(|place| {
         let at = place.field()?;
         Some(at..at + usize::from(place.size))
      }));
      let mut flags = no_bubble..percent;
      if !flags.all(|at| zeroes.iter().any(|zeroes| zeroes.contains(&at))) {
         return Err(format!(
            "the flags ahead of {percent:#x} aren't cleared in Slider::new"
         ));
      }
      Ok(Self {
         marks,
         percent,
         no_bubble,
      })
   }
}

fn makes_state(ix: &CodeMap<'_>) -> Found<SliderParts> {
   const REACH: usize = 48;
   let texts = ix.text(b"::SliderState").into_iter();
   let holders = texts.flat_map(|text| ix.plain_loaders(text.saturating_sub(REACH)..text + 1));
   let holders = ix.funcs(holders.map(|func| func.start).collect::<Vec<_>>());
   let news = holders.iter().flat_map(Func::calls).settled();
   let news = news.into_iter().filter_map(|new| ix.func(new).ok());
   let found = news.filter_map(|new| Some((new.size(), new.start, creates_state(ix, &new)?)));
   let found = found.settled();
   let &(_, make, places) = found.first().ok_or("nothing makes a SliderState::new")?;
   let agree = found
      .iter()
      .all(|(.., other)| (other.least, other.step) == (places.least, places.step));
   if agree {
      return Ok(SliderParts { make, places });
   }
   Err("SliderState::new is laid out in more than one way".to_owned())
}

fn creates_state(ix: &CodeMap<'_>, new: &Func<'_>) -> Option<ShapeOfState> {
   const MOST: usize = 0x400;
   const HEAD: usize = 24;
   let [app, value, unused] = [
      ix.isa.slot_arg(0)?,
      ix.isa.slot_arg(1)?,
      ix.isa.slot_arg(2)?,
   ];
   if new.size() > MOST {
      return None;
   }
   let steps = new.plain_steps();
   let fits = fields::bumps(ix, &steps[..steps.len().min(HEAD)], app)
      && reads_once(ix, &steps, value)
      && ignores(ix, &steps, unused);
   let mut callees = new.calls().into_iter().filter(|_| fits);
   callees.find_map(|callee| shape_of_state(ix, callee))
}

fn ignores(ix: &CodeMap<'_>, steps: &[Step], reg: Reg) -> bool {
   let held = RegSet::along(ix.isa, steps, reg);
   steps.iter().zip(held).all(|(step, held)| {
      let named = match step.op {
         Op::Store {
            value: Value::Reg(value),
            base,
            ..
         } => [Some(base), Some(value)],
         Op::Load { base, .. } | Op::Offset { base, .. } | Op::Store { base, .. } => {
            [Some(base), None]
         },
         Op::Move { src, .. } => [Some(src), None],
         _ => [None, None],
      };
      let floats = floats(ix, step).into_iter().map(|place| place.base);
      let mut used = named.into_iter().flatten().chain(floats);
      !used.any(|reg| held.has(reg))
   })
}

fn reads_once(ix: &CodeMap<'_>, steps: &[Step], value: Reg) -> bool {
   let mut held = RegSet::of(value);
   let mut reads = Vec::new();
   for step in steps {
      let load = step.op.load().map(|(_, place)| place);
      let store = step.op.store().map(|(_, place)| place);
      let used = floats(ix, step).into_iter().chain(load).chain(store);
      reads.extend(
         used
            .filter(|place| held.has(place.base))
            .map(|place| place.disp),
      );
      held.pass(ix.isa, step);
   }
   reads == [0]
}

fn floats(ix: &CodeMap<'_>, step: &Step) -> Vec<Place> {
   use iced_x86::{
      Mnemonic,
      OpKind,
      Register,
   };
   const FLOAT: u8 = 4;
   match (step.op, step.native) {
      (
         Op::VecLoad {
            base,
            disp,
            size: FLOAT,
            ..
         }
         | Op::VecStore {
            base,
            disp,
            size: FLOAT,
            ..
         },
         _,
      ) => {
         vec![Place {
            base,
            disp,
            size: FLOAT,
         }]
      },
      (
         Op::LoadWidePair {
            base,
            disp,
            size: FLOAT,
            ..
         }
         | Op::StoreWidePair {
            base,
            disp,
            size: FLOAT,
            ..
         },
         _,
      ) => {
         let first = Place {
            base,
            disp,
            size: FLOAT,
         };
         vec![first, first.next()]
      },
      (_, Native::X86(mnemonic)) if mnemonic != Mnemonic::Lea => {
         let place = || {
            let insn = ix.x86(step)?;
            let base = insn.memory_base().full_register();
            let touches = (0..insn.op_count()).any(|at| insn.op_kind(at) == OpKind::Memory);
            let direct = insn.memory_index() == Register::None && base.is_gpr64();
            (touches && direct && insn.memory_size().size() == 4).then_some(Place {
               base: Reg::try_from(base.number()).ok()?,
               disp: isize::try_from(insn.memory_displacement64().cast_signed()).ok()?,
               size: FLOAT,
            })
         };
         place().into_iter().collect()
      },
      _ => Vec::new(),
   }
}

fn shape_of_state(ix: &CodeMap<'_>, func: usize) -> Option<ShapeOfState> {
   const ONE: u64 = 1.0_f32.to_bits() as u64;
   let built = Built::by(ix, func).ok()?;
   let slot = ix.isa.slot()?;
   let steps = ix.func(func).ok()?.steps();
   let floats = steps.iter().flat_map(|step| floats(ix, step));
   let floats = floats
      .filter(|place| place.base == slot)
      .filter_map(Place::field);
   let floats = floats.collect::<Vec<_>>();
   let word = |at: usize| floats.contains(&at) || built.sets(at, 4);
   let step = built.with(4, ONE).lone()?;
   let (min, max) = (step.checked_sub(8)?, step.checked_sub(4)?);
   let tags = built
      .with(4, 0)
      .filter(|tag| tag + 12 <= min && word(tag + 4));
   let tag = tags.min().filter(|_| word(min) && word(max))?;
   Some(ShapeOfState {
      kind: tag,
      value: tag + 4,
      least: min,
      most: max,
      step,
   })
}
