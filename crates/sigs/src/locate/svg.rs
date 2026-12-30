use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Op,
      flow,
   },
   locate::parts::Element,
   pick::Pick,
};

const SVG_INSIDE: &[u8] = b"features_ui/platform-spotify.svg";
const RECORD: usize = 24;
const HEAD: usize = 16;

#[derive(
   Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub struct BuildersOfSvg {
   pub element: Element,
   pub path:    usize,
   pub style:   usize,
}

pub fn builders_of_svg(ix: &CodeMap<'_>) -> Found<BuildersOfSvg> {
   let mut draws = ix
      .text_uses(SVG_INSIDE)
      .filter_map(|site| Some((ix.function(site)?, site)))
      .collect::<Vec<_>>();
   draws.dedup_by_key(|(func, _)| func.start);
   let (mut read, mut refused) = (Vec::new(), None);
   for (func, site) in draws {
      match builders_around(ix, &func, site) {
         Ok(found) => read.push(found),
         Err(err) => refused = refused.or(Some(err)),
      }
   }
   match refused {
      Some(err) if read.is_empty() => Err(err),
      _ => {
         read
            .into_iter()
            .agreed("drawing an SVG that ships with Discord")
      },
   }
}

fn builders_around(ix: &CodeMap<'_>, func: &Func<'_>, drawn: usize) -> Found<BuildersOfSvg> {
   const SETTERS: usize = 6;
   let calls = func.steps();
   let calls = calls
      .iter()
      .filter_map(|step| Some((step.at, step.op.callee()?)));
   let (before, after) = calls.partition::<Vec<_>, _>(|&(at, _)| at < drawn);
   let &(_, new) = before
      .last()
      .ok_or("nothing is built before the SVG path")?;
   let ((_, path), setters) = after.split_first().ok_or("nothing takes the SVG path")?;
   let style = setters
      .iter()
      .take(SETTERS)
      .find_map(|&(_, setter)| box_of_style(ix, setter))
      .ok_or("no setter reaches the SVG's style box")?;
   let into_any = boxed_by(ix, func).ok_or("nothing boxes the SVG")?;
   let third = ix.isa.takes(2)?;
   let head = ix.func(into_any)?.head(HEAD);
   let bytes = head
      .iter()
      .filter_map(|step| step.op.constant())
      .find(|&(reg, _)| reg == third)
      .and_then(|(_, size)| usize::try_from(size).ok())
      .filter(|size| (style + 8..0x1000).contains(size))
      .ok_or("the SVG's size did not decode")?;
   Ok(BuildersOfSvg {
      element: Element {
         make: new,
         finish: into_any,
         bytes,
      },
      path: *path,
      style,
   })
}

fn box_of_style(ix: &CodeMap<'_>, setter: usize) -> Option<usize> {
   let own = [ix.isa.arg(0)?, ix.isa.arg(1)?];
   let head = ix.func(setter).ok()?.head(HEAD);
   let fields = head.iter().filter_map(|step| step.op.load());
   fields
      .filter(|(_, place)| place.size == 8 && own.contains(&place.base))
      .filter_map(|(_, place)| place.field())
      .find(|field| (0x100..0x800).contains(field))
}

fn boxed_by(ix: &CodeMap<'_>, func: &Func<'_>) -> Option<usize> {
   let mut steps = func.plain_steps();
   if let Some(ret) = steps.iter().position(|step| step.op == Op::Ret) {
      steps.truncate(ret);
   }
   let (out, mut last) = (ix.isa.sret(), None);
   flow::follow(ix.isa, &steps, out, |step, holds| {
      last = step.op.callee().filter(|_| holds(out)).or(last);
   });
   last
}

pub fn loads_asset(ix: &CodeMap<'_>) -> Found<usize> {
   let mut first = ix
      .text(SVG_INSIDE)
      .into_iter()
      .flat_map(|path| ix.image.words_leading_to(path))
      .filter(|&slot| record_path(ix, slot) == Some(SVG_INSIDE))
      .agreed("an SVG that ships with Discord")?;
   while record_path(ix, first.wrapping_sub(RECORD)).is_some() {
      first -= RECORD;
   }
   let bundle = ix
      .image
      .words_leading_to(first)
      .into_iter()
      .filter(|&bundle| ix.uses(bundle).next().is_some())
      .single("asset bundle")?;
   ix.loaders(bundle..bundle + 1)
      .filter(|func| func.has(Op::is_branch))
      .one("asset loader")
      .map(|func| func.start)
}

fn record_path<'ix>(ix: &'ix CodeMap<'_>, slot: usize) -> Option<&'ix [u8]> {
   const ASSETS: usize = 100_000;
   let [ptr, len, index] = [0, 8, 16].map(|at| ix.image.one_word_from(slot.checked_add(at)?));
   let len = len.filter(|len| (3..=200).contains(len))?;
   let path = ix.image.read(ptr?, len)?;
   (index? < ASSETS && path.iter().all(u8::is_ascii_graphic)).then_some(path)
}

pub fn emoji_sheet_url(ix: &CodeMap<'_>) -> Found<usize> {
   let names = ix.text(b"spritesheet-emoji-").into_iter();
   let sites = names.flat_map(|name| ix.each_load(name.saturating_sub(1)..name + 1));
   let lookup = ix
      .funcs(sites.map(|(site, _)| site))
      .one("emoji sheet lookup")?;
   Ok(lookup.start)
}
