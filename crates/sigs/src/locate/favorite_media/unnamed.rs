use std::collections::{
   BTreeMap,
   BTreeSet,
};

use iced_x86::{
   Mnemonic,
   OpKind,
   Register,
};

use super::{
   Fields,
   MediaItem,
   ShapeOfGif,
   bytes_per_item,
   flow::{
      self,
      Abi,
      Body,
      Flow,
      Val,
   },
   how_it_is_called,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
   },
   pick::Pick,
};

const ITEM: usize = 2;
const STRING: i64 = 24;
const NONE: u64 = u64::MAX;

pub fn fields(ix: &CodeMap<'_>, abi: Abi) -> Found<Fields> {
   let gif = shape_of_gif(ix, abi)?;
   let renders = ix
      .literal(b"media-{}")
      .into_iter()
      .filter_map(|func| {
         let flow = Body::new(ix, abi, func)?.flow(ix);
         Some((func, animations(&flow)))
      })
      .flat_map(|(func, animations)| {
         animations
            .into_iter()
            .filter(|&animation| {
               usize::try_from(animation)
                  .is_ok_and(|disp| how_it_is_called(ix, func, disp).is_some())
            })
            .filter_map(|animation| {
               Some((
                  func.start,
                  animation,
                  source_url(ix, abi, func, animation).ok()?,
               ))
            })
            .collect::<Vec<_>>()
      });
   let (render, animation, url) = renders.agreed("what draws attached media")?;
   let body = Body::at(ix, abi, render).ok_or("what draws an attachment can't be read")?;
   let flow = body.flow(ix);
   let favorites = favorites(ix, abi, &flow, &gif).into_iter();
   let favorite = favorites.agreed("favorite field")?;
   let kind = kinds(&flow).into_iter().agreed("media kind field")?;
   let (build, ..) = super::builds_media(ix, abi, &gif)?;
   let size = bytes_per_item(ix, abi, build)?;
   let sizes = sizes(ix, abi, &body, build, size).into_iter();
   let width = sizes.agreed("media size field")?;
   let at = |disp: i64| usize::try_from(disp).map_err(|err| err.to_string());
   Ok(Fields {
      item: MediaItem {
         url:       at(url)?,
         favorite:  at(favorite)?,
         kind:      at(kind)?,
         animation: at(animation)?,
         size:      [at(width)?, at(width + 8)?],
      },
      gif,
   })
}

fn optional(flow: &Flow, arg: usize) -> BTreeSet<i64> {
   flow
      .compares
      .iter()
      .filter(|test| test.size == 8 && test.imm == Some(NONE))
      .filter_map(|test| {
         match test.value {
            Some(Val::Field(of, at)) if of == arg => Some(at),
            _ => None,
         }
      })
      .collect()
}

fn animations(flow: &Flow) -> Vec<i64> {
   optional(flow, ITEM)
      .into_iter()
      .filter(|&at| {
         let text = [
            Some(Val::Field(ITEM, at + 8)),
            Some(Val::Field(ITEM, at + 16)),
         ];
         flow
            .calls
            .iter()
            .any(|call| call.wholes().windows(2).any(|pair| pair == text))
      })
      .collect()
}

fn favorites(ix: &CodeMap<'_>, abi: Abi, flow: &Flow, gif: &ShapeOfGif) -> Vec<i64> {
   let strings = [Some(gif.url), Some(gif.src), gif.gif_src]
      .into_iter()
      .flatten()
      .filter_map(|at| i64::try_from(at).ok())
      .collect::<Vec<_>>();
   optional(flow, ITEM)
      .into_iter()
      .filter(|&at| {
         let cloned = |by: i64| {
            flow
               .calls
               .iter()
               .filter(|call| call.int(1) == Some(Val::FieldAddr(ITEM, at + by)))
               .filter_map(|call| call.target)
               .collect::<BTreeSet<_>>()
         };
         let Some(clones) = strings
            .iter()
            .map(|&by| cloned(by))
            .reduce(|all, next| &all & &next)
         else {
            return false;
         };
         !clones.is_empty()
      })
      .chain(cloned_favorites(ix, abi, flow, gif))
      .collect::<BTreeSet<_>>()
      .into_iter()
      .collect()
}

fn cloned_favorites(ix: &CodeMap<'_>, abi: Abi, flow: &Flow, gif: &ShapeOfGif) -> Vec<i64> {
   const SOURCE: usize = 1;
   let field = |by: usize| {
      match i64::try_from(by).ok()? {
         0 => Some(Val::Arg(SOURCE)),
         by => Some(Val::FieldAddr(SOURCE, by)),
      }
   };
   let (Some(url), Some(src)) = (field(gif.url), field(gif.src)) else {
      return Vec::new();
   };
   let clones_gif = |target: usize| {
      let Some(body) = Body::at(ix, abi, target) else {
         return false;
      };
      let inner = body.flow(ix);
      let by = |wanted: Val| {
         inner
            .calls
            .iter()
            .filter(|call| call.int(SOURCE) == Some(wanted))
            .filter_map(|call| {
               let insn = body.code.get(call.index)?;
               match call.target {
                  Some(target) => Some(Ok(target)),
                  None if insn.op0_kind() == OpKind::Register => Some(Err(insn.op0_register())),
                  None => None,
               }
            })
            .collect::<BTreeSet<_>>()
      };
      optional(&inner, SOURCE).contains(&0) && !(&by(url) & &by(src)).is_empty()
   };
   flow
      .calls
      .iter()
      .filter_map(|call| {
         match call.int(SOURCE)? {
            Val::FieldAddr(ITEM, at) => Some((at, call.target?)),
            _ => None,
         }
      })
      .filter(|&(_, target)| clones_gif(target))
      .map(|(at, _)| at)
      .collect()
}

fn kinds(flow: &Flow) -> Vec<i64> {
   let mut tested = BTreeMap::<i64, (bool, BTreeSet<u64>)>::new();
   for test in &flow.compares {
      if let Some(Val::Field(ITEM, at)) = test.value
         && let Some(value) = test.imm.filter(|&value| value < 8)
         && test.size <= 4
      {
         let (byte, values) = tested.entry(at).or_default();
         *byte |= test.size == 1;
         values.insert(value);
      }
   }
   tested
      .into_iter()
      .filter(|(_, (byte, values))| *byte && values.len() >= 3)
      .map(|(at, _)| at)
      .collect()
}

fn source_url(ix: &CodeMap<'_>, abi: Abi, render: Func<'_>, animation: i64) -> Found<i64> {
   const MOST: usize = 1024;
   let small = |callee: &usize| ix.function(*callee).filter(|func| func.size() <= MOST);
   let near = render.calls().iter().filter_map(small).collect::<Vec<_>>();
   let starts = near
      .iter()
      .flat_map(|func| func.calls())
      .filter(|callee| small(callee).is_some())
      .chain(near.iter().map(|func| func.start))
      .settled();
   let urls = starts
      .into_iter()
      .filter_map(|start| fallback_url(ix, abi, start, animation));
   urls.agreed("media source")
}

fn fallback_url(ix: &CodeMap<'_>, abi: Abi, func: usize, animation: i64) -> Option<i64> {
   const SOURCE: usize = 1;
   let body = Body::at(ix, abi, func)?;
   let flow = body.flow(ix);
   let test = flow.compares.first()?;
   if test.value != Some(Val::Field(SOURCE, animation)) || test.imm != Some(NONE) || test.size != 8
   {
      return None;
   }
   let clone = flow
      .calls
      .iter()
      .find(|call| call.int(1) == Some(Val::FieldAddr(SOURCE, animation)))?
      .target?;
   let branch = body.code.get(test.index + 1)?;
   if branch.mnemonic() != Mnemonic::Je {
      return None;
   }
   let other = body
      .code
      .iter()
      .position(|insn| insn.ip() == branch.near_branch_target())?;
   let add = body.code.get(other)?;
   let item = body.code[..test.index]
      .iter()
      .find(|insn| {
         insn.mnemonic() == Mnemonic::Mov
            && insn.op0_kind() == OpKind::Register
            && insn.op1_kind() == OpKind::Register
            && insn.op1_register() == abi.reg(SOURCE)
      })?
      .op0_register();
   if add.mnemonic() != Mnemonic::Add || add.op0_register() != item {
      return None;
   }
   let call = body.code[other..].iter().position(flow::is_call)?;
   let passed = body.code[other + 1..other + call].iter().any(|insn| {
      insn.mnemonic() == Mnemonic::Mov
         && insn.op0_kind() == OpKind::Register
         && insn.op0_register() == abi.reg(SOURCE)
         && insn.op1_kind() == OpKind::Register
         && insn.op1_register() == item
   });
   (passed && flow::callee(ix, &body.code[other + call]) == Some(clone))
      .then(|| add.try_immediate(1).ok())
      .flatten()
      .map(u64::cast_signed)
}

fn sizes(ix: &CodeMap<'_>, abi: Abi, render: &Body, build: Func<'_>, size: usize) -> Vec<i64> {
   let Some(item) = render
      .code
      .iter()
      .take_while(|insn| !flow::is_call(insn))
      .find(|insn| {
         insn.mnemonic() == Mnemonic::Mov
            && insn.op0_kind() == OpKind::Register
            && insn.op1_kind() == OpKind::Register
            && insn.op1_register() == abi.reg(ITEM)
      })
   else {
      return Vec::new();
   };
   let item = item.op0_register();
   let Some(body) = Body::new(ix, abi, build) else {
      return Vec::new();
   };
   let locals = body
      .flow(ix)
      .calls
      .iter()
      .filter(|call| call.int(2) == Some(Val::Imm(size as u64)))
      .filter_map(|call| {
         match call.int(1) {
            Some(Val::Frame(at)) => Some(at),
            _ => None,
         }
      })
      .collect::<BTreeSet<_>>();
   let words = (0..body.code.len())
      .filter(|&at| {
         let insn = &body.code[at];
         insn.mnemonic() == Mnemonic::Mov
            && insn.op0_kind() == OpKind::Memory
            && insn.memory_size().size() == 4
      })
      .filter_map(|at| body.slot(at))
      .collect::<BTreeSet<_>>();
   render
      .code
      .iter()
      .filter(|insn| {
         matches!(
            insn.mnemonic(),
            Mnemonic::Movups | Mnemonic::Movupd | Mnemonic::Movdqu
         ) && insn.op0_kind() == OpKind::Register
            && insn.op1_kind() == OpKind::Memory
            && insn.memory_base() == item
            && insn.memory_index() == Register::None
      })
      .map(|insn| insn.memory_displacement64().cast_signed())
      .filter(|field| {
         locals
            .iter()
            .any(|local| (0..4).all(|word| words.contains(&(local + field + 4 * word))))
      })
      .collect()
}

fn shape_of_gif(ix: &CodeMap<'_>, abi: Abi) -> Found<ShapeOfGif> {
   const MOST: usize = 1024;
   let checks = ix
      .literal(b"gif")
      .filter(|func| super::loads_text(func, b"gif"));
   let callers = checks.callers();
   let fills = ix.funcs(checks.iter().chain(callers.iter()).map(|func| func.start));
   let found = fills
      .into_iter()
      .filter(|func| func.size() <= MOST)
      .filter_map(|func| filled(ix, abi, func));
   let [url, src, width, height, video, gif_src] = found.agreed("a GIF that is a favorite")?;
   ShapeOfGif::new([url, src, width, height, video], Some(gif_src))
}

fn filled(ix: &CodeMap<'_>, abi: Abi, func: Func<'_>) -> Option<[usize; 6]> {
   const OUT: usize = 0;
   let body = Body::new(ix, abi, func)?;
   let flow = body.flow(ix);
   let holds = |at: i64, size: usize, value: u64| {
      flow.stores.iter().any(|store| {
         store.base == Some(Val::Arg(OUT))
            && store.disp == at
            && store.size == size
            && store.value == value
      })
   };
   let empty = flow
      .stores
      .iter()
      .filter(|store| store.base == Some(Val::Arg(OUT)) && store.size == 8 && store.value == 1)
      .map(|store| store.disp - 8)
      .filter(|&at| holds(at, 8, 0) && holds(at + 16, 8, 0));
   let gif_src = empty.agreed("empty String").ok()?;
   let flags = flow
      .stores
      .iter()
      .filter(|store| store.base == Some(Val::Arg(OUT)) && store.size == 1 && store.value == 0)
      .map(|store| store.disp);
   let video = flags.agreed("video flag").ok()?;
   let base = flow
      .stores
      .iter()
      .find(|store| store.base == Some(Val::Arg(OUT)) && store.disp == video)
      .map(|store| body.code[store.index].memory_base().number())?;
   let mut words = func
      .steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               base: on,
               disp,
               size: 4,
               ..
            } if usize::from(on) == base => Some(disp as i64),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut words);
   let [width, height] = words[..] else {
      return None;
   };
   let laid = gif_src == 2 * STRING
      && width == gif_src + STRING
      && height == width + 4
      && video == height + 4
      && holds(0, 8, NONE);
   let clones = flow
      .calls
      .iter()
      .any(|call| call.int(1) == Some(Val::Arg(1)) && call.int(2) == Some(Val::Arg(2)));
   if !laid || !clones {
      return None;
   }
   let [src, width, height, video, gif_src] =
      [STRING, width, height, video, gif_src].map(|at| usize::try_from(at).ok());
   Some([0, src?, width?, height?, video?, gif_src?])
}
