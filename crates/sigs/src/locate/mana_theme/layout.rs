use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Op,
      Place,
      Step,
      compared as compared_with,
   },
   pick::Pick,
};

pub(super) struct Refs {
   pub theme:      usize,
   pub colors:     usize,
   pub pre_filter: usize,
}

struct Dropped<'ix> {
   func: Func<'ix>,
   body: Body,
   size: usize,
}

impl<'ix> Dropped<'ix> {
   fn new(ix: &'ix CodeMap<'_>, drop: usize, size: usize) -> Found<Self> {
      let func = ix.func(drop)?;
      let body = Body::given(ix, func.steps(), &[(ix.isa.takes(0)?, 0)]);
      Ok(Self { func, body, size })
   }

   fn field(&self, at: isize) -> Option<usize> {
      let field = usize::try_from(at).ok()?;
      (field < self.size && field.is_multiple_of(8)).then_some(field)
   }

   fn words(&self) -> impl Iterator<Item = (usize, usize)> {
      let steps = self.body.steps.iter().zip(self.body.from_given());
      steps.enumerate().filter_map(|(at, (step, base))| {
         let read = step.op.reads().filter(|read| read.size == 8)?;
         let field = self.field(read.disp).filter(|_| base == Some(0))?;
         Some((at, field))
      })
   }

   fn hands_on(&self, behind: usize) -> Option<(usize, usize)> {
      self.body.lines().find_map(|line| {
         let Op::Jump(next) = line.op() else {
            return None;
         };
         let handed = self.body.resolved(line.at, line.arg(0)).given()?;
         let field = self.field(handed).filter(|&field| field > behind)?;
         (!self.func.holds(next)).then_some((field, next))
      })
   }
}

pub(super) fn refs(ix: &CodeMap<'_>, drop: usize, size: usize) -> Found<Refs> {
   let whole = Dropped::new(ix, drop, size)?;
   let steps = &whole.body.steps;
   let counts = steps
      .iter()
      .position(|step| matches!(step.op, Op::Atomic { .. }));
   let first = whole.words().next();
   let first = first.filter(|&(at, _)| counts.is_none_or(|counts| at < counts));
   let (_, theme) = first.ok_or_else(|| format!("no theme is dropped by {drop:#x}"))?;
   let (colors, inner) = whole
      .hands_on(theme)
      .ok_or_else(|| format!("{drop:#x} hands on no colors"))?;
   let inner = Dropped::new(ix, inner, size - colors)?;
   let pre_filter = inner.words().find(|&(_, field)| field > 0);
   let (_, pre_filter) =
      pre_filter.ok_or_else(|| format!("{:?} drops no unfiltered colors", inner.func))?;
   Ok(Refs {
      theme,
      colors,
      pre_filter: colors + pre_filter,
   })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Compared {
   pub base_theme:       usize,
   pub arc_theme_colors: usize,
   pub arc_colors_data:  usize,
   pub gradient_tag:     usize,
   pub gradient_none:    u8,
}

pub(super) fn compared(
   ix: &CodeMap<'_>,
   global: &Func<'_>,
   size: usize,
) -> Found<(Compared, Vec<usize>)> {
   const LARGEST: usize = 1024;
   const SMALLEST: usize = 64;
   let callers = global.callers().filter(|caller| caller.size() <= LARGEST);
   let eqs = ix.funcs(callers.iter().flat_map(Func::calls));
   let eqs = eqs.filter(|func| (SMALLEST..=LARGEST).contains(&func.size()));
   let layouts = eqs.iter().filter_map(|func| {
      let steps = func.plain_steps();
      let calls = steps.iter().any(|step| step.op.callee().is_some());
      let layout = compares(ix, &steps, size).filter(|_| !calls)?;
      Some((layout, func.start))
   });
   let (layouts, eqs) = layouts.unzip::<_, _, Vec<_>, Vec<_>>();
   Ok((layouts.into_iter().agreed("ManaTheme::eq layout")?, eqs))
}

fn compares(ix: &CodeMap<'_>, steps: &[Step], size: usize) -> Option<Compared> {
   const HEAD: usize = 4;
   let [own, other] = [ix.isa.arg(0)?, ix.isa.arg(1)?];
   let own_byte = |place: Place| {
      let field = place.field().filter(|&field| field < size);
      field.filter(|_| place == Place::byte(own, place.disp))
   };
   let mut head = steps.iter().take(HEAD).filter_map(|step| step.op.load());
   let base_theme = head.find_map(|(_, from)| own_byte(from))?;
   let (arc_colors_data, arc_theme_colors) = arcs(steps)?;
   let (gradient_tag, gradient_none) = (0..steps.len()).find_map(|at| {
      let (place, value) = tested(steps, at)?;
      let tag = own_byte(place)?;
      let none = u8::try_from(value)
         .ok()
         .filter(|none| (1..16).contains(none))?;
      let twin = (Place::byte(other, place.disp), value);
      let mut near = (at + 1..steps.len()).take(NEAR);
      near
         .any(|at| tested(steps, at) == Some(twin))
         .then_some((tag, none))
   })?;
   Some(Compared {
      gradient_tag,
      gradient_none,
      base_theme,
      arc_colors_data,
      arc_theme_colors,
   })
}

const NEAR: usize = 5;

fn tested(steps: &[Step], at: usize) -> Option<(Place, u64)> {
   let op = steps[at].op;
   op.compares().or_else(|| {
      let (reg, from) = op.load()?;
      Some((from, compared_with(steps[at + 1..].iter().take(NEAR), reg)?))
   })
}

fn arcs(steps: &[Step]) -> Option<(usize, usize)> {
   const NEAR: usize = 4;
   const INLINE: u64 = 2;
   let inner = |steps: &[Step]| {
      let fields = steps.iter().filter_map(|step| step.op.offset()?.1.field());
      let mut inner = fields.filter(|at| (8..0x200).contains(at) && at.is_multiple_of(8));
      inner.next()
   };
   let mut behind = steps;
   while let [test, rest @ ..] = behind {
      behind = rest;
      if matches!(test.op, Op::Cmp { value: INLINE, .. })
         && let [branch, after @ ..] = rest
         && let Op::Fork(target) = branch.op
      {
         let falls = after.iter().take_while(|step| step.at < target).count();
         let (falls, jumps) = after.split_at(falls);
         let sides = inner(falls).zip(inner(&jumps[..jumps.len().min(NEAR)]));
         if let Some(sides) = sides.filter(|(falls, jumps)| falls != jumps) {
            return Some(sides);
         }
      }
   }
   None
}
