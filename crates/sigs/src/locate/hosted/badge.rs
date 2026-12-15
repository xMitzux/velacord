use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Regs,
         Val,
      },
   },
   locate::{
      clears,
      hosted::inlined,
      regs_of,
   },
};

const NAMES: [&[u8]; 2] =
   [b"leyline::badge::native::TextBadge", b"mana_html::badge::native::TextBadge"];
const DEPTH: usize = 2;
const LEAF_STEPS: usize = 24;
const SHARED_STRING: isize = 24;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct TextBadge {
   pub new:        usize,
   pub into_any:   usize,
   pub size:       usize,
   pub text:       usize,
   pub background: usize,
   pub text_color: usize,
   pub corners:    usize,
   pub no_corners: u8,
}

#[derive(Clone, Copy, Debug)]
struct Field {
   offset: isize,
   size:   u8,
   value:  Option<u64>,
   copied: Option<isize>,
}

pub fn text_badge(ix: &Index<'_>) -> Found<Option<TextBadge>> {
   let into_any = into_any(ix)?;
   let pages = ix.func(into_any)?.flat_callers();
   let mut news = Vec::new();
   let mut fills = Vec::new();
   for page in pages.iter() {
      let steps = page.flat_steps();
      let regs = regs_of(ix, &steps);
      let Some(end) = steps.iter().position(|step| step.op == Op::Call(into_any)) else {
         continue;
      };
      let mut found = Vec::new();
      let mut callees = steps[..end]
         .iter()
         .filter_map(|step| if let Op::Call(callee) = step.op { Some(callee) } else { None })
         .collect::<Vec<_>>();
      for _ in 0..DEPTH {
         let mut next = Vec::new();
         for callee in callees {
            match layout(ix, callee) {
               Some(layout) => found.push((callee, layout)),
               None => {
                  if let Ok(func) = ix.func(callee) {
                     next.extend(func.calls());
                  }
               },
            }
         }
         callees = next;
      }
      news.extend(found);
      fills.push((steps, regs, end));
   }
   news.sort_unstable_by_key(|(new, _)| *new);
   news.dedup_by_key(|(new, _)| *new);
   let [(new, layout)] = news[..] else {
      if news.is_empty()
         && fills
            .iter()
            .any(|(steps, regs, end)| cleared(ix, steps, regs, *end))
      {
         return Ok(None);
      }
      return Err(format!("{} TextBadge::new candidates", news.len()));
   };
   let badge = ix.isa.slot_arg(0).ok_or("no badge argument register")?;
   let mut background = fills
      .iter()
      .filter_map(|(steps, regs, end)| filled(ix, steps, regs, *end, badge, layout.colors))
      .collect::<Vec<_>>();
   if background.is_empty() {
      background = pages
         .iter()
         .flat_map(|adder| filled_through(ix, adder, into_any, layout.colors))
         .collect();
   }
   let background = crate::only(background, "TextBadge background")?;
   let text_color = layout
      .colors
      .into_iter()
      .find(|&color| color != background)
      .ok_or("TextBadge colors overlap")?;
   Ok(Some(TextBadge {
      new,
      into_any,
      size: layout.size,
      text: layout.text,
      background,
      text_color,
      corners: layout.corners,
      no_corners: layout.no_corners,
   }))
}

fn into_any(ix: &Index<'_>) -> Found<usize> {
   let found = NAMES
      .into_iter()
      .flat_map(|name| ix.text(name))
      .flat_map(|hit| {
         ix.loaders(hit..hit + 1)
            .iter()
            .filter(|func| inlined(ix, func, hit))
            .map(|func| func.start)
            .collect::<Vec<_>>()
      })
      .collect::<Vec<_>>();
   crate::only(found, "TextBadge::into_any_element")
}

#[derive(Clone, Copy, Debug)]
struct Layout {
   size:       usize,
   text:       usize,
   colors:     [usize; 2],
   corners:    usize,
   no_corners: u8,
}

fn layout(ix: &Index<'_>, addr: usize) -> Option<Layout> {
   let steps = ix.func(addr).ok()?.flat_steps();
   if steps.len() > LEAF_STEPS
      || steps.iter().any(flow::calls)
      || !steps.iter().any(|step| step.op == Op::Ret)
   {
      return None;
   }
   let fields = fields(ix, &steps)?;
   let offset = |field: &Field| usize::try_from(field.offset).ok();
   let colors = fields
      .iter()
      .filter(|field| field.size == 4 && field.value == Some(0))
      .map(offset)
      .collect::<Option<Vec<_>>>()?;
   let [first, second] = colors[..] else {
      return None;
   };
   let [corners] = fields.iter().filter(|field| field.size == 1).collect::<Vec<_>>()[..] else {
      return None;
   };
   let mut texts = fields
      .iter()
      .filter_map(|field| Some(field.offset - field.copied?))
      .collect::<Vec<_>>();
   texts.dedup();
   let [text] = texts[..] else {
      return None;
   };
   let copied = fields
      .iter()
      .filter(|field| field.copied.is_some())
      .map(|field| field.copied.unwrap_or(0) + isize::from(field.size))
      .max()?;
   if copied > SHARED_STRING {
      return None;
   }
   let end = fields
      .iter()
      .filter_map(|field| Some(offset(field)? + usize::from(field.size)))
      .max()?;
   Some(Layout {
      size: end.next_multiple_of(8),
      text: usize::try_from(text).ok()?,
      colors: [first.min(second), first.max(second)],
      corners: offset(corners)?,
      no_corners: u8::try_from(corners.value?).ok()?,
   })
}

fn fields(ix: &Index<'_>, steps: &[Step]) -> Option<Vec<Field>> {
   let slot = ix.isa.slot()?;
   let arg = ix.isa.slot_arg(0)?;
   let regs = regs_of(ix, steps);
   let mut bases = 1u32 << slot;
   let mut loaded: [Option<isize>; 32] = [None; 32];
   let mut fields = Vec::new();
   for (step, regs) in steps.iter().zip(&regs) {
      let held = |reg: Reg| bases & 1 << reg != 0;
      if let Some((base, offset, size)) = clears(ix, step)
         && held(base)
      {
         fields.push(Field {
            offset,
            size,
            value: Some(0),
            copied: None,
         });
      }
      match step.op {
         Op::Store {
            value,
            base,
            offset,
            size,
         } if held(base) => {
            let copied = match value {
               Value::Reg(reg) => loaded[usize::from(reg)],
               Value::Imm(_) => None,
            };
            fields.push(Field {
               offset,
               size,
               value: constant(ix, value, regs),
               copied,
            });
         },
         Op::Move { dst, src } if held(src) => bases |= 1 << dst,
         _ => {},
      }
      for (reg, from) in loaded.iter_mut().enumerate() {
         if step.writes & 1 << reg != 0 {
            *from = None;
         }
      }
      if let Op::Load {
         reg,
         base,
         offset,
         ..
      } = step.op
         && base == arg
      {
         loaded[usize::from(reg)] = Some(offset);
      }
   }
   Some(fields)
}

fn constant(ix: &Index<'_>, value: Value, regs: &Regs) -> Option<u64> {
   match value {
      Value::Reg(reg) if ix.isa.zero() == Some(reg) => Some(0),
      value => flow::imm_of(value, regs),
   }
}

fn cleared(ix: &Index<'_>, steps: &[Step], regs: &[Regs], end: usize) -> bool {
   let Some(arg) = ix.isa.slot_arg(0) else {
      return false;
   };
   let Val::Stack(badge) = regs[end][usize::from(arg)] else {
      return false;
   };
   let from = steps[..end]
      .iter()
      .rposition(flow::calls)
      .map_or(0, |at| at + 1);
   let tags = steps[from..end]
      .iter()
      .zip(&regs[from..end])
      .filter(|(step, regs)| {
         matches!(step.op, Op::Store { value, base, offset, size: 4 }
            if constant(ix, value, regs) == Some(0)
               && matches!(regs[usize::from(base)], Val::Stack(at) if at + offset >= badge))
      })
      .count();
   tags >= 2
}

fn filled_through(
   ix: &Index<'_>,
   adder: &Func<'_>,
   into_any: usize,
   colors: [usize; 2],
) -> Vec<usize> {
   let (Some(badge), Some(child)) = (ix.isa.slot_arg(0), ix.isa.slot_arg(1)) else {
      return Vec::new();
   };
   let mut forwards = false;
   flow::follow(ix.isa, &adder.flat_steps(), child, |step, holds| {
      forwards |= step.op == Op::Call(into_any) && holds(badge);
   });
   if !forwards {
      return Vec::new();
   }
   adder
      .flat_callers()
      .iter()
      .filter_map(|page| {
         let steps = page.flat_steps();
         let end = steps
            .iter()
            .position(|step| step.op == Op::Call(adder.start))?;
         filled(ix, &steps, &regs_of(ix, &steps), end, child, colors)
      })
      .collect()
}

fn filled(
   ix: &Index<'_>,
   steps: &[Step],
   regs: &[Regs],
   end: usize,
   badge: Reg,
   colors: [usize; 2],
) -> Option<usize> {
   let Val::Stack(badge) = regs[end][usize::from(badge)] else {
      return None;
   };
   let from = steps[..end].iter().rposition(flow::calls).map_or(0, |at| at + 1);
   let mut some = Vec::new();
   for (step, regs) in steps[from..end].iter().zip(&regs[from..end]) {
      let stores = match step.op {
         Op::Store {
            value,
            base,
            offset,
            size,
         } => vec![(value, base, offset, size)],
         Op::StorePair {
            values,
            base,
            offset,
            size,
         } => {
            values
               .into_iter()
               .zip([0, isize::from(size)])
               .map(|(reg, at)| (Value::Reg(reg), base, offset + at, size))
               .collect()
         },
         _ => continue,
      };
      for (value, base, offset, size) in stores {
         let Val::Stack(at) = regs[usize::from(base)] else {
            continue;
         };
         let start = at + offset - badge;
         for color in colors {
            let tag = isize::try_from(color).ok()?;
            if start >= tag + 4 || start + isize::from(size) <= tag {
               continue;
            }
            if start != tag || size != 4 {
               return None;
            }
            match constant(ix, value, regs) {
               Some(0) => {},
               Some(1) => some.push(color),
               _ => return None,
            }
         }
      }
   }
   let [field] = some[..] else {
      return None;
   };
   Some(field)
}
