use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      flow,
   },
   one,
};

const BUNDLED_SVG: &[u8] = b"features_ui/platform-spotify.svg";
const EMOJI_SHEET: &[u8] = b"spritesheet-emoji-";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct SvgBuilders {
   pub new:       usize,
   pub path:      usize,
   pub into_any:  usize,
   pub size:      usize,
   pub style_box: usize,
}

pub fn svg_builders(ix: &Index<'_>) -> Found<SvgBuilders> {
   let mut draws = ix
      .text(BUNDLED_SVG)
      .into_iter()
      .flat_map(|anchor| ix.loads_of(anchor..anchor + 1))
      .filter_map(|(site, _)| Some((ix.function(site)?, site)))
      .collect::<Vec<_>>();
   draws.dedup_by_key(|(func, _)| func.start);
   let results = draws
      .iter()
      .map(|(func, load)| decode(ix, func, *load))
      .collect::<Vec<_>>();
   let mut decoded = results
      .iter()
      .filter_map(|result| result.as_ref().ok().copied())
      .collect::<Vec<_>>();
   if decoded.is_empty()
      && let Some(Err(err)) = results.into_iter().next()
   {
      return Err(err);
   }
   decoded.dedup_by_key(|found| {
      (
         found.new,
         found.path,
         found.into_any,
         found.size,
         found.style_box,
      )
   });
   one("bundled SVG draw", &decoded)
}

fn decode(ix: &Index<'_>, func: &Func<'_>, load: usize) -> Found<SvgBuilders> {
   const SETTERS: usize = 6;
   const HEAD: usize = 16;
   let isa = ix.isa;
   let (Some(first), Some(second), Some(size_arg)) = (isa.arg(0), isa.arg(1), isa.arg(2)) else {
      return Err("no argument registers".to_owned());
   };
   let steps = func.steps();
   let at = steps
      .iter()
      .position(|step| step.at == load)
      .ok_or("SVG path load not decoded")?;
   let callee = |index: usize| {
      match steps[index].op {
         Op::Call(callee) => Some(callee),
         _ => None,
      }
   };
   let new = (0..at)
      .rev()
      .find_map(callee)
      .ok_or("svg() call not found")?;
   let after = (at..steps.len()).filter_map(callee).collect::<Vec<_>>();
   let path = *after.first().ok_or("Svg::path call not found")?;
   let style_box = after
      .iter()
      .skip(1)
      .take(SETTERS)
      .find_map(|&setter| {
         ix.func(setter).ok()?.head(HEAD).iter().find_map(|step| {
            match step.op {
               Op::Load {
                  base,
                  offset,
                  size: 8,
                  ..
               } if (base == first || base == second) && (0x100..0x800).contains(&offset) => {
                  usize::try_from(offset).ok()
               },
               _ => None,
            }
         })
      })
      .ok_or("Svg style box not found")?;
   let flat = func.flat_steps();
   let body = flat
      .iter()
      .position(|step| step.op == Op::Ret)
      .map_or(&flat[..], |ret| &flat[..ret]);
   let mut writes_ret = Vec::new();
   flow::follow(isa, body, isa.sret(), |step, holds| {
      if let Op::Call(callee) = step.op
         && holds(isa.sret())
      {
         writes_ret.push(callee);
      }
   });
   let into_any = *writes_ret.last().ok_or("Svg::into_any call not found")?;
   let size = ix
      .func(into_any)?
      .head(HEAD)
      .iter()
      .find_map(|step| {
         match step.op {
            Op::Imm { reg, value } if reg == size_arg => usize::try_from(value).ok(),
            _ => None,
         }
      })
      .filter(|&size| style_box + 8 <= size && size < 0x1000)
      .ok_or("Svg size not found")?;
   Ok(SvgBuilders {
      new,
      path,
      into_any,
      size,
      style_box,
   })
}

pub fn asset_load(ix: &Index<'_>) -> Found<usize> {
   let image = ix.image;
   let record = |slot: usize| {
      let ptr = image.read_usize(slot)?;
      let len = image.read_usize(slot + 8)?;
      let index = image.read_usize(slot + 16)?;
      let path = image
         .read(ptr, len)
         .filter(|_| (3..=200).contains(&len) && index < 100_000)?;
      path.iter().all(u8::is_ascii_graphic).then_some(index)
   };
   let mut slots = ix
      .text(BUNDLED_SVG)
      .into_iter()
      .flat_map(|string| image.pointers_to(string))
      .filter(|&slot| {
         image.read_usize(slot + 8) == Some(BUNDLED_SVG.len()) && record(slot).is_some()
      })
      .collect::<Vec<_>>();
   slots.dedup();
   let mut start = one("bundled SVG record", &slots)?;
   while let Some(previous) = start.checked_sub(24)
      && record(previous).is_some()
   {
      start = previous;
   }
   let descriptors = image
      .pointers_to(start)
      .into_iter()
      .filter(|&descriptor| !ix.loaders(descriptor..descriptor + 1).is_empty())
      .collect::<Vec<_>>();
   let descriptor = one("asset bundle", &descriptors)?;
   let loaders = ix.loaders(descriptor..descriptor + 1).filter(|func| {
      func
         .steps()
         .iter()
         .any(|step| matches!(step.op, Op::Branch(_)))
   });
   Ok(loaders.one("asset loader")?.start)
}

pub fn emoji_sheet_url(ix: &Index<'_>) -> Found<usize> {
   let hits = ix.text(EMOJI_SHEET);
   let mut starts = hits
      .iter()
      .flat_map(|&hit| ix.loaders(hit.saturating_sub(1)..hit + 1).into_iter().map(|func| func.start))
      .collect::<Vec<_>>();
   starts.sort_unstable();
   starts.dedup();
   one("emoji sheet lookup", &starts)
}
