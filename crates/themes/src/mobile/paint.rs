use std::collections::{
   BTreeMap,
   BTreeSet,
};

use super::{
   Base,
   Rgba,
   SlotMap,
   from_rgba,
   to_rgba,
};
use crate::{
   color::Color,
   spec::{
      LOWEST_BACKGROUND,
      ThemeSpec,
   },
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Coverage {
   pub written:   usize,
   pub unmatched: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Painted {
   pub tables:   [Vec<Rgba>; 4],
   pub coverage: [Coverage; 4],
}

struct Canvas<'a> {
   table:     &'a mut [Rgba],
   written:   Vec<bool>,
   unmatched: BTreeSet<String>,
}

impl Canvas<'_> {
   fn put(&mut self, at: usize, color: Color) {
      if let Some(slot) = self.table.get_mut(at) {
         *slot = to_rgba(color);
         self.written[at] = true;
      }
   }
}

fn spec_colors(spec: &ThemeSpec, base: Base, backdrop: Color) -> BTreeMap<String, Color> {
   let palette = spec.resolve(base.mode());
   let palette = if spec.has_shader {
      palette.opaque(backdrop)
   } else {
      palette
   };
   palette
      .tokens
      .into_iter()
      .map(|(name, color)| (name.replace('-', "_"), color))
      .collect()
}

impl SlotMap {
   #[must_use]
   pub fn paint(&self, layers: &[ThemeSpec]) -> Painted {
      let mut tables = self.stock.clone();
      let coverage = Base::ALL.map(|base| {
         let backdrop = from_rgba(
            self
               .slot_of(&LOWEST_BACKGROUND.replace('-', "_"))
               .map_or([0.0, 0.0, 0.0, 1.0], |at| self.stock[base.index()][at]),
         );
         let table = &mut tables[base.index()];
         let mut canvas = Canvas {
            written: vec![false; table.len()],
            table,
            unmatched: BTreeSet::new(),
         };
         for spec in layers {
            self.paint_names(&spec_colors(spec, base, backdrop), &mut canvas);
         }
         Coverage {
            written:   canvas.written.iter().filter(|&&w| w).count(),
            unmatched: canvas.unmatched.into_iter().collect(),
         }
      });
      Painted { tables, coverage }
   }

   fn paint_names(&self, colors: &BTreeMap<String, Color>, canvas: &mut Canvas<'_>) {
      for (at, sources) in &self.plan {
         if let Some(&color) = sources.iter().find_map(|name| colors.get(*name)) {
            canvas.put(*at, color);
         }
      }
      canvas.unmatched.extend(
         colors
            .keys()
            .filter(|name| !self.reaches.contains(name.as_str()))
            .cloned(),
      );
   }
}
