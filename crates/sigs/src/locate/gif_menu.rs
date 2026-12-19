use std::ops::Range;

use crate::{
   Found,
   index::{
      Index,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Regs,
         Val,
         imm_of,
      },
   },
   locate::{
      arg_offset,
      copies,
      favorite_media,
      regs_of,
      seeded_steps,
      serde_layout,
   },
   one,
   only,
};

pub const ITEM_CAP: usize = 0x200;
pub const MENU_CAP: usize = 0x200;
pub const ENTRY_CAP: usize = 0x100;
pub const ICON_CAP: usize = 0x20;

const COPY_LINK: &[u8] = b"gif-picker-copy-link";
const FAVORITE: &[u8] = b"gif-picker-favorite";
const RESULT_MENU: &[u8] = b"gif-result-menu";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct GifMenu {
   pub build:      usize,
   pub item_new:   usize,
   pub with_icon:  usize,
   pub icon_tag:   u64,
   pub icon:       usize,
   pub on_click:   usize,
   pub entry:      usize,
   pub entry_size: usize,
   pub push:       usize,
   pub item_size:  usize,
   pub menu_size:  usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct GifItem {
   pub clone:   usize,
   pub url:     usize,
   pub src:     usize,
   pub gif_src: usize,
   pub width:   usize,
   pub height:  usize,
}

fn args(ix: &Index<'_>) -> Found<[Reg; 4]> {
   match [0, 1, 2, 3].map(|n| ix.isa.arg(n)) {
      [Some(first), Some(second), Some(third), Some(fourth)] => Ok([first, second, third, fourth]),
      _ => Err(format!("no argument registers for {:?}", ix.isa)),
   }
}

fn val(regs: &Regs, reg: Reg) -> Val {
   regs[usize::from(reg)]
}

const fn slot(value: Val) -> Option<isize> {
   match value {
      Val::Stack(at) => Some(at),
      _ => None,
   }
}

fn loaded_once(ix: &Index<'_>, text: &[u8], what: &str) -> Found<(usize, usize)> {
   only(
      ix.text(text)
         .into_iter()
         .flat_map(|hit| {
            ix.loads_of(hit..hit + 1)
               .into_iter()
               .filter_map(move |(site, _)| Some((hit, ix.function(site)?.start)))
         })
         .collect(),
      what,
   )
}

fn calls(steps: &[Step]) -> Vec<(usize, usize)> {
   steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         match step.op {
            Op::Call(target) => Some((at, target)),
            _ => None,
         }
      })
      .collect()
}

struct Stored {
   field: isize,
   size:  u8,
   held:  Val,
   imm:   Option<u64>,
}

fn stores_into(steps: &[Step], regs: &[Regs], range: Range<usize>, base: isize) -> Vec<Stored> {
   range
      .filter_map(|at| {
         let Op::Store {
            value,
            base: reg,
            offset,
            size,
         } = steps.get(at)?.op
         else {
            return None;
         };
         let held = match value {
            Value::Reg(reg) => val(&regs[at], reg),
            Value::Imm(imm) => Val::Imm(imm),
         };
         Some(Stored {
            field: slot(val(&regs[at], reg))? + offset - base,
            size,
            held,
            imm: imm_of(value, &regs[at]),
         })
      })
      .collect()
}

pub fn gif_menu(ix: &Index<'_>) -> Found<GifMenu> {
   let [out, first, second, _] = args(ix)?;
   let (id, build, items) = loaded_once(ix, COPY_LINK, "GIF picker menu builder")
      .map(|(id, build)| (id, build, build))
      .or_else(|_| {
         let full = ix.literal(COPY_LINK).and(&ix.literal(FAVORITE));
         let build = full.one("GIF picker menu builder")?.start;
         copy_link_id(ix, build).map(|id| (id, build, build))
      })
      .or_else(|full: String| {
         outlined_items(ix).map_err(|outlined| format!("{full}; {outlined}"))
      })?;
   let steps = seeded_steps(ix, ix.func(items)?.flat_steps(), &[(out, 0)]);
   let regs = regs_of(ix, &steps);
   let calls = calls(&steps);
   let id_len = u64::try_from(COPY_LINK.len()).map_err(|err| err.to_string())?;
   let named = calls
      .iter()
      .position(|&(at, _)| {
         val(&regs[at], first) == Val::Addr(id) && val(&regs[at], second) == Val::Imm(id_len)
      })
      .ok_or("GIF picker menu: no item named Copy Link's id")?;
   let (new_at, item_new) = calls[named];
   let item = slot(val(&regs[new_at], out)).ok_or("GIF picker menu: the item is not a local")?;
   let &[(icon_at, with_icon), (click_at, wrapper), (push_at, push), ..] = &calls[named + 1..]
   else {
      return Err("GIF picker menu: fewer than 3 calls after the item".to_owned());
   };
   if slot(val(&regs[icon_at], first)) != Some(item)
      || val(&regs[click_at], first) != val(&regs[icon_at], out)
      || val(&regs[push_at], second) != val(&regs[click_at], out)
   {
      return Err("GIF picker menu: the item does not go icon, click, push".to_owned());
   }

   let spec =
      slot(val(&regs[icon_at], second)).ok_or("GIF picker menu: the icon is not a local")?;
   let words = stores_into(&steps, &regs, new_at + 1..icon_at, spec);
   let icon_tag = words
      .iter()
      .find(|word| word.field == 0 && word.size == 8)
      .and_then(|word| word.imm)
      .ok_or("GIF picker menu: no icon tag")?;
   let icon = words
      .iter()
      .find(|word| word.field > 0 && word.size == 2 && word.imm.is_some())
      .and_then(|word| usize::try_from(word.field).ok())
      .filter(|&icon| (8..=ICON_CAP - 2).contains(&icon))
      .ok_or("GIF picker menu: no icon id")?;

   let (on_click, entry, entry_size) = setter(ix, wrapper)?;
   let (item_size, menu_size) = push_sizes(ix, push)?;
   if item_size > ITEM_CAP
      || menu_size > MENU_CAP
      || entry_size > ENTRY_CAP
      || entry
         .checked_add(entry_size)
         .is_none_or(|end| end > item_size)
   {
      return Err(format!(
         "GIF picker menu: item {item_size:#x}, menu {menu_size:#x}, entry \
          {entry:#x}+{entry_size:#x}"
      ));
   }
   Ok(GifMenu {
      build,
      item_new,
      with_icon,
      icon_tag,
      icon,
      on_click,
      entry,
      entry_size,
      push,
      item_size,
      menu_size,
   })
}

fn copy_link_id(ix: &Index<'_>, func: usize) -> Found<usize> {
   ix.text(COPY_LINK)
      .into_iter()
      .find(|&hit| {
         ix.loads_of(hit..hit + 1)
            .into_iter()
            .any(|(site, _)| ix.function(site).is_some_and(|loader| loader.start == func))
      })
      .ok_or_else(|| "GIF picker menu builder loads no Copy Link id".to_owned())
}

fn outlined_items(ix: &Index<'_>) -> Found<(usize, usize, usize)> {
   let builders = ix
      .literal(FAVORITE)
      .iter()
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   let mut found = Vec::new();
   for helper in ix.literal(COPY_LINK).iter() {
      let callers = helper.callers();
      if let Ok(caller) = callers.one("") {
         if builders.contains(&caller.start) {
            found.push((caller.start, helper.start));
         }
      }
   }
   found.sort_unstable();
   found.dedup();
   let (build, items) = one("GIF picker menu builder with outlined items", &found)?;
   Ok((copy_link_id(ix, items)?, build, items))
}

fn setter(ix: &Index<'_>, wrapper: usize) -> Found<(usize, usize, usize)> {
   let [_, first, _, fourth] = args(ix)?;
   let steps = seeded_steps(ix, ix.func(wrapper)?.flat_steps(), &[(first, 0)]);
   let regs = regs_of(ix, &steps);
   let copied = copies(ix, &steps, &regs);
   let (entry, size, boxer) = calls(&steps)
      .into_iter()
      .find_map(|(at, callee)| {
         let local = val(&regs[at], first);
         let local = slot(local).filter(|_| arg_offset(local).is_none())?;
         let last = stores_into(&steps, &regs, 0..at, local)
            .into_iter()
            .filter_map(|word| {
               let Val::Spilled { slot, bias: 0 } = word.held else {
                  return None;
               };
               let from = arg_offset(Val::Stack(slot))?;
               (word.size == 8 && word.field >= 0).then_some((word.field, from))
            })
            .max();
         if let Some((field, from)) = last {
            let entry = usize::try_from(from - field).ok()?;
            return Some((entry, usize::try_from(field).ok()? + 8, callee));
         }
         copied
            .iter()
            .filter(|copy| copy.step < at && slot(copy.dest) == Some(local))
            .find_map(|copy| {
               let entry = usize::try_from(arg_offset(copy.src)?).ok()?;
               Some((entry, copy.len, callee))
            })
      })
      .ok_or("GIF picker menu: on_click copies no entry")?;
   let steps = ix.func(boxer)?.flat_steps();
   let regs = regs_of(ix, &steps);
   let setters = calls(&steps)
      .into_iter()
      .filter(|&(at, _)| {
         matches!(val(&regs[at], fourth), Val::Addr(_)) && slot(val(&regs[at], first)).is_some()
      })
      .map(|(_, callee)| callee)
      .collect::<Vec<_>>();
   let setter = one("GIF picker menu handler setter", &setters)?;
   Ok((setter, entry, size))
}

fn push_sizes(ix: &Index<'_>, push: usize) -> Found<(usize, usize)> {
   let [out, ..] = args(ix)?;
   let steps = seeded_steps(ix, ix.func(push)?.flat_steps(), &[(out, 0)]);
   let regs = regs_of(ix, &steps);
   let copied = copies(ix, &steps, &regs);
   let lens = |into_out: bool| {
      copied
         .iter()
         .filter(|copy| (arg_offset(copy.dest) == Some(0)) == into_out)
         .map(|copy| copy.len)
         .collect()
   };
   let menu = only(lens(true), "GIF picker menu push's menu copy")?;
   let item = only(lens(false), "GIF picker menu push's item copy")?;
   Ok((item, menu))
}

fn serde_fields(ix: &Index<'_>) -> Found<(usize, usize, usize, usize, usize)> {
   let names: [&[u8]; 6] = [b"url", b"src", b"gif_src", b"width", b"height", b"video"];
   let fields = serde_layout::serializer(ix, b"GifItem", &names)?.steps();
   let field = |name: &[u8]| serde_layout::offset(ix, &fields, name);
   let found = (
      field(b"url")?,
      field(b"src")?,
      field(b"gif_src")?,
      field(b"width")?,
      field(b"height")?,
   );
   let string = serde_layout::field_serializer(ix, &fields, b"url")?;
   if serde_layout::field_serializer(ix, &fields, b"src")? != string
      || serde_layout::field_serializer(ix, &fields, b"gif_src")? != string
      || !serde_layout::serializes_string(ix, string)?
   {
      return Err("GifItem's url, src and gif_src are not one String layout".to_owned());
   }
   Ok(found)
}

fn debug_fields(ix: &Index<'_>) -> Found<(usize, usize, usize, usize, usize)> {
   let gif = favorite_media::gif_debug_layout(ix)?;
   Ok((
      gif.offset(b"url")?,
      gif.offset(b"src")?,
      gif.offset(b"gif_src")?,
      gif.offset(b"width")?,
      gif.offset(b"height")?,
   ))
}

fn tile_fields(ix: &Index<'_>, render: usize) -> Found<(usize, usize, usize, usize, usize)> {
   let tile = favorite_media::tile::tile_fields(ix, render)?;
   Ok((tile.url, tile.src, tile.gif_src, tile.width, tile.height))
}

pub fn gif_item(ix: &Index<'_>) -> Found<GifItem> {
   let [out, first, _, fourth] = args(ix)?;
   let (menu_name, render) = loaded_once(ix, RESULT_MENU, "GIF tile render")?;
   let (url, src, gif_src, width, height) = serde_fields(ix)
      .or_else(|serde| tile_fields(ix, render).map_err(|tile| format!("{serde}; {tile}")))
      .or_else(|err| debug_fields(ix).map_err(|debug| format!("{err}; {debug}")))?;

   let steps = seeded_steps(ix, ix.func(render)?.flat_steps(), &[(fourth, 0)]);
   let regs = regs_of(ix, &steps);
   let lea = steps
      .iter()
      .position(|step| matches!(step.op, Op::Addr { target, .. } if target == menu_name))
      .ok_or("GIF tile render: the menu's name load not decoded")?;
   let url_clone = steps[..lea]
      .iter()
      .rposition(flow::calls)
      .ok_or("GIF tile render: no url clone before the menu")?;
   let url_val = unspilled(&steps, &regs, url_clone, val(&regs[url_clone], first));
   let url_offset = isize::try_from(url).map_err(|err| err.to_string())?;
   let local = slot(url_val).filter(|&at| arg_offset(Val::Stack(at)).is_none());
   let clone = if let Some(url_at) = local {
      let gif = url_at - url_offset;
      calls(&steps[..url_clone])
         .into_iter()
         .find(|&(at, _)| slot(val(&regs[at], out)) == Some(gif))
         .map(|(_, callee)| callee)
         .ok_or("GIF tile render: no GifItem clone")?
   } else {
      borrowed_clone(ix, render, |clone| {
         Ok(copies_size(ix, clone, width, height)?
            && favorite_media::tile::clones_strings(ix, clone, [url, src, gif_src])?)
      })?
   };

   if !copies_size(ix, clone, width, height)? {
      return Err(format!(
         "GifItem clone {clone:#x} does not copy width and height"
      ));
   }
   Ok(GifItem {
      clone,
      url,
      src,
      gif_src,
      width,
      height,
   })
}

fn unspilled(steps: &[Step], regs: &[Regs], mut at: usize, mut value: Val) -> Val {
   for _ in 0..4 {
      let Val::Spilled { slot: spill, bias } = value else {
         return value;
      };
      let Some((store, held)) = steps[..at].iter().enumerate().rev().find_map(|(j, step)| {
         let Op::Store {
            value: Value::Reg(reg),
            base,
            offset,
            size: 8,
         } = step.op
         else {
            return None;
         };
         (slot(val(&regs[j], base)).map(|b| b + offset) == Some(spill))
            .then(|| (j, val(&regs[j], reg)))
      }) else {
         return Val::Unknown;
      };
      value = match held {
         Val::Stack(held) => Val::Stack(held + bias),
         Val::Spilled { slot, bias: inner } => {
            Val::Spilled {
               slot,
               bias: inner + bias,
            }
         },
         _ => return Val::Unknown,
      };
      at = store;
   }
   Val::Unknown
}

fn borrowed_clone(
   ix: &Index<'_>,
   render: usize,
   is_clone: impl Fn(usize) -> Found<bool>,
) -> Found<usize> {
   let [out, _, _, fourth] = args(ix)?;
   let mut found = Vec::new();
   for site in ix.call_sites(render) {
      let Some(caller) = ix.function(site) else {
         continue;
      };
      let steps = caller.flat_steps();
      let regs = regs_of(ix, &steps);
      let Some(call) = steps.iter().position(|step| step.at == site) else {
         continue;
      };
      let Some(lent) = slot(unspilled(&steps, &regs, call, val(&regs[call], fourth))) else {
         continue;
      };
      let copied = copies(ix, &steps[..call], &regs[..call]);
      let mut cloned = vec![lent];
      for _ in 0..3 {
         for copy in &copied {
            let (Some(dest), Some(src)) = (slot(copy.dest), slot(copy.src)) else {
               continue;
            };
            let from = cloned
               .iter()
               .find(|&&held| [0, 8].contains(&(dest - held)))
               .map(|held| src - (dest - held));
            cloned.extend(from.filter(|from| !cloned.contains(from)));
         }
      }
      for (at, callee) in calls(&steps[..call]).into_iter().rev() {
         if !slot(val(&regs[at], out)).is_some_and(|at| cloned.contains(&at)) {
            continue;
         }
         let Some(clone) = [Some(callee), forwarded(ix, callee)]
            .into_iter()
            .flatten()
            .find_map(|func| is_clone(func).map(|is| is.then_some(func)).transpose())
            .transpose()?
         else {
            continue;
         };
         found.push(clone);
         break;
      }
   }
   found.sort_unstable();
   found.dedup();
   only(found, "GIF tile render callers' GifItem clone")
}

fn forwarded(ix: &Index<'_>, wrapper: usize) -> Option<usize> {
   const MOST: usize = 64;
   let [out, ..] = args(ix).ok()?;
   let func = ix.func(wrapper).ok().filter(|func| func.size() <= MOST)?;
   let steps = seeded_steps(ix, func.flat_steps(), &[(out, 0)]);
   let regs = regs_of(ix, &steps);
   let [(at, callee)] = calls(&steps)[..] else {
      return None;
   };
   (arg_offset(val(&regs[at], out)) == Some(0)).then_some(callee)
}

fn copies_size(ix: &Index<'_>, clone: usize, width: usize, height: usize) -> Found<bool> {
   let [out, ..] = args(ix)?;
   let steps = seeded_steps(ix, ix.func(clone)?.flat_steps(), &[(out, 0)]);
   let regs = regs_of(ix, &steps);
   let stored = steps
      .iter()
      .zip(&regs)
      .filter_map(|(step, regs)| {
         let Op::Store {
            base, offset, size, ..
         } = step.op
         else {
            return None;
         };
         Some((arg_offset(val(regs, base))? + offset, size))
      })
      .collect::<Vec<_>>();
   let copies_u32 =
      |field: usize| isize::try_from(field).is_ok_and(|field| stored.contains(&(field, 4)));
   Ok(copies_u32(width) && copies_u32(height))
}
