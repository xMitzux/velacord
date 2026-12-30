use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
   },
   pick::Pick,
};

const NAME_LEAF: &[u8] = b"voice-user-name-leaf";
const RUNS_UNCOVERED: &[u8] = b"`TextRun`s do not cover the entire to be shaped text";
const CHANNEL_LEAF: &[u8] = b"vu-name-leaf-";
const SLOT_RANGE: std::ops::Range<isize> = 0x100..0x4000;
const HOVER_REACH: usize = 48;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct NameInVoice {
   pub row:            usize,
   pub color_for_name: usize,
   pub text_color:     usize,
   pub shape:          Option<usize>,
   pub line:           Option<usize>,
   pub model:          Option<(usize, usize)>,
   pub channel:        Option<(usize, [usize; 2])>,
   pub name:           Option<(usize, usize, usize)>,
   pub styled:         Option<usize>,
}

const LAYOUT_SLOT: usize = 3;
const RENDER_SLOT: usize = 4;
const CALLS_AFTER: usize = 8;

fn render_sharing_props(ix: &CodeMap<'_>, table: usize) -> Option<usize> {
   let method = |slot: usize| {
      ix.func(ix.image.one_word_from(table + slot * size_of::<usize>())?)
         .ok()
   };
   let render = method(RENDER_SLOT)?;
   let props = render.calls().first().copied()?;
   (method(LAYOUT_SLOT)?.calls().first() == Some(&props)).then_some(render.start)
}

fn styled_name(ix: &CodeMap<'_>, name: usize) -> Option<usize> {
   let name = ix.func(name).ok()?;
   let mut renders = std::collections::BTreeSet::new();
   for builder in name.calls() {
      let Ok(builder) = ix.func(builder) else {
         continue;
      };
      renders.extend(
         builder
            .loads()
            .filter_map(|table| render_sharing_props(ix, table)),
      );
   }
   match renders.len() {
      1 => renders.first().copied(),
      _ => None,
   }
}

fn name_model(ix: &CodeMap<'_>, row: &Func<'_>, site: usize) -> Option<(usize, usize)> {
   let builders = row
      .calls_near()
      .into_iter()
      .filter(|&(at, _)| at > site)
      .take(CALLS_AFTER);
   for (_, builder) in builders {
      let Ok(builder) = ix.func(builder) else {
         continue;
      };
      for table in builder.loads() {
         let Some(layout) = ix
            .image
            .one_word_from(table + LAYOUT_SLOT * size_of::<usize>())
         else {
            continue;
         };
         let Some(render) = ix
            .image
            .one_word_from(table + RENDER_SLOT * size_of::<usize>())
         else {
            continue;
         };
         let (Ok(layout), Ok(render)) = (ix.func(layout), ix.func(render)) else {
            continue;
         };
         let Some(&leaf) = layout.calls().first() else {
            continue;
         };
         let calls = render.calls();
         if calls.first() != Some(&leaf) {
            continue;
         }
         if let Some(model) = style_model(ix, &calls) {
            return Some((render.start, model));
         }
         let inner = calls
            .iter()
            .filter_map(|&call| ix.func(call).ok())
            .filter_map(|body| style_model(ix, &body.calls()))
            .collect::<std::collections::BTreeSet<_>>();
         if inner.len() == 1 {
            return inner.first().map(|&model| (render.start, model));
         }
      }
   }
   None
}

fn calls_returning(func: &Func<'_>) -> Vec<usize> {
   let steps = func.steps();
   let mut returns = steps.iter().filter(|step| step.op == Op::Ret);
   let end = returns.next().map_or(func.end, |ret| ret.at);
   let mut calls = func.calls_near();
   calls.retain(|&(at, _)| at < end);
   calls.into_iter().map(|(_, callee)| callee).collect()
}

fn style_model(ix: &CodeMap<'_>, calls: &[usize]) -> Option<usize> {
   calls.windows(3).find_map(|window| {
      let &[before, _, model] = window else {
         return None;
      };
      let model = ix.func(model).ok()?;
      let inner = calls_returning(&model);
      (inner.len() == 4 && inner.first() == Some(&before)).then_some(model.start)
   })
}

fn shape_text(ix: &CodeMap<'_>) -> Option<usize> {
   let line = ix.literal(RUNS_UNCOVERED).one("shaped line").ok()?;
   let shape = line.callers().one("shape text").ok()?;
   (shape
      .calls()
      .iter()
      .filter(|&&call| call == line.start)
      .count()
      >= 2)
      .then_some(shape.start)
}

fn shape_line(ix: &CodeMap<'_>, near: usize) -> Option<usize> {
   let line = ix.literal(RUNS_UNCOVERED).one("shaped line").ok()?;
   let mut found = Vec::new();
   let mut seen = std::collections::HashSet::new();
   for font in line.calls().into_iter().filter(|font| seen.insert(*font)) {
      let Ok(font) = ix.func(font) else {
         continue;
      };
      for runs in font.callers() {
         let layouts = runs.callers();
         if runs.start == line.start
            || layouts.iter().count() != 2
            || !layouts
               .iter()
               .all(|layout| layout.calls().first() == Some(&runs.start))
         {
            continue;
         }
         for layout in layouts {
            let Ok(shape) = layout.callers().one("shape line") else {
               continue;
            };
            if shape.calls().contains(&layout.start) && !found.contains(&shape.start) {
               found.push(shape.start);
            }
         }
      }
   }
   found.into_iter().min_by_key(|shape| shape.abs_diff(near))
}

fn channel_row(ix: &CodeMap<'_>) -> Option<(usize, [usize; 2])> {
   let rows = ix.literal(CHANNEL_LEAF);
   let row = rows.one("row of someone in a call").ok()?;
   let mut slots = row
      .steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Offset { reg, base, disp } if reg == base && SLOT_RANGE.contains(&disp) => {
               usize::try_from(disp).ok()
            },
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut slots);
   match slots[..] {
      [first, second] => Some((row.start, [first, second])),
      _ => None,
   }
}

fn slot_for_hover(name: &Func<'_>) -> Option<usize> {
   let mut slots = name
      .head(HOVER_REACH)
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Load { disp, size: 4, .. } if SLOT_RANGE.contains(&disp) => {
               usize::try_from(disp).ok()
            },
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut slots);
   match slots[..] {
      [slot] => Some(slot),
      _ => None,
   }
}

fn leaf_user(row: &Func<'_>, site: usize) -> Option<usize> {
   let steps = row.steps();
   let before = steps
      .iter()
      .take_while(|step| step.at < site)
      .collect::<Vec<_>>();
   let last = before.last()?;
   match last.op {
      Op::Load { disp, size: 8, .. } => usize::try_from(disp).ok(),
      _ => None,
   }
}

pub fn name_in_voice(ix: &CodeMap<'_>) -> Found<NameInVoice> {
   let channel = channel_row(ix);
   let mut names = Vec::new();
   let shape = shape_text(ix);
   let line = shape.and_then(|shape| shape_line(ix, shape));
   let mut found = Vec::new();
   let called_before = |row: &Func<'_>, site: usize| {
      let mut before = row.calls_near();
      before.retain(|&(at, _)| at < site);
      ix.func(before.last()?.1).ok()
   };
   for site in ix.text_uses(NAME_LEAF) {
      let row = ix.function(site);
      let Some((row, color_for_name)) = row.and_then(|row| Some((row, called_before(&row, site)?)))
      else {
         continue;
      };
      match color_for_name.calls()[..] {
         [text_color, again, other] if text_color == again && other != again => {
            found.push(NameInVoice {
               row: row.start,
               color_for_name: color_for_name.start,
               text_color,
               shape,
               line,
               model: name_model(ix, &row, site),
               channel,
               name: None,
               styled: None,
            });
         },
         _ => {
            let spots = leaf_user(&row, site).zip(slot_for_hover(&row));
            names.extend(spots.map(|(user, hover)| (row.start, user, hover)));
         },
      }
   }
   let name = names.into_iter().settled().into_iter().lone();
   let styled = name.and_then(|(name, _, _)| styled_name(ix, name));
   crate::only(found, "color of a name in a call").map(|found| {
      NameInVoice {
         name,
         styled,
         ..found
      }
   })
}
