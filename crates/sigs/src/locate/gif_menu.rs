use std::ops::Range;

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      flow::Val,
   },
   locate::{
      favorite_media::{
         self,
         tile::GifFields,
      },
      parts::Boxed,
      serde_shape,
   },
   pick::Pick,
};

pub const ROW_BYTES: usize = 0x200;
pub const MENU_BYTES: usize = 0x200;
pub const ENTRY_BYTES: usize = 0x100;
pub const ICON_BYTES: usize = 0x20;

const COPY_THE_LINK: &[u8] = b"gif-picker-copy-link";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct GifMenu {
   pub build:    usize,
   pub new_item: usize,
   pub icon:     ItemIcon,
   pub click:    ClickOnItem,
   pub push:     usize,
   pub bytes:    usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ItemIcon {
   pub add: usize,
   pub tag: u64,
   pub id:  usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ClickOnItem {
   pub listen: usize,
   pub entry:  Boxed,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ItemOfGif {
   pub copy: usize,
   pub gif:  GifFields,
}

fn unlike(what: &str) -> String {
   format!("menu of the GIF picker: {what}")
}

const fn stacked(value: Val) -> Option<isize> {
   if let Val::Stack(at) = value {
      Some(at)
   } else {
      None
   }
}

fn local(value: Val) -> Option<isize> {
   stacked(value).filter(|_| value.given().is_none())
}

fn body_given(ix: &CodeMap<'_>, func: usize, position: usize) -> Found<Body> {
   let steps = ix.func(func)?.plain_steps();
   Ok(Body::given(ix, steps, &[(ix.isa.takes(position)?, 0)]))
}

struct Stored {
   field: isize,
   size:  u8,
   held:  Val,
}

fn stored_in(body: &Body, lines: Range<usize>, base: isize) -> impl Iterator<Item = Stored> {
   body
      .lines()
      .skip(lines.start)
      .take(lines.len())
      .filter_map(move |line| {
         let (value, place) = line.op().store()?;
         Some(Stored {
            field: stacked(line.reg(place.base))? + place.disp - base,
            size:  place.size,
            held:  line.value(value),
         })
      })
}

fn only_load_of(ix: &CodeMap<'_>, text: &[u8], what: &str) -> Found<(usize, usize)> {
   let texts = ix.text(text).into_iter();
   let users = texts.flat_map(|at| {
      let funcs = ix.uses(at).filter_map(|site| ix.function(site));
      funcs.map(move |func| (at, func.start))
   });
   users.agreed(what)
}

fn copy_link_in(ix: &CodeMap<'_>, func: usize) -> Found<usize> {
   let mut texts = ix.text(COPY_THE_LINK).into_iter();
   texts
      .find(|&text| ix.funcs(ix.uses(text)).starts_with(func))
      .ok_or_else(|| unlike("the builder loads no Copy Link id"))
}

struct Builder {
   build: usize,
   items: usize,
   id:    usize,
}

fn builder(ix: &CodeMap<'_>) -> Found<Builder> {
   const WHAT: &str = "building the menu of the GIF picker";
   if let Ok((id, build)) = only_load_of(ix, COPY_THE_LINK, WHAT) {
      return Ok(Builder {
         build,
         items: build,
         id,
      });
   }
   let favorites = ix.literal(b"gif-picker-favorite");
   let links = ix.literal(COPY_THE_LINK);
   let outlined = links.iter().filter_map(|items| {
      let build = items.callers().into_iter().lone()?.start;
      favorites.starts_with(build).then_some((build, items.start))
   });
   let outlined = outlined.agreed("building the menu of the GIF picker, item by item");
   let whole = ix.literal(COPY_THE_LINK).and(&favorites).one(WHAT);
   let whole = whole.and_then(|build| {
      let id = copy_link_in(ix, build.start)?;
      Ok(Builder {
         build: build.start,
         items: build.start,
         id,
      })
   });
   whole.or_else(|whole| {
      let (build, items) = outlined.map_err(|outlined| format!("{whole}; {outlined}"))?;
      Ok(Builder {
         build,
         items,
         id: copy_link_in(ix, items)?,
      })
   })
}

pub fn gif_menu(ix: &CodeMap<'_>) -> Found<GifMenu> {
   let Builder { build, items, id } = builder(ix)?;
   let body = body_given(ix, items, 0)?;
   let id_length = Val::Imm(COPY_THE_LINK.len() as u64);
   let calls = body.calls().collect::<Vec<_>>();
   let named = calls
      .iter()
      .position(|(line, _)| line.arg(1) == Val::Addr(id) && line.arg(2) == id_length)
      .ok_or_else(|| unlike("Copy Link has no item"))?;
   let [
      (new, item_new),
      (icon, put_icon_on),
      (click, boxes),
      (push, pushes),
      ..,
   ] = calls[named..]
   else {
      return Err(unlike("not even 3 calls come after the item"));
   };
   let item = stacked(new.arg(0)).ok_or_else(|| unlike("the item isn't kept in the frame"))?;
   if icon.arg(1) != Val::Stack(item) || click.arg(1) != icon.arg(0) || push.arg(2) != click.arg(0)
   {
      return Err(unlike("icon, click and push don't follow each other"));
   }

   let spec = stacked(icon.arg(2)).ok_or_else(|| unlike("the icon isn't kept in the frame"))?;
   let numbers = stored_in(&body, new.at + 1..icon.at, spec).map(|word| {
      let number = if let Val::Imm(number) = word.held {
         Some(number)
      } else {
         None
      };
      (word.field, word.size, number)
   });
   let numbers = numbers.collect::<Vec<_>>();
   let tag = numbers
      .iter()
      .find(|&&(field, size, _)| (field, size) == (0, 8));
   let tag = tag
      .and_then(|tag| tag.2)
      .ok_or_else(|| unlike("no icon tag"))?;
   let mut halves = numbers
      .iter()
      .filter(|&&(field, size, number)| field > 0 && size == 2 && number.is_some());
   let id = halves
      .next()
      .and_then(|half| usize::try_from(half.0).ok())
      .filter(|icon| (8..=ICON_BYTES - 2).contains(icon))
      .ok_or_else(|| unlike("no icon id"))?;

   let click = ClickOnItem::boxed_by(ix, boxes)?;
   let (item_bytes, bytes) = pushed_sizes(ix, pushes)?;
   let entry = &click.entry;
   let fits = item_bytes <= ROW_BYTES
      && bytes <= MENU_BYTES
      && entry.bytes <= ENTRY_BYTES
      && entry
         .at
         .checked_add(entry.bytes)
         .is_some_and(|end| end <= item_bytes);
   if !fits {
      return Err(unlike(&format!(
         "sizes: item {item_bytes:#x}, menu {bytes:#x}, entry {:#x}+{:#x}",
         entry.at, entry.bytes
      )));
   }
   Ok(GifMenu {
      build,
      new_item: item_new,
      icon: ItemIcon {
         add: put_icon_on,
         tag,
         id,
      },
      click,
      push: pushes,
      bytes,
   })
}

impl ClickOnItem {
   fn boxed_by(ix: &CodeMap<'_>, boxes: usize) -> Found<Self> {
      let body = body_given(ix, boxes, 1)?;
      let (entry, sets) = body
         .calls()
         .find_map(|(line, callee)| {
            let copy = local(line.arg(1))?;
            Some((Self::copied(ix, &body, line.at, copy)?, callee))
         })
         .ok_or_else(|| unlike("no entry goes into on_click"))?;
      let body = ix.func(sets)?.flat_body();
      let setters = body
         .calls()
         .filter(|(line, _)| matches!(line.arg(3), Val::Addr(_)) && stacked(line.arg(1)).is_some());
      let (_, listen) = setters.single("giving the menu of the GIF picker its handler")?;
      Ok(Self { listen, entry })
   }

   fn copied(ix: &CodeMap<'_>, body: &Body, before: usize, copy: isize) -> Option<Boxed> {
      let words = stored_in(body, 0..before, copy).filter(|word| word.size == 8);
      let last = words
         .filter(|word| word.field >= 0)
         .filter_map(|word| {
            let (from, shift_by) = word.held.read_from_given()?;
            (shift_by == 0).then_some((word.field, from))
         })
         .max();
      if let Some((field, from)) = last {
         return Some(Boxed {
            at:    usize::try_from(from - field).ok()?,
            bytes: usize::try_from(field).ok()? + 8,
         });
      }
      let mut blocks = body.copies(ix).take_while(|block| block.at < before);
      blocks.find_map(|block| {
         let at = usize::try_from(block.from.given()?).ok()?;
         (block.to == Val::Stack(copy)).then_some(Boxed {
            at,
            bytes: block.len,
         })
      })
   }
}

fn pushed_sizes(ix: &CodeMap<'_>, push: usize) -> Found<(usize, usize)> {
   let body = body_given(ix, push, 0)?;
   let len = |into_menu: bool, what: &str| {
      let blocks = body.copies(ix);
      let blocks = blocks.filter(|block| (block.to.given() == Some(0)) == into_menu);
      blocks.map(|block| block.len).agreed(what)
   };
   Ok((
      len(false, "pushing an item copies it")?,
      len(true, "pushing an item copies the menu")?,
   ))
}

const FIELDS: [&[u8]; 6] = [b"url", b"src", b"gif_src", b"width", b"height", b"video"];

fn each_field(disp: impl Fn(&[u8]) -> Found<usize>) -> Found<GifFields> {
   Ok(GifFields {
      url:     disp(b"url")?,
      src:     disp(b"src")?,
      gif_src: disp(b"gif_src")?,
      size:    [disp(b"width")?, disp(b"height")?],
   })
}

fn serialized_fields(ix: &CodeMap<'_>) -> Found<GifFields> {
   let item = serde_shape::serializer(ix, b"GifItem", &FIELDS)?;
   let offsets = each_field(|name| item.offset(name))?;
   let string = item.writer(b"url")?;
   let same = item.writer(b"src")? == string && item.writer(b"gif_src")? == string;
   if !same || !serde_shape::writes_string(ix, string)? {
      return Err("url, src and gif_src of a GifItem aren't the same kind of String".to_owned());
   }
   Ok(offsets)
}

fn printed_fields(ix: &CodeMap<'_>) -> Found<GifFields> {
   let gif = favorite_media::gif_debug_layout(ix)?;
   each_field(|name| gif.offset(name))
}

pub fn item_of_gif(ix: &CodeMap<'_>) -> Found<ItemOfGif> {
   let (menu, render) = only_load_of(ix, b"gif-result-menu", "drawing a GIF tile")?;
   let gif = serialized_fields(ix)
      .or_else(|first| {
         favorite_media::tile::tile_fields(ix, render).map_err(|err| format!("{first}; {err}"))
      })
      .or_else(|first| printed_fields(ix).map_err(|err| format!("{first}; {err}")))?;
   let copy = item_clone(ix, menu, render, &gif)?;
   if !copies_that_many(ix, copy, gif.size)? {
      return Err(format!(
         "{copy:#x} clones a GifItem without its width and height"
      ));
   }
   Ok(ItemOfGif { copy, gif })
}

fn item_clone(ix: &CodeMap<'_>, menu: usize, render: usize, gif: &GifFields) -> Found<usize> {
   let body = body_given(ix, render, 3)?;
   let named = body
      .loading(menu)
      .ok_or("drawing a GIF tile: the menu's name can't be read")?;
   let (url_clone, _) = body
      .calls()
      .take_while(|(line, _)| line.at < named)
      .last()
      .ok_or("drawing a GIF tile: the url isn't cloned ahead of the menu")?;
   let Some(url_at) = local(body.resolved(url_clone.at, url_clone.arg(1))) else {
      return clone_of_borrow(ix, render, |clone| {
         Ok(copies_that_many(ix, clone, gif.size)?
            && favorite_media::tile::clones_strings(ix, clone, gif.texts())?)
      });
   };
   let item = url_at - isize::try_from(gif.url).map_err(|err| err.to_string())?;
   let mut before = body.calls().take_while(|(line, _)| line.at < url_clone.at);
   let clone = before.find(|(line, _)| line.arg(0) == Val::Stack(item));
   let (_, clone) = clone.ok_or("drawing a GIF tile: the GifItem isn't cloned")?;
   Ok(clone)
}

fn clone_of_borrow(
   ix: &CodeMap<'_>,
   render: usize,
   is_clone: impl Fn(usize) -> Found<bool>,
) -> Found<usize> {
   let mut found = Vec::new();
   for site in ix.call_sites(render) {
      let Some(body) = ix.function(site).map(|caller| caller.flat_body()) else {
         continue;
      };
      let Some(call) = body.find(site).and_then(|at| body.line(at)) else {
         continue;
      };
      let Some(lent) = stacked(body.resolved(call.at, call.arg(3))) else {
         continue;
      };
      let places = moved_through(ix, &body, call.at, lent);
      let calls = body.calls().take_while(|(line, _)| line.at < call.at);
      let calls =
         calls.filter(|(line, _)| stacked(line.arg(0)).is_some_and(|at| places.contains(&at)));
      let mut callees = calls.map(|(_, callee)| callee).collect::<Vec<_>>();
      callees.reverse();
      for callee in callees {
         let mut clone = None;
         for func in [Some(callee), forwards_to(ix, callee)]
            .into_iter()
            .flatten()
         {
            if clone.is_none() && is_clone(func)? {
               clone = Some(func);
            }
         }
         if clone.is_some() {
            found.extend(clone);
            break;
         }
      }
   }
   found
      .into_iter()
      .agreed("who draws GIF tiles and clones a GifItem")
}

fn moved_through(ix: &CodeMap<'_>, body: &Body, before: usize, lent: isize) -> Vec<isize> {
   const MOVES: usize = 3;
   const HEADERS: [isize; 2] = [0, 8];
   let blocks = body.copies(ix).take_while(|block| block.at < before);
   let moves = blocks.filter_map(|block| Some((stacked(block.to)?, stacked(block.from)?)));
   let moves = moves.collect::<Vec<_>>();
   let mut places = vec![lent];
   for _ in 0..MOVES {
      for &(to, from) in &moves {
         let mut headers = places.iter().map(|place| to - place);
         let source = headers.find(|header| HEADERS.contains(header));
         let source = source.map(|header| from - header);
         places.extend(source.filter(|source| !places.contains(source)));
      }
   }
   places
}

fn forwards_to(ix: &CodeMap<'_>, wrapper: usize) -> Option<usize> {
   const LARGEST: usize = 64;
   ix.func(wrapper)
      .ok()
      .filter(|func| func.size() <= LARGEST)?;
   let body = body_given(ix, wrapper, 0).ok()?;
   let (line, callee) = body.calls().lone()?;
   (line.arg(0).given() == Some(0)).then_some(callee)
}

fn copies_that_many(ix: &CodeMap<'_>, clone: usize, size: [usize; 2]) -> Found<bool> {
   let body = body_given(ix, clone, 0)?;
   let stores = body.lines().filter_map(|line| {
      let (_, place) = line.op().store()?;
      let field = line.in_given(place).filter(|_| place.size == 4)?;
      usize::try_from(field).ok()
   });
   let fields = stores.collect::<Vec<_>>();
   Ok(size.iter().all(|field| fields.contains(field)))
}
