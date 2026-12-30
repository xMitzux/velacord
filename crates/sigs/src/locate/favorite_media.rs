use std::collections::BTreeMap;

use iced_x86::{
   Decoder,
   DecoderOptions,
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};
mod flow;
pub mod tile;
mod unnamed;

use self::flow::{
   Abi,
   Body,
   Compare,
   Flow,
   Val,
   decode,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Native,
      Op,
      Reg,
      Step,
      newest_write,
   },
   locate::{
      arguments_on_stack,
      debug_shape,
      header,
      serde_shape,
   },
   pick::Pick,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct FavoriteMedia {
   pub build:     usize,
   pub stride:    usize,
   pub item:      MediaItem,
   pub picture:   u8,
   pub gif:       ShapeOfGif,
   pub copy_text: Option<usize>,
   pub animated:  [usize; 2],
   pub draw:      Renderer,
   pub click:     ClickMaker,
   pub star:      StarMaker,
   pub video:     Option<StarOnVideo>,
   pub poster:    Option<StarOnPoster>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Renderer {
   pub func:    usize,
   pub is_long: bool,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ClickMaker {
   pub func: usize,
   pub item: Option<usize>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct StarMaker {
   pub make: usize,
   pub gif:  u8,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct MediaItem {
   pub url:       usize,
   pub kind:      usize,
   pub size:      [usize; 2],
   pub animation: usize,
   pub favorite:  usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ShapeOfGif {
   pub bytes:   usize,
   pub url:     usize,
   pub src:     usize,
   pub gif_src: Option<usize>,
   pub size:    [usize; 2],
   pub video:   usize,
}

pub const GIF_SPACE: usize = 0x80;

impl ShapeOfGif {
   fn new([url, src, width, height, video]: [usize; 5], gif_src: Option<usize>) -> Found<Self> {
      const STRING: usize = 24;
      let mut fields = vec![
         (url, STRING),
         (src, STRING),
         (width, 4),
         (height, 4),
         (video, 1),
      ];
      fields.extend(gif_src.map(|at| (at, STRING)));
      let end = fields.iter().map(|(at, len)| at + len).max().unwrap_or(0);
      let bytes = end.next_multiple_of(align_of::<usize>());
      if bytes > GIF_SPACE {
         return Err(format!("a GifFavorite takes {bytes:#x} bytes"));
      }
      lie_apart(bytes, &fields)?;
      Ok(Self {
         bytes,
         url,
         src,
         gif_src,
         size: [width, height],
         video,
      })
   }
}

struct Fields {
   item: MediaItem,
   gif:  ShapeOfGif,
}

const GIF_FIELDS: [&[u8]; 5] = [b"url", b"src", b"width", b"height", b"video"];

impl Fields {
   fn named(
      item: impl Fn(&[u8]) -> Found<usize>,
      gif: impl Fn(&[u8]) -> Found<usize>,
      gif_src: Option<usize>,
   ) -> Found<Self> {
      let mut parts = [0; GIF_FIELDS.len()];
      for (part, name) in parts.iter_mut().zip(GIF_FIELDS) {
         *part = gif(name)?;
      }
      Ok(Self {
         gif:  ShapeOfGif::new(parts, gif_src)?,
         item: MediaItem {
            url:       item(b"url")?,
            favorite:  item(b"gif_favorite")?,
            animation: item(b"animation")?,
            size:      [item(b"width")?, item(b"height")?],
            kind:      item(b"kind")?,
         },
      })
   }
}

fn fields_for_serde(ix: &CodeMap<'_>) -> Found<Fields> {
   let item = serde_shape::serializer(ix, b"MediaItem", &[
      b"url",
      b"kind",
      b"playable",
      b"gif_favorite",
   ])?;
   let gif = serde_shape::serializer(ix, b"GifFavorite", &GIF_FIELDS)?;
   let found = Fields::named(|name| item.offset(name), |name| gif.offset(name), None)?;
   let writers = [
      item.writer(b"url")?,
      gif.writer(b"url")?,
      gif.writer(b"src")?,
   ];
   let string = writers.into_iter().alike("writer of the media URLs")?;
   if !serde_shape::writes_string(ix, string)? {
      return Err(format!(
         "{string:#x} writes media URLs, but not as a String"
      ));
   }
   let steps = item.func.steps();
   let tests_niche = steps.iter().enumerate().any(|(at, step)| {
      let load = step.op.load().filter(|(_, place)| place.size == 8);
      let load = load.filter(|(_, place)| place.field() == Some(found.item.favorite));
      let next = steps[at + 1..].iter().take(3).map(|step| step.op);
      load.is_some_and(|(reg, _)| {
         let niche = Op::Cmp {
            reg,
            value: u64::MAX,
         };
         next.clone().any(|op| op == niche)
      })
   });
   if !tests_niche {
      return Err("no favorite of a MediaItem is tested for its niche".to_owned());
   }
   Ok(found)
}

pub fn gif_debug_layout(ix: &CodeMap<'_>) -> Found<debug_shape::Layout> {
   let gif = debug_shape::layout(ix, b"GifFavorite")?;
   let fmt = |name: &[u8]| -> Found<usize> {
      let vtable = gif.field(name)?.vtable;
      ix.image
         .one_word_from(vtable + 3 * size_of::<usize>())
         .ok_or_else(|| {
            format!(
               "GifFavorite {} has no Debug vtable",
               String::from_utf8_lossy(name)
            )
         })
   };
   let string = fmt(b"url")?;
   if fmt(b"src")? != string || fmt(b"width")? == string || fmt(b"video")? == string {
      return Err("url and src of a GifFavorite aren't the same kind of String".to_owned());
   }
   Ok(gif)
}

fn debug_fields(ix: &CodeMap<'_>) -> Found<Fields> {
   let media = debug_shape::layout(ix, b"MediaItem")?;
   let gif = gif_debug_layout(ix)?;
   let fmt = |field: debug_shape::Field| {
      ix.image
         .one_word_from(field.vtable + 3 * size_of::<usize>())
         .ok_or_else(|| "MediaItem has a field without a Debug vtable".to_owned())
   };
   let string = fmt(gif.field(b"url")?)?;
   if fmt(media.field(b"url")?)? != string || fmt(media.field(b"gif_favorite")?)? == string {
      return Err(
         "MediaItem and GifFavorite keep their URLs in different kinds of String".to_owned(),
      );
   }
   Fields::named(
      |name| media.offset(name),
      |name| gif.offset(name),
      gif.offset(b"gif_src").ok(),
   )
}

pub fn favorite_media(ix: &CodeMap<'_>) -> Found<FavoriteMedia> {
   let abi = Abi::of(ix.isa)?;
   let fields = fields_for_serde(ix)
      .or_else(|serde| debug_fields(ix).map_err(|debug| format!("{serde}; {debug}")))
      .or_else(|named| unnamed::fields(ix, abi).map_err(|err| format!("{named}; {err}")))?;
   let Fields { item, gif } = fields;
   let (build, attachment, test) = builds_media(ix, abi, &gif)?;
   let (star, animated) = star_maker(ix, abi)?;
   let video = star_on_video(ix, abi, star.make, animated).ok();
   let draw = draws_attachment(ix, item.animation)?;
   let poster = video.as_ref();
   let poster = poster.and_then(|video| star_on_poster(ix, abi, draw.func, video).ok());
   let stride = bytes_per_item(ix, abi, build)?;
   let click = wraps_clickable(ix, abi, draw.func).or_else(|wrapper| {
      captured_click(ix, abi, draw.func, item.favorite..stride)
         .map_err(|captured| format!("{wrapper}; {captured}"))
   })?;
   let [width, height] = item.size;
   lie_apart(stride, &[
      (item.favorite, gif.bytes),
      (item.url, 24),
      (item.animation, 24),
      (width, 8),
      (height, 8),
      (item.kind, 1),
   ])?;
   Ok(FavoriteMedia {
      build: build.start,
      stride,
      item,
      gif,
      copy_text: string_constructor(ix, abi, attachment).ok(),
      animated: [
         asks_if_animated(ix, abi, build, test)?,
         embed_asks_if_animated(ix, abi, build, test)?,
      ],
      picture: kind_of_media(ix, b"image", b"Image")?,
      draw,
      click,
      star,
      video,
      poster,
   })
}

pub const VIDEO_BOX_SPACE: usize = 0x200;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct StarOnVideo {
   pub draw:      usize,
   pub finish:    usize,
   pub add:       usize,
   pub div_bytes: usize,
   pub place:     StarPlace,
   pub size:      usize,
   pub src:       usize,
   pub id:        usize,
   pub favorite:  usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct StarPlace {
   pub at:      usize,
   pub nowhere: u32,
}

const COMPONENT: usize = 1;

const fn frame_slot(value: Option<Val>) -> Option<i64> {
   match value {
      Some(Val::Frame(at)) => Some(at),
      _ => None,
   }
}

const fn own_field(value: Option<Val>) -> Option<i64> {
   match value {
      Some(Val::Field(COMPONENT, at)) => Some(at),
      _ => None,
   }
}

const fn own_field_address(value: Option<Val>) -> Option<i64> {
   match value {
      Some(Val::FieldAddr(COMPONENT, at)) => Some(at),
      _ => None,
   }
}

fn offset_from(value: i64) -> Found<usize> {
   usize::try_from(value).map_err(|_| format!("no field lies at {value:#x}"))
}

fn star_on_video(
   ix: &CodeMap<'_>,
   abi: Abi,
   accessory: usize,
   animated: usize,
) -> Found<StarOnVideo> {
   let sites = ix.call_sites(accessory).into_iter();
   let callers = sites.filter_map(|site| Some((ix.function(site)?.start, site)));
   let (render, select) = callers
      .filter(|&(start, _)| start != animated)
      .agreed("caller of the video accessory")?;
   let body = Body::at(ix, abi, render).ok_or("what draws a video can't be read")?;
   let flow = body.flow(ix);
   let mut calls = flow.calls.iter();
   let call = calls
      .find(|call| body.site(call) == Ok(select))
      .ok_or("no instruction selects the video accessory")?;
   let (Some(out), Some(context), Some(favorite), Some(id)) = (
      frame_slot(call.int(0)),
      own_field_address(call.int(1)),
      own_field_address(call.int(2)),
      own_field(call.int(3)),
   ) else {
      return Err(format!(
         "the video accessory is selected from {:x?}",
         &call.wholes()[..4]
      ));
   };
   let test = flow
      .compares
      .iter()
      .find(|test| own_field(test.value) == Some(context));
   let no_accessory = test.and_then(|test| u32::try_from(test.imm?).ok());
   let no_accessory = no_accessory.ok_or("the video render never tests its context")?;
   let (finish, children) = finishes_player(&body, &flow, out)?;
   let (src, size) = args_for_media(&flow, id)?;
   Ok(StarOnVideo {
      div_bytes: bytes_of_div(ix, children)?,
      place: StarPlace {
         at:      offset_from(context)?,
         nowhere: no_accessory,
      },
      favorite: offset_from(favorite)?,
      id: offset_from(id)?,
      draw: render,
      finish,
      add: children,
      src,
      size,
   })
}

fn args_for_media(flow: &Flow, id: i64) -> Found<(usize, usize)> {
   let sizes = |call: &flow::Call| {
      let fields = call.floats().iter().copied().map(own_field);
      let fields = fields.collect::<Vec<_>>();
      let widths = fields.windows(3).filter_map(|run| {
         let width = run[0]?;
         (run[1..] == [Some(width + 4), Some(width + 8)]).then_some(width)
      });
      widths.collect::<Vec<_>>()
   };
   let size = flow.calls.iter().flat_map(sizes).agreed("video size")?;
   let fitting = flow.calls.iter().filter(|call| sizes(call).contains(&size));
   let pairs = fitting.flat_map(|call| call.wholes().windows(2));
   let sources = pairs.filter_map(|pair| {
      let (text, len) = (own_field(pair[0])?, own_field(pair[1])?);
      let is_string = len == text + 8 && len != id;
      is_string.then_some(text - 8)
   });
   let source = sources.agreed("video source")?;
   Ok((offset_from(source)?, offset_from(size)?))
}

fn finishes_player(body: &Body, flow: &Flow, out: i64) -> Found<(usize, usize)> {
   const RESULT: Option<Val> = Some(Val::Arg(0));
   let finishes = flow.calls.windows(3).filter(|calls| {
      let finish = &calls[2];
      finish.int(0) == RESULT && frame_slot(finish.int(1)).is_some()
   });
   let (animated, players): (Vec<_>, Vec<_>) = finishes.partition(|calls| {
      let mut between = calls[0].index..calls[1].index;
      between.any(|at| body.slot(at) == Some(out))
   });
   if animated.len() != 1 {
      return Err(format!("{} videos finish animated", animated.len()));
   }
   let player = players.into_iter().single("finish of a video player")?;
   let children = player[1]
      .target
      .ok_or("the children of a video player go nowhere")?;
   Ok((body.site(&player[2])?, children))
}

fn bytes_of_div(ix: &CodeMap<'_>, children: usize) -> Found<usize> {
   const SMALL: usize = 256;
   let len = ix.isa.takes(2)?;
   let func = ix.function(children).filter(|func| func.size() <= SMALL);
   let steps = func
      .ok_or("the children of a video are no small function")?
      .steps();
   let moved = steps
      .iter()
      .filter(|step| matches!(step.native, Native::X86(Mnemonic::Mov)));
   let lens = moved
      .filter_map(|step| step.op.constant())
      .filter(|&(reg, _)| reg == len);
   let (_, size) = lens.single("length of the copied video root")?;
   let size = usize::try_from(size).ok();
   size
      .filter(|&size| size <= VIDEO_BOX_SPACE)
      .ok_or_else(|| format!("the video root is over {VIDEO_BOX_SPACE:#x} bytes"))
}

fn named_media_kind(ix: &CodeMap<'_>, name: &[u8]) -> Found<u8> {
   const ANCHOR: &[u8] = b"EmbedThumbnail";
   const REACH: usize = 0x40;
   let mut found = Vec::new();
   let sites = ix
      .text(ANCHOR)
      .into_iter()
      .flat_map(|hit| {
         ix.image
            .relative_references(hit.saturating_sub(0x100)..hit + 1)
      })
      .filter_map(|(field, _)| field.checked_sub(3))
      .collect::<std::collections::BTreeSet<_>>();
   for site in sites {
      let start = match ix.function(site) {
         Some(func) if func.size() <= REACH => func.start,
         Some(_) => continue,
         None => {
            let Some(before) = ix.image.read(site - REACH, REACH) else {
               continue;
            };
            let Some(pad) = before.iter().rposition(|&byte| byte == 0xCC) else {
               continue;
            };
            site - REACH + pad + 1
         },
      };
      let Some(bytes) = ix.image.read(start, site - start + REACH) else {
         continue;
      };
      let code = Decoder::with_ip(64, bytes, start as u64, DecoderOptions::NONE)
         .into_iter()
         .take_while(|insn| !insn.is_invalid())
         .collect::<Vec<_>>();
      if !code.iter().any(|insn| insn.ip() == site as u64) {
         continue;
      }
      let rip = |insn: &Instruction| {
         (insn.mnemonic() == Mnemonic::Lea && insn.is_ip_rel_memory_operand())
            .then(|| usize::try_from(insn.ip_rel_memory_address()).ok())
            .flatten()
      };
      let Some(at) = code.iter().position(|insn| rip(insn).is_some()) else {
         continue;
      };
      let [table, index, names, len, ..] = &code[at..] else {
         continue;
      };
      let (Some(table_at), Some(names_at)) = (rip(table), rip(names)) else {
         continue;
      };
      let indexed = index.mnemonic() == Mnemonic::Movzx
         && index.op1_kind() == OpKind::Memory
         && index.memory_size() == iced_x86::MemorySize::UInt8
         && index.memory_index() != Register::None
         && [index.memory_base(), index.memory_index()].contains(&table.op0_register());
      let sized = len.mnemonic() == Mnemonic::Mov
         && len.op0_kind() == OpKind::Register
         && matches!(len.op1_kind(), OpKind::Immediate32 | OpKind::Immediate8to32);
      if !indexed || !sized {
         continue;
      }
      let Ok(size) = usize::try_from(len.immediate(1)) else {
         continue;
      };
      let Some(text) = ix.image.read(names_at, size) else {
         continue;
      };
      let mut starts = Vec::new();
      let mut start = 0;
      for word in text.split(|&byte| byte == b' ') {
         starts.push((start, word));
         start += word.len() + 1;
      }
      if !starts.iter().any(|&(_, word)| word == ANCHOR) {
         continue;
      }
      let Some(offsets) = ix.image.read(table_at, starts.len()) else {
         continue;
      };
      let mut seen = offsets.to_vec();
      crate::distinct(&mut seen);
      let bijective = seen.len() == starts.len()
         && seen
            .iter()
            .zip(&starts)
            .all(|(&disp, &(start, _))| usize::from(disp) == start);
      if !bijective {
         continue;
      }
      found.extend(offsets.iter().enumerate().filter_map(|(value, &disp)| {
         let word = starts
            .iter()
            .find(|&&(start, _)| start == usize::from(disp))?
            .1;
         (word == name).then(|| u8::try_from(value).ok()).flatten()
      }));
   }
   found.into_iter().agreed("MediaKind name")
}

fn kind_of_media(ix: &CodeMap<'_>, name: &[u8], shown: &[u8]) -> Found<u8> {
   serde_media_kind(ix, name)
      .or_else(|serde| named_media_kind(ix, shown).map_err(|named| format!("{serde}; {named}")))
}

fn serde_media_kind(ix: &CodeMap<'_>, name: &[u8]) -> Found<u8> {
   let kinds = serde_shape::serializers(ix, b"MediaKind", &[])?.into_iter();
   let of_embeds = |op: Op| {
      op.address()
         .is_some_and(|(_, at)| is_read_as(ix, at, b"embed_thumbnail"))
   };
   let kind = kinds
      .map(|written| written.func)
      .filter(|func| func.has(of_embeds))
      .single("MediaKind serializer")?;
   let value = serde_shape::variant(ix, kind, name)?;
   u8::try_from(value).map_err(|_| format!("MediaKind {value:#x} does not fit a byte"))
}

fn lie_apart(size: usize, fields: &[(usize, usize)]) -> Found<()> {
   let mut fields = fields.to_vec();
   fields.sort_unstable();
   let mut free = 0;
   for (at, len) in fields {
      let end = at.checked_add(len).filter(|&end| end <= size);
      free = match end {
         Some(end) if at >= free => end,
         Some(_) => return Err(format!("the media field at {at:#x} overlaps another")),
         None => {
            return Err(format!(
               "the media field at {at:#x} leaves its {size:#x} bytes"
            ));
         },
      };
   }
   Ok(())
}

fn is_read_as(ix: &CodeMap<'_>, at: usize, text: &[u8]) -> bool {
   ix.image.read(at, text.len()) == Some(text)
}

fn is_text(ix: &CodeMap<'_>, at: Option<Val>, len: Option<Val>, text: &[u8]) -> bool {
   let Some(Val::Addr(at)) = at else {
      return false;
   };
   len == Some(Val::Imm(text.len() as u64))
      && usize::try_from(at).is_ok_and(|at| is_read_as(ix, at, text))
}

fn star_maker(ix: &CodeMap<'_>, abi: Abi) -> Found<(StarMaker, usize)> {
   const ANIMATED: &[u8] = b"media-anim-";
   let render = ix.literal(ANIMATED).one("renderer of animated media")?;
   let mut selectors = render
      .calls()
      .into_iter()
      .filter_map(|target| Some((target, format_of_accessory(ix, abi, ix.function(target)?)?)))
      .collect::<Vec<_>>();
   if selectors.is_empty() {
      selectors = dyn_selectors(ix, abi, render);
   }
   let (make, gif) = selectors
      .into_iter()
      .agreed("selectors of what sits on a GIF")?;
   Ok((StarMaker { make, gif }, render.start))
}

const MAX_SLOT: usize = 0x1000;
const MAX_WRAPPER: usize = 0x100;

fn dyn_slots(ix: &CodeMap<'_>, render: Func<'_>) -> Vec<usize> {
   let Some(code) = decode(ix, render) else {
      return Vec::new();
   };
   let mut slots = Vec::new();
   for (at, call) in code.iter().enumerate() {
      if call.flow_control() != iced_x86::FlowControl::IndirectCall {
         continue;
      }
      let mut target = if call.op0_kind() == OpKind::Register {
         call.op0_register().full_register()
      } else if call.is_ip_rel_memory_operand() {
         Register::RAX
      } else {
         continue;
      };
      for insn in code[at.saturating_sub(16)..at].iter().rev() {
         let writes = insn.op_count() > 0
            && insn.op0_kind() == OpKind::Register
            && insn.op0_register().full_register() == target;
         if flow::is_call(insn) {
            break;
         }
         if !writes {
            continue;
         }
         if insn.mnemonic() != Mnemonic::Mov || !insn.op0_register().is_gpr64() {
            break;
         }
         if insn.op1_kind() == OpKind::Register {
            target = insn.op1_register().full_register();
            continue;
         }
         if insn.op1_kind() == OpKind::Memory
            && insn.memory_index() == Register::None
            && !insn.is_ip_rel_memory_operand()
            && let Ok(slot) = usize::try_from(insn.memory_displacement64())
            && (3 * 8..=MAX_SLOT).contains(&slot)
            && slot.is_multiple_of(8)
         {
            slots.push(slot);
         }
         break;
      }
   }
   crate::distinct(&mut slots);
   slots
}

fn slots_in_vtable(ix: &CodeMap<'_>, slots: &[usize]) -> Vec<usize> {
   let Some(&last) = slots.last() else {
      return Vec::new();
   };
   let code = ix
      .image
      .segments
      .iter()
      .filter(|segment| segment.holds_code)
      .map(|segment| segment.addr..segment.addr + segment.bytes.len())
      .collect::<Vec<_>>();
   let is_made_of_code = |at: usize| code.iter().any(|range| range.contains(&at));
   let mut found = Vec::new();
   for segment in ix
      .image
      .segments
      .iter()
      .filter(|segment| !segment.holds_code)
   {
      let bytes = &segment.bytes;
      let word = |at: usize| {
         bytes
            .get(at..at + 8)
            .and_then(|word| word.try_into().ok())
            .map(usize::from_le_bytes)
      };
      let mut at = segment.addr.next_multiple_of(8) - segment.addr;
      while at + last + 8 <= bytes.len() {
         let header = (word(at), word(at + 8), word(at + 16));
         if let (Some(drop), Some(size), Some(align)) = header
            && align.is_power_of_two()
            && align <= 64
            && size < 1 << 20
            && size.is_multiple_of(align)
            && (drop == 0 || is_made_of_code(drop))
         {
            found.extend(
               slots
                  .iter()
                  .filter_map(|&slot| word(at + slot))
                  .filter(|&method| is_made_of_code(method)),
            );
         }
         at += 8;
      }
   }
   crate::distinct(&mut found);
   found
}

fn dyn_selectors(ix: &CodeMap<'_>, abi: Abi, render: Func<'_>) -> Vec<(usize, u8)> {
   let mut checked = std::collections::HashMap::new();
   let mut selectors = Vec::new();
   for method in slots_in_vtable(ix, &dyn_slots(ix, render)) {
      let Some(wrapper) = ix.function(method) else {
         continue;
      };
      if wrapper.start != method || wrapper.size() > MAX_WRAPPER {
         continue;
      }
      let [inner] = wrapper.calls()[..] else {
         continue;
      };
      let format = *checked.entry(inner).or_insert_with(|| {
         ix.function(inner)
            .and_then(|func| format_of_accessory(ix, abi, func))
      });
      if let Some(format) = format {
         selectors.push((inner, format));
      }
   }
   selectors
}

fn draws_attachment(ix: &CodeMap<'_>, animation: usize) -> Found<Renderer> {
   let render = ix
      .literal(b"media-{}")
      .filter(|func| how_it_is_called(ix, *func, animation).is_some())
      .one("what draws attached media")?;
   let is_long = how_it_is_called(ix, render, animation)
      .ok_or("attached media is drawn in another way now")?;
   Ok(Renderer {
      func: render.start,
      is_long,
   })
}

fn called_by_renderer<'ix>(
   ix: &'ix CodeMap<'ix>,
   render: usize,
) -> Found<impl Iterator<Item = Func<'ix>>> {
   const LARGEST: usize = 1024;
   let render = ix
      .function(render)
      .ok_or("no function renders attachments")?;
   let callees = render.calls().into_iter();
   let callees = callees.filter_map(|callee| ix.function(callee));
   Ok(callees.filter(|func| func.size() <= LARGEST))
}

fn wraps_clickable(ix: &CodeMap<'_>, abi: Abi, render: usize) -> Found<ClickMaker> {
   let flag = abi.reg(1);
   let sets = |insn: &Instruction| insn.op0_register().full_register() == flag;
   let loads = |insn: &Instruction| {
      matches!(insn.mnemonic(), Mnemonic::Mov | Mnemonic::Movzx)
         && insn.op1_kind() == OpKind::Memory
         && insn.memory_size().size() == 1
   };
   let inverts = |insn: &Instruction| {
      insn.mnemonic() == Mnemonic::Xor && insn.try_immediate(1).is_ok_and(|imm| imm == 1)
   };
   let wrapped = called_by_renderer(ix, render)?.filter_map(|func| {
      let code = decode(ix, func)?;
      let touching = code.iter().filter(|insn| sets(insn) || flow::is_call(insn));
      let touching = touching.collect::<Vec<_>>();
      touching.windows(3).find_map(|next| {
         let inverted = sets(next[0]) && loads(next[0]) && sets(next[1]) && inverts(next[1]);
         flow::callee(ix, next[2]).filter(|_| inverted)
      })
   });
   let func = wrapped.agreed("click wrapper of attachment media")?;
   Ok(ClickMaker { func, item: None })
}

fn captured_click(
   ix: &CodeMap<'_>,
   abi: Abi,
   render: usize,
   tail: std::ops::Range<usize>,
) -> Found<ClickMaker> {
   let clicks = called_by_renderer(ix, render)?.filter_map(|func| {
      let body = Body::new(ix, abi, func)?;
      let code = &body.code;
      let invert = code.iter().position(|insn| {
         insn.mnemonic() == Mnemonic::Xor
            && insn.op0_kind() == OpKind::Register
            && insn.op0_register().size() == 1
            && insn.try_immediate(1).is_ok_and(|imm| imm == 1)
      })?;
      let flag = code[invert].op0_register().full_register();
      let loaded = code[..invert].iter().rev().take(6).any(|insn| {
         insn.op0_kind() == OpKind::Register
            && insn.op0_register().full_register() == flag
            && insn.op1_kind() == OpKind::Memory
            && insn.memory_size().size() == 1
      });
      let flow = body.flow(ix);
      let call = flow.calls.iter().find(|call| call.index > invert)?;
      let Some(Val::Frame(captures)) = call.int(1) else {
         return None;
      };
      let target = call
         .target
         .filter(|&target| tests_captured_flag(ix, abi, target))?;
      let setup = &code[invert + 1..call.index];
      let stored = setup.iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Mov
            && insn.op0_kind() == OpKind::Memory
            && insn.memory_size().size() == 1
            && insn.op1_kind() == OpKind::Register
            && insn.op1_register().full_register() == flag
      });
      if !loaded || !stored {
         return None;
      }
      let items = captured_items(&body, invert..call.index, captures, &tail).into_iter();
      Some((target, items.agreed("captured media item").ok()?))
   });
   let (func, item) = clicks.agreed("click on captured media")?;
   Ok(ClickMaker {
      func,
      item: Some(item),
   })
}

fn captured_items(
   body: &Body,
   setup: std::ops::Range<usize>,
   captures: i64,
   tail: &std::ops::Range<usize>,
) -> Vec<usize> {
   let code = &body.code;
   let base = setup
      .clone()
      .filter(|&at| code[at].mnemonic() == Mnemonic::Lea && body.slot(at) == Some(captures))
      .map(|at| code[at].op0_register().full_register())
      .collect::<Vec<_>>();
   setup
      .clone()
      .filter_map(|at| {
         let insn = &code[at];
         if insn.mnemonic() != Mnemonic::Mov
            || insn.op0_kind() != OpKind::Memory
            || insn.op1_kind() != OpKind::Register
            || insn.memory_size().size() != 8
            || insn.memory_index() != Register::None
         {
            return None;
         }
         let word = match body.slot(at) {
            Some(slot) => slot - captures,
            None if base.contains(&insn.memory_base().full_register()) => {
               insn.memory_displacement64().cast_signed()
            },
            None => return None,
         };
         let word = usize::try_from(word).ok().filter(|&word| word < 0x40)?;
         let held = insn.op1_register().full_register();
         let reads_tail = code[setup.end..]
            .iter()
            .take_while(|insn| {
               !(insn.op0_kind() == OpKind::Register
                  && insn.op0_register().full_register() == held
                  && insn.mnemonic() != Mnemonic::Cmp)
            })
            .any(|insn| {
               insn.op1_kind() == OpKind::Memory
                  && insn.memory_base().full_register() == held
                  && usize::try_from(insn.memory_displacement64())
                     .is_ok_and(|at| tail.contains(&at))
            });
         reads_tail.then_some(word)
      })
      .collect()
}

fn tests_captured_flag(ix: &CodeMap<'_>, abi: Abi, func: usize) -> bool {
   let code = ix.func(func).ok().and_then(|func| decode(ix, func));
   let code = code.unwrap_or_default();
   let calls_near = code.iter().position(flow::is_call).unwrap_or(code.len());
   let loads_capture = |load: &Instruction| {
      load.mnemonic() == Mnemonic::Mov
         && load.op0_kind() == OpKind::Register
         && load.op0_register().is_gpr64()
         && load.op1_kind() == OpKind::Memory
         && load.memory_base() == abi.reg(1)
         && load.memory_index() == Register::None
         && load.memory_displacement64() == 0
   };
   let tests_flag = |test: &Instruction, capture: Register| {
      test.mnemonic() == Mnemonic::Cmp
         && test.op0_kind() == OpKind::Memory
         && test.memory_size().size() == 1
         && test.memory_base() == capture
         && test.memory_displacement64() == 0
         && test.try_immediate(1).is_ok_and(|imm| imm <= 1)
   };
   code[..calls_near]
      .array_windows()
      .any(|[load, test, branch]| {
         loads_capture(load)
            && tests_flag(test, load.op0_register())
            && matches!(branch.mnemonic(), Mnemonic::Jne | Mnemonic::Je)
      })
}

fn how_it_is_called(ix: &CodeMap<'_>, func: Func<'_>, animation: usize) -> Option<bool> {
   let win64 = ix.isa == Isa::X86_64 { win64: true };
   let (plain_args, play_at) = if win64 { (17, 0x68) } else { (14, 0x20) };
   let (mut plays, mut animates) = (false, false);
   for line in func.body().lines() {
      if let Some((place, value)) = line.op().compares() {
         animates |= place.size == 8 && value == u64::MAX && place.field() == Some(animation);
      }
      if let Some((_, flag)) = line.op().load() {
         plays |= flag.size == 1
            && matches!(line.step.native, Native::X86(Mnemonic::Mov))
            && line.on_stack(flag) == Some(play_at);
      }
   }
   let more = arguments_on_stack(ix, &func).filter(|_| plays && animates)?;
   let more = more.checked_sub(plain_args)?;
   (more < 2).then_some(more == 1)
}

fn format_of_accessory(ix: &CodeMap<'_>, abi: Abi, func: Func<'_>) -> Option<u8> {
   const SMALL: usize = 256;
   const OUT: Option<Val> = Some(Val::Arg(0));
   const METADATA: Option<Val> = Some(Val::Arg(2));
   const FORMAT: Option<Val> = Some(Val::Arg(4));
   const FORWARDED: [usize; 6] = [0, 1, 2, 3, 6, 7];
   if func.size() > SMALL {
      return None;
   }
   let body = Body::new(ix, abi, func)?;
   let flow = body.flow(ix);
   let skips = |test: &Compare, on: Mnemonic| {
      let branch = body.code.get(test.index + 1)?;
      (branch.mnemonic() == on).then(|| branch.near_branch_target())
   };
   let tested = |value: Option<Val>| flow.compares.iter().filter(move |test| test.value == value);
   let (format, skipped) = tested(FORMAT)
      .filter(|test| test.size == 1)
      .find_map(|test| Some((test.imm, skips(test, Mnemonic::Jne)?)))?;
   let needs_metadata =
      tested(METADATA).any(|test| test.imm.is_none() && skips(test, Mnemonic::Je) == Some(skipped));
   let forwards = flow.calls.iter().any(|call| {
      let mut passed = FORWARDED.iter().enumerate();
      passed.all(|(n, &arg)| call.int(n) == Some(Val::Arg(arg)))
   });
   let empties = flow.stores.iter().any(|store| {
      let empties = store.base == OUT && store.value == 0;
      empties && (store.disp, store.size) == (0, 8) && body.code[store.index].ip() == skipped
   });
   let format = format.filter(|_| needs_metadata && forwards && empties)?;
   u8::try_from(format).ok()
}

fn loads_text(func: &Func<'_>, text: &[u8]) -> bool {
   func.loads().any(|at| is_read_as(func.index(), at, text))
}

fn format_checks(ix: &CodeMap<'_>, abi: Abi, func: Func<'_>) -> Vec<(usize, usize)> {
   let Some(body) = Body::new(ix, abi, func) else {
      return Vec::new();
   };
   let flow = body.flow(ix);
   let checks = flow
      .calls
      .iter()
      .filter(|call| is_text(ix, call.int(2), call.int(3), GIF));
   checks
      .filter_map(|call| Some((body.site(call).ok()?, call.target?)))
      .collect()
}

const GIF: &[u8] = b"gif";

fn builds_media<'a>(
   ix: &'a CodeMap<'a>,
   abi: Abi,
   gif: &ShapeOfGif,
) -> Found<(Func<'a>, Func<'a>, usize)> {
   const SMALL: usize = 256;
   let checks = ix.literal(GIF).filter(|func| loads_text(func, GIF));
   let callers = checks.callers();
   let formats = ix.funcs(checks.iter().chain(callers.iter()).map(|func| func.start));
   let attachment = *formats
      .iter()
      .filter(|func| writes_favorite(func, gif))
      .single("building the star of an attachment")?;
   let enters_check = |op: Op| matches!(op, Op::Jump(to) if checks.starts_with(to));
   let is_test = |func: &Func<'_>| {
      let checks = checks.starts_with(func.start) || func.has(enters_check);
      checks && func.start != attachment.start && func.size() < SMALL
   };
   let tests = formats.filter(is_test);
   let lists = attachment
      .callers()
      .filter(|func| loads_text(func, b".gif"));
   let was_tested = |func: &Func<'_>| func.calls().iter().any(|&call| tests.starts_with(call));
   if !lists.iter().any(was_tested) {
      let build = lists.one("building the media list")?;
      let checks = format_checks(ix, abi, build).into_iter();
      let test = checks
         .map(|(_, target)| target)
         .agreed("animated or not, without a function of its own")?;
      return Ok((build, attachment, test));
   }
   let build = lists.filter(was_tested).one("building the media list")?;
   let called = build.calls().into_iter();
   let test = called
      .filter(|&call| tests.starts_with(call))
      .agreed("animated or not")?;
   Ok((build, attachment, test))
}

fn writes_favorite(func: &Func<'_>, gif: &ShapeOfGif) -> bool {
   let isa = func.index().isa;
   let steps = func.steps();
   let stores = steps.iter().filter_map(|step| step.op.store());
   let sizes = |base: Reg| {
      gif.size.iter().all(|&at| {
         stores
            .clone()
            .any(|(_, place)| (place.base, place.size) == (base, 4) && place.field() == Some(at))
      })
   };
   stores.clone().any(|(value, place)| {
      let is_video = place.size == 1 && place.field() == Some(gif.video);
      is_video && isa.is_zero(value) && place.base != isa.sp() && sizes(place.base)
   })
}

fn check_sites(ix: &CodeMap<'_>, abi: Abi, func: Func<'_>, test: usize) -> Vec<usize> {
   let checks = format_checks(ix, abi, func).into_iter();
   let named = checks
      .filter(|&(_, target)| target == test)
      .map(|(site, _)| site)
      .collect::<Vec<_>>();
   if !named.is_empty() {
      return named;
   }
   let steps = func.steps().into_iter();
   steps
      .filter(|step| step.op == Op::Call(test))
      .map(|step| step.at)
      .collect()
}

fn asks_if_animated(ix: &CodeMap<'_>, abi: Abi, build: Func<'_>, test: usize) -> Found<usize> {
   check_sites(ix, abi, build, test)
      .into_iter()
      .single("the builder asking whether it's animated")
}

fn embed_asks_if_animated(
   ix: &CodeMap<'_>,
   abi: Abi,
   build: Func<'_>,
   test: usize,
) -> Found<usize> {
   const WHAT: &str = "an embed asking whether it's animated";
   let called = build.calls().into_iter();
   let called = called.filter(|&callee| callee != test && callee != build.start);
   let checks = called.filter_map(|callee| {
      let func = ix.function(callee)?;
      Some((func, check_sites(ix, abi, func, test)))
   });
   let checks = checks.collect::<Vec<_>>();
   let all = checks.iter().flat_map(|(_, sites)| sites);
   all.copied().agreed(WHAT).or_else(|_| {
      let private = checks.iter().filter(|(func, _)| {
         let callers = func.callers();
         callers.iter().all(|caller| caller.start == build.start)
      });
      private.flat_map(|(_, sites)| sites).copied().agreed(WHAT)
   })
}

pub const POSTER_CONTEXT_SPACE: usize = 0x400;
pub const POSTER_SPACE: usize = 0x200;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct StarOnPoster {
   pub cover: usize,
   pub blank: usize,
   pub wrap:  usize,
   pub add:   usize,
   pub place: PlaceCalls,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PlaceCalls {
   pub copy: usize,
   pub free: usize,
}

pub fn poster(ix: &CodeMap<'_>, found: &FavoriteMedia) -> Found<StarOnPoster> {
   let video = found
      .video
      .as_ref()
      .ok_or("the video star is not located")?;
   star_on_poster(ix, Abi::of(ix.isa)?, found.draw.func, video)
}

fn star_on_poster(
   ix: &CodeMap<'_>,
   abi: Abi,
   render: usize,
   video: &StarOnVideo,
) -> Found<StarOnPoster> {
   let body = Body::at(ix, abi, render).ok_or("what draws an attachment can't be read")?;
   let flow = body.flow(ix);
   let builds = call_of_video_builder(ix, &body, &flow)?;
   let [build, push, ..] = &flow.calls[builds..] else {
      return Err("the renderer ends with the video component".to_owned());
   };
   let place = build
      .int(0)
      .filter(|&place| frame_slot(Some(place)).is_some());
   let place = place.ok_or("the video component is built outside the frame")?;
   let push = push.target.filter(|_| push.int(1) == Some(place));
   let push = push.ok_or("no node takes the video component")?;

   let builder = build.target.and_then(|at| Body::at(ix, abi, at));
   let builder = builder.ok_or("what builds a video can't be read")?;
   let builder_flow = builder.flow(ix);
   let (clones_context, context_size) = clones_context(&builder_flow)?;
   if context_size > POSTER_CONTEXT_SPACE {
      return Err(format!(
         "the accessory context takes {context_size:#x} bytes"
      ));
   }
   let returns = |insn: &Instruction| insn.mnemonic() == Mnemonic::Ret;
   let end = builder
      .code
      .iter()
      .rposition(returns)
      .ok_or("what builds a video has no end")?;
   let mut before_end = builder_flow.calls.iter().rev();
   let wrapper = before_end.find(|call| call.index < end);
   let wrapper = wrapper.and_then(|call| call.target);
   let wrapper = wrapper.ok_or("what builds a video puts nothing around it")?;
   let (keyed, vtable) = component_with_key(ix, abi, wrapper)?;
   let keying = ix.function(keyed).map(|func| func.calls());
   let shared = keying.and_then(|calls| calls.first().copied());
   let shared = shared.ok_or("the keyed component is made without a call")?;
   let cover = cover_with_play(ix, abi, (&body, &flow), shared)?;
   let wrap = component_of_node(ix, abi, keyed)?;
   let blank = makes_node(ix, render)?;
   component_fits(ix, push)?;
   Ok(StarOnPoster {
      cover,
      blank,
      wrap,
      add: push,
      place: PlaceCalls {
         copy: clones_context,
         free: drops_context(ix, vtable, video.place.at)?,
      },
   })
}

fn picks_video(test: &[Instruction]) -> bool {
   const VIDEO: u8 = 4;
   const AL: Register = Register::AL;
   let [compare, set, merge, skip] = test else {
      return false;
   };
   let mnemonics = [compare, set, merge, skip].map(Instruction::mnemonic);
   let ([AL, other] | [other, AL]) = [merge.op0_register(), merge.op1_register()] else {
      return false;
   };
   let compared = compare.op0_register();
   mnemonics == [Mnemonic::Cmp, Mnemonic::Sete, Mnemonic::Or, Mnemonic::Je]
      && (compare.op1_kind(), compare.immediate8()) == (OpKind::Immediate8, VIDEO)
      && set.op0_register() == AL
      && ![AL, Register::None].contains(&other)
      && ![AL, other].contains(&compared)
}

fn call_of_video_builder(ix: &CodeMap<'_>, body: &Body, flow: &Flow) -> Found<usize> {
   const TEST: usize = 4;
   const REACH: usize = 80;
   let creators = ix.literal(b"media-{}-{}");
   let tests = body.code.windows(TEST).enumerate();
   let picked = tests.filter(|(_, test)| picks_video(test));
   let builders = picked.filter_map(|(at, _)| {
      let from = at + TEST;
      let mut arm = body.code[from..].iter().take(REACH);
      let end = arm.position(|insn| matches!(insn.mnemonic(), Mnemonic::Ret | Mnemonic::Jmp));
      let arm = from..from + end.unwrap_or(REACH);
      flow.calls.iter().position(|call| {
         let creates = call
            .target
            .is_some_and(|target| creators.starts_with(target));
         creates && arm.contains(&call.index)
      })
   });
   builders.agreed("video builder call")
}

fn cover_with_play(
   ix: &CodeMap<'_>,
   abi: Abi,
   (body, flow): (&Body, &Flow),
   shared: usize,
) -> Found<usize> {
   let within = |body: &Body, flow: &Flow| cover(body, flow, id_of_cover(ix, abi, flow, shared)?);
   within(body, flow).or_else(|inline| {
      let is_called = |func: &Func<'_>| {
         let mut calls = flow.calls.iter();
         calls.any(|call| call.target == Some(func.start))
      };
      let helpers = ix.text_users(COVER_WITH_PLAY).filter(is_called).into_iter();
      let covers = helpers.filter_map(|helper| {
         let body = Body::new(ix, abi, helper)?;
         within(&body, &body.flow(ix)).ok()
      });
      match covers.settled()[..] {
         [] => Err(inline),
         [cover] => Ok(cover),
         ref covers => Err(format!("{} helpers make a play cover", covers.len())),
      }
   })
}

const COVER_WITH_PLAY: &[u8] = b"attachment-play-cover";

fn id_of_cover(ix: &CodeMap<'_>, abi: Abi, flow: &Flow, shared: usize) -> Found<usize> {
   let fourth = abi.reg(3);
   let mentions = |insn: &Instruction| {
      let mut operands = 0..insn.op_count();
      operands.any(|op| insn.op_register(op).full_register() == fourth)
   };
   let id_made_by = |maker: usize| {
      let maker = ix.function(maker)?;
      let code = decode(ix, maker)?;
      let head = &code[..code.iter().position(flow::is_call)?];
      let takes_three = !head.iter().any(mentions);
      let made = maker.calls().iter().position(|&call| call == shared);
      made.filter(|_| takes_three)
   };
   let calls = flow.calls.iter().enumerate();
   let named = calls.filter(|(_, call)| is_text(ix, call.int(1), call.int(2), COVER_WITH_PLAY));
   let ids = named
      .filter_map(|(at, call)| Some((id_made_by(call.target?)?, at)))
      .collect::<Vec<_>>();
   let made = |nth: usize| {
      let ids = ids.iter().filter(|&&(made, _)| made == nth);
      ids.map(|&(_, at)| at).agreed("play cover id")
   };
   made(0).or_else(|err| made(1).map_err(|_| err))
}

fn cover(body: &Body, flow: &Flow, id: usize) -> Found<usize> {
   let handle = |value: Option<Val>| value.filter(|value| matches!(value, Val::Ret(_)));
   let named = &flow.calls[id];
   let node = handle(named.int(0)).ok_or("no node is behind the play cover")?;
   let adds = flow.calls[id + 1..].iter().filter(|call| {
      let child = handle(call.int(1));
      call.int(0) == Some(node) && child.is_some_and(|child| child != node)
   });
   let adds = adds.collect::<Vec<_>>();
   let counts = adds.iter().filter_map(|add| add.target).tally();
   let mut repeated = counts.iter().take_while(|&&(count, _)| count >= 2);
   let last = match (repeated.next(), repeated.count()) {
      (None, _) => adds.last().copied(),
      (Some(&(_, adder)), 0) => {
         let mut adds = adds.iter().rev().copied();
         adds.find(|add| add.target == Some(adder))
      },
      (_, more) => return Err(format!("{} functions fill the play cover", more + 1)),
   };
   body.site(last.unwrap_or(named))
}

fn makes_node(ix: &CodeMap<'_>, render: usize) -> Found<usize> {
   const NEAR: usize = 3;
   let this = ix.isa.takes(0)?;
   let render = ix
      .function(render)
      .ok_or("no function renders attachments")?;
   let steps = render.steps();
   let mut calls = BTreeMap::<usize, Vec<bool>>::new();
   for (at, step) in steps.iter().enumerate() {
      if let Some(callee) = step.op.callee() {
         let near = &steps[at.saturating_sub(NEAR)..at];
         let takes_this = newest_write(near, this).is_some();
         calls.entry(callee).or_default().push(takes_this);
      }
   }
   let bare = calls
      .iter()
      .filter(|(_, takes)| takes.len() >= 2 && !takes.contains(&true));
   bare
      .map(|(&callee, _)| callee)
      .filter(|&callee| pooled(ix, callee))
      .single("node constructor")
}

fn pooled(ix: &CodeMap<'_>, func: usize) -> bool {
   const THUNKS: usize = 4;
   let frames = |step: &Step| {
      matches!(step.native, Native::X86(Mnemonic::Push | Mnemonic::Pop))
         || matches!(step.op, Op::Move { src, .. } if src == ix.isa.sp())
   };
   let tail = |&thunk: &usize| {
      let head = ix.func(thunk).ok()?.head(4);
      let jump = head
         .iter()
         .position(|step| matches!(step.op, Op::Jump(_)))?;
      head[jump]
         .op
         .goes_to()
         .filter(|_| head[..jump].iter().all(frames))
   };
   let jumped = std::iter::successors(Some(func), tail).take(THUNKS + 1);
   let Some(func) = jumped.last().and_then(|func| ix.func(func).ok()) else {
      return false;
   };
   let head = func.head(24);
   let mut after_call = head.iter().skip_while(|step| step.op.callee().is_none());
   let tested = after_call.nth(1);
   header::needs_no_argument(ix, func.start)
      && tested.is_some_and(|step| matches!(step.native, Native::X86(Mnemonic::Test)))
}

fn clones_context(flow: &Flow) -> Found<(usize, usize)> {
   let mut clones = flow.calls.iter().filter(|call| {
      let from = call.int(1);
      frame_slot(call.int(0)).is_some() && matches!(from, Some(Val::Arg(_) | Val::Ret(_)))
   });
   let copied = clones.find_map(|call| {
      let mut later = flow.copies.iter().filter(|copy| copy.index > call.index);
      let size = later.find_map(|copy| {
         match copy.len {
            Some(Val::Imm(len)) if copy.src == call.int(0) => usize::try_from(len).ok(),
            _ => None,
         }
      });
      call.target.zip(size)
   });
   copied.ok_or_else(|| "the video builder clones no accessory context".to_owned())
}

fn component_with_key(ix: &CodeMap<'_>, abi: Abi, wrapper: usize) -> Found<(usize, usize)> {
   const VTABLE: usize = 4;
   let body = Body::at(ix, abi, wrapper).ok_or("what goes around a component can't be read")?;
   let calls = body.flow(ix).calls;
   let mut keyed = calls.iter().filter_map(|call| {
      match call.int(VTABLE) {
         Some(Val::Addr(vtable)) => call.target.zip(usize::try_from(vtable).ok()),
         _ => None,
      }
   });
   keyed
      .next()
      .ok_or_else(|| "the component wrapper hands over no closure".to_owned())
}

fn calls_that_return(func: Func<'_>) -> Vec<usize> {
   let steps = func.steps();
   let last = steps.iter().rposition(|step| step.op == Op::Ret);
   let end = last.map_or(func.end, |at| steps[at].at);
   let calls = func.calls_near().into_iter();
   let returning = calls.take_while(|&(site, _)| site < end);
   returning.map(|(_, callee)| callee).collect()
}

fn component_of_node(ix: &CodeMap<'_>, abi: Abi, keyed: usize) -> Found<usize> {
   const NODE_ALIGN: Option<Val> = Some(Val::Imm(8));
   let calls = ix.function(keyed).map_or_else(Vec::new, calls_that_return);
   let [key, .., element] = calls[..] else {
      return Err("the keyed component makes fewer than two calls".to_owned());
   };
   let boxes_node = |boxer: usize| {
      let calls = Body::at(ix, abi, boxer).map(|body| body.flow(ix).calls);
      let calls = calls.unwrap_or_default();
      calls.iter().any(|call| call.int(0) == NODE_ALIGN)
   };
   let is_twin = |func: &Func<'_>| {
      let calls = calls_that_return(*func).into_iter().settled();
      let mut others = calls.iter().filter(|&&call| call != key && call != element);
      calls.len() == 3
         && [key, element].iter().all(|call| calls.contains(call))
         && others.next().is_some_and(|&boxer| boxes_node(boxer))
   };
   let twins = ix.funcs(ix.call_sites(element));
   let twins = twins
      .filter(|func| func.start != keyed && is_twin(func))
      .starts();
   let nearest = twins.into_iter().min_by_key(|start| start.abs_diff(keyed));
   nearest.ok_or_else(|| "no constructor boxes a node like the keyed component".to_owned())
}

fn drops_context(ix: &CodeMap<'_>, vtable: usize, context: usize) -> Found<usize> {
   const RBP: Reg = 5;
   let this = ix.isa.takes(0)?;
   let drop = ix.vtable(vtable).and_then(|table| ix.function(table.drop));
   let steps = drop.ok_or("nothing drops the video closure")?.steps();
   let drops = steps.windows(2).filter_map(|pair| {
      let Op::Offset { reg, base, disp } = pair[0].op else {
         return None;
      };
      let on_closure = reg == this && ![ix.isa.sp(), RBP].contains(&base);
      let is_context = on_closure && usize::try_from(disp) == Ok(context);
      pair[1].op.callee().filter(|_| is_context)
   });
   drops.agreed("drop of the accessory context")
}

fn component_fits(ix: &CodeMap<'_>, push: usize) -> Found<()> {
   const SIZES: std::ops::RangeInclusive<usize> = 0x20..=POSTER_SPACE;
   let push = ix.function(push).ok_or("no function pushes components")?;
   let callee = push.calls().first().and_then(|&callee| ix.function(callee));
   let body = callee.ok_or("a pushed component goes nowhere")?.body();
   let copied = body.copies(ix).next();
   if copied.is_some_and(|copy| SIZES.contains(&copy.len)) {
      Ok(())
   } else {
      Err("nothing tells the size of a component element".to_owned())
   }
}

fn string_constructor(ix: &CodeMap<'_>, abi: Abi, attachment: Func<'_>) -> Found<usize> {
   let body = Body::new(ix, abi, attachment).ok_or("the favorite builder is unreadable")?;
   let calls = body.flow(ix).calls;
   let copies = |target: usize| {
      calls.iter().any(|call| {
         call.target == Some(target)
            && frame_slot(call.int(0)).is_some()
            && [1, 2].iter().all(|&n| call.int(n) == Some(Val::Arg(n)))
      })
   };
   let direct = calls_that_return(attachment);
   let callees = direct.iter().filter_map(|&callee| ix.function(callee));
   let indirect = callees.flat_map(calls_that_return);
   let calls = indirect.chain(direct.iter().copied()).collect::<Vec<_>>();
   let twice = direct.into_iter().filter(|&callee| {
      let times = calls.iter().filter(|&&call| call == callee).count();
      times == 2 && copies(callee)
   });
   twice.agreed("String constructor called twice")
}

fn bytes_per_item(ix: &CodeMap<'_>, abi: Abi, build: Func<'_>) -> Found<usize> {
   const SMALLEST: u32 = 128;
   const VEC_HELPER: usize = 160;
   let is_arg = |reg: Reg| {
      let mut args = abi.regs().iter();
      args.any(|arg| arg.number() == usize::from(reg))
   };
   let strides = |func: Func<'_>| {
      let passed = func.steps().into_iter();
      let passed = passed.filter_map(|step| step.op.constant());
      let passed = passed.filter(|&(reg, _)| is_arg(reg)).collect::<Vec<_>>();
      let code = decode(ix, func).unwrap_or_default().into_iter();
      let factors = code.filter(|insn| {
         let by_constant = matches!(
            insn.op2_kind(),
            OpKind::Immediate32 | OpKind::Immediate32to64
         );
         by_constant && insn.mnemonic() == Mnemonic::Imul
      });
      let sizes = factors
         .map(|insn| insn.immediate32())
         .filter(|&size| size > SMALLEST);
      let sizes = sizes.filter(|&size| passed.iter().any(|&(_, value)| value == size.into()));
      sizes.map(|size| size as usize).collect::<Vec<_>>()
   };
   let helpers = build
      .calls()
      .into_iter()
      .filter_map(|callee| ix.function(callee));
   let mut sizes = helpers
      .filter(|func| func.size() <= VEC_HELPER)
      .flat_map(strides)
      .collect::<Vec<_>>();
   if sizes.is_empty() {
      sizes = strides(build);
   }
   sizes.into_iter().agreed("stride of the media list")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn fields_share_no_byte_and_stay_inside() {
      let touching = [(24, 8), (0, 24)];
      let overlapping = [(0, 24), (16, 8)];
      let too_long = [(24, 9)];
      let wrapping = [(usize::MAX - 3, 8)];
      assert_eq!(lie_apart(32, &touching), Ok(()));
      for (size, fields) in [
         (32, &overlapping[..]),
         (32, &too_long),
         (usize::MAX, &wrapping),
      ] {
         assert!(lie_apart(size, fields).is_err(), "{fields:x?}");
      }
   }

   #[test]
   fn a_gif_favorite_ends_behind_its_last_field() {
      let size = |fields, gif_src| ShapeOfGif::new(fields, gif_src).map(|gif| gif.bytes).ok();
      assert_eq!(size([0, 24, 48, 52, 56], None), Some(64));
      assert_eq!(size([0, 24, 72, 76, 80], Some(48)), Some(88));
      assert_eq!(size([0, 16, 48, 52, 56], None), None);
      assert_eq!(size([0, 24, 48, 52, 56], Some(40)), None);
   }
}
