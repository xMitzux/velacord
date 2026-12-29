use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
   },
};

const NAME_LEAF: &[u8] = b"voice-user-name-leaf";
const RUNS_UNCOVERED: &[u8] = b"`TextRun`s do not cover the entire to be shaped text";
const CHANNEL_LEAF: &[u8] = b"vu-name-leaf-";
const SLOT_RANGE: std::ops::Range<isize> = 0x100..0x4000;
const HOVER_REACH: usize = 48;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct VoiceName {
   pub row:        usize,
   pub name_color: usize,
   pub text_color: usize,
   pub shape:      Option<usize>,
   pub line:       Option<usize>,
   pub model:      Option<(usize, usize)>,
   pub channel:    Option<(usize, [usize; 2])>,
   pub name:       Option<(usize, usize, usize)>,
   pub styled:     Option<usize>,
}

const LAYOUT_SLOT: usize = 3;
const RENDER_SLOT: usize = 4;
const CALLS_AFTER: usize = 8;

fn render_sharing_props(ix: &CodeMap<'_>, table: usize) -> Option<usize> {
   let method = |slot: usize| {
      ix.func(ix.image.read_usize(table + slot * size_of::<usize>())?)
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
            .into_iter()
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
      .calls_at()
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
            .read_usize(table + LAYOUT_SLOT * size_of::<usize>())
         else {
            continue;
         };
         let Some(render) = ix
            .image
            .read_usize(table + RENDER_SLOT * size_of::<usize>())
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
   let returned = func
      .steps()
      .iter()
      .find(|step| step.op == Op::Ret)
      .map_or(func.end, |step| step.at);
   func
      .calls_at()
      .into_iter()
      .filter(|&(at, _)| at < returned)
      .map(|(_, callee)| callee)
      .collect()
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
   let row = rows.one("voice channel row").ok()?;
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

fn hover_slot(name: &Func<'_>) -> Option<usize> {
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

pub fn voice_name(ix: &CodeMap<'_>) -> Found<VoiceName> {
   let channel = channel_row(ix);
   let mut names = Vec::new();
   let shape = shape_text(ix);
   let line = shape.and_then(|shape| shape_line(ix, shape));
   let mut found = Vec::new();
   for hit in ix.text(NAME_LEAF) {
      for (site, _) in ix.loads_of(hit..hit + 1) {
         let Some(row) = ix.function(site) else {
            continue;
         };
         let Some((_, callee)) = row
            .calls_at()
            .into_iter()
            .filter(|&(at, _)| at < site)
            .last()
         else {
            continue;
         };
         let Ok(name_color) = ix.func(callee) else {
            continue;
         };
         let calls = name_color.calls();
         if !(calls.len() == 3 && calls[0] == calls[1] && calls[2] != calls[0]) {
            if let (Some(user), Some(hover)) = (leaf_user(&row, site), hover_slot(&row)) {
               names.push((row.start, user, hover));
            }
            continue;
         }
         {
            found.push(VoiceName {
               row: row.start,
               name_color: name_color.start,
               text_color: calls[0],
               shape,
               line,
               model: name_model(ix, &row, site),
               channel,
               name: None,
               styled: None,
            });
         }
      }
   }
   crate::distinct(&mut names);
   let name = match names[..] {
      [name] => Some(name),
      _ => None,
   };
   let styled = name.and_then(|(name, _, _)| styled_name(ix, name));
   crate::only(found, "voice user name color").map(|found| {
      VoiceName {
         name,
         styled,
         ..found
      }
   })
}
