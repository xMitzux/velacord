use phoenix_hook::arm64::Insn;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Native,
      Op,
      Step,
      Value,
      flow::Val,
   },
   pick::Pick,
};

mod colors;
mod layout;
mod quads;
mod scene;
mod shaders;

pub use self::scene::{
   KeptFrame,
   SceneLayers,
   ScenePaint,
   draws_scene,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Links {
   pub base:   usize,
   pub colors: usize,
   pub filter: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ArcOffsets {
   pub theme: usize,
   pub data:  usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GradientTag {
   pub at:   usize,
   pub none: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ManaShape {
   pub link:       Links,
   pub arc:        ArcOffsets,
   pub base_theme: usize,
   pub gradient:   GradientTag,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Setters {
   pub global: usize,
   pub window: Option<usize>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Syncs {
   pub theme: usize,
   pub pool:  usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ThemeValue {
   pub size: usize,
   pub drop: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ColorTable {
   pub get_mut:    usize,
   pub size:       usize,
   pub table_size: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ManaTheme {
   pub set:    Setters,
   pub sync:   Syncs,
   pub theme:  ThemeValue,
   pub colors: ColorTable,
   pub layout: ManaShape,
}

pub fn mana_theme(ix: &CodeMap<'_>) -> Found<ManaTheme> {
   let readers = ix.text_users(b"mana_gpui::theme::ManaTheme");
   let starts = readers.starts();
   readers
      .into_iter()
      .decoded("App::global::<ManaTheme>", |global| {
         as_read_by(ix, &global, &starts)
      })
}

fn as_read_by(ix: &CodeMap<'_>, global: &Func<'_>, readers: &[usize]) -> Found<ManaTheme> {
   let setter = type_ids(ix, global).into_iter().flat_map(|id| {
      match id {
         TypeId::At(slot) => ix.funcs(ix.uses(slot)),
         TypeId::Half(half) => ix.holding(&[half.to_le_bytes()]),
      }
   });
   let setter = setter
      .filter_map(|func| boxes_theme(ix, &func))
      .agreed("App::set_global::<ManaTheme>")?;
   let Setter { func, drop, size } = setter;
   let setters = ix.func(func)?.callers();
   let sync = Sync {
      ix,
      readers,
      set_global: func,
      setters: setters.iter().map(Func::calls).collect(),
   };
   let sync_theme = sync.theme()?;
   let sync_pool = sync.pool(sync_theme)?;
   let colors = colors::colors(ix)?;
   let refs = layout::refs(ix, drop, size)?;
   let (compared, eqs) = layout::compared(ix, global, size)?;
   Ok(ManaTheme {
      set:    Setters {
         global: func,
         window: sync.pool_set(sync_pool, &eqs),
      },
      sync:   Syncs {
         theme: sync_theme,
         pool:  sync_pool,
      },
      theme:  ThemeValue { size, drop },
      colors: ColorTable {
         get_mut:    colors.get_mut,
         size:       colors.size,
         table_size: colors.table_size(ix, drop, compared.arc_colors_data)?,
      },
      layout: ManaShape {
         link:       Links {
            base:   refs.theme,
            colors: refs.colors,
            filter: refs.pre_filter,
         },
         arc:        ArcOffsets {
            theme: compared.arc_theme_colors,
            data:  compared.arc_colors_data,
         },
         base_theme: compared.base_theme,
         gradient:   GradientTag {
            at:   compared.gradient_tag,
            none: compared.gradient_none,
         },
      },
   })
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TypeId {
   At(usize),
   Half(u64),
}

fn type_ids(ix: &CodeMap<'_>, global: &Func<'_>) -> Vec<TypeId> {
   const HEAD: usize = 32;
   let head = global.head(HEAD);
   let ids = head.iter().enumerate().filter_map(|(at, step)| {
      match step.op {
         Op::Imm { value, .. } if value > u64::from(u32::MAX) => Some(TypeId::Half(value)),
         Op::Global {
            target,
            store: false,
         } => Some(TypeId::At(target)),
         Op::Addr { target, .. } if !is_completed(&head[at..]) => Some(TypeId::At(target)),
         _ => None,
      }
   });
   ids.filter(|id| !matches!(id, TypeId::At(slot) if ix.image.is_made_of_code(*slot)))
      .settled()
}

fn is_completed(steps: &[Step]) -> bool {
   let [page, rest @ ..] = steps else {
      return false;
   };
   let Native::Arm64(Insn::Adrp { rd, .. }) = page.native else {
      return false;
   };
   let ends = |op: Op| {
      matches!(
         op,
         Op::Load { .. } | Op::CmpMem { .. } | Op::Fork(_) | Op::Call(_)
      )
   };
   let mut next = rest.iter().take_while(|step| !ends(step.op));
   let next = next.find_map(|step| step.op.address());
   next.is_some_and(|(reg, _)| reg == rd)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Setter {
   func: usize,
   drop: usize,
   size: usize,
}

fn boxes_theme(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<Setter> {
   const HEAD: usize = 20;
   const NOTIFY: u64 = 3;
   const ALIGN: usize = 8;
   const SIZES: std::ops::RangeInclusive<usize> = 0x80..=0x200;
   let steps = func.steps();
   let notifies = steps.iter().any(|step| {
      let stored = step.op.store().map(|(value, into)| (value, into.size));
      matches!(step.op, Op::Imm { value: NOTIFY, .. })
         || matches!(stored, Some((Value::Imm(NOTIFY), 2 | 4)))
   });
   let theme = ix.isa.arg(1)?;
   let keeps = steps.iter().take(HEAD).any(|step| {
      let stored = step.op.stores_word().map(|(held, _)| held);
      matches!(step.op, Op::Move { src, .. } if src == theme) || stored == Some(theme)
   });
   if !notifies || !keeps {
      return None;
   }
   let body = Body::new(ix, steps);
   let boxes = |size: usize| {
      let wanted = [size, ALIGN].map(|word| Val::Imm(word as u64));
      let mut calls = body.calls();
      calls.any(|(line, _)| [line.arg(0), line.arg(1)] == wanted)
   };
   let addresses = body.steps.iter().filter_map(|step| step.op.address());
   let mut tables = addresses.filter(|&(_, at)| !ix.image.is_made_of_code(at));
   tables.find_map(|(_, at)| {
      let table = ix.vtable(at)?;
      let fits = SIZES.contains(&table.size)
         && table.size.is_multiple_of(ALIGN)
         && table.align == ALIGN
         && ix.image.is_made_of_code(table.drop);
      (fits && boxes(table.size)).then_some(Setter {
         func: func.start,
         drop: table.drop,
         size: table.size,
      })
   })
}

struct Sync<'a> {
   ix:         &'a CodeMap<'a>,
   readers:    &'a [usize],
   set_global: usize,
   setters:    Vec<Vec<usize>>,
}

impl Sync<'_> {
   fn calls_any(&self, func: usize, wanted: &[usize]) -> bool {
      let func = self.ix.func(func);
      func.is_ok_and(|func| func.calls().iter().any(|call| wanted.contains(call)))
   }

   fn reads(&self, func: usize) -> bool {
      self.readers.contains(&func) || self.calls_any(func, self.readers)
   }

   fn theme(&self) -> Found<usize> {
      let shadows = self.ix.literal(b"shadow-low");
      let pairs = self.setters.iter().flat_map(|calls| calls.windows(2));
      let next = pairs
         .filter(|pair| pair[0] == self.set_global)
         .map(|pair| pair[1]);
      let syncs = next.filter(|&next| {
         let first = self.ix.func(next).ok();
         let first = first.and_then(|next| next.calls().first().copied());
         shadows.starts_with(next) || first.is_some_and(|first| self.reads(first))
      });
      syncs.agreed("ManaTheme sync_theme")
   }

   fn pool(&self, sync_theme: usize) -> Found<usize> {
      const NEAR: usize = 3;
      let synced = [self.set_global, sync_theme];
      let behind = self.setters.iter().flat_map(|calls| {
         let synced = (0..calls.len()).filter(move |&at| calls[at..].starts_with(&synced));
         synced.flat_map(|at| calls.iter().skip(at + 2).take(NEAR))
      });
      let pools = behind.copied().filter(|&next| self.reads(next));
      pools.agreed("ManaTheme sync_pool")
   }

   fn pool_set(&self, sync_pool: usize, eqs: &[usize]) -> Option<usize> {
      let pooling = self
         .setters
         .iter()
         .filter(|calls| calls.contains(&sync_pool));
      let others = pooling.flatten().copied().filter(|&next| next != sync_pool);
      let mut comparing = others.settled();
      comparing.retain(|&next| self.calls_any(next, eqs));
      comparing.into_iter().lone()
   }
}
