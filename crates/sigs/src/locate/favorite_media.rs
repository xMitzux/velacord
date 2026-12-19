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
   Flow,
   Val,
   decode,
};
use crate::{
   Found,
   index::{
      Func,
      Index,
      Isa,
      Native,
      Op,
      Reg,
   },
   locate::{
      self,
      debug_layout,
      header,
      serde_layout,
   },
   only,
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct FavoriteMedia {
   pub build:               usize,
   pub string_from_slice:   Option<usize>,
   pub accessory:           usize,
   pub gif_format:          u8,
   pub animated_call:       usize,
   pub embed_animated_call: usize,
   pub render:              usize,
   #[serde(default)]
   pub render_extra:        bool,
   pub clickable:           usize,
   #[serde(default)]
   pub click_item:          Option<usize>,
   pub animation:           usize,
   pub item_size:           usize,
   pub url:                 usize,
   pub favorite:            usize,
   pub width:               usize,
   pub height:              usize,
   pub kind:                usize,
   pub image_kind:          u8,
   pub gif:                 GifLayout,
   pub video:               Option<VideoStar>,
   pub poster:              Option<PosterStar>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct GifLayout {
   pub url:     usize,
   pub src:     usize,
   pub width:   usize,
   pub height:  usize,
   pub video:   usize,
   pub size:    usize,
   #[serde(default)]
   pub gif_src: Option<usize>,
}

pub const GIF_CAP: usize = 0x80;

impl GifLayout {
   fn new([url, src, width, height, video]: [usize; 5], gif_src: Option<usize>) -> Found<Self> {
      let mut fields = vec![(url, 24), (src, 24), (width, 4), (height, 4), (video, 1)];
      fields.extend(gif_src.map(|at| (at, 24)));
      let size = fields
         .iter()
         .map(|&(at, len)| at + len)
         .max()
         .unwrap_or_default()
         .next_multiple_of(8);
      validate_ranges(size, &mut fields)?;
      if size > GIF_CAP {
         return Err(format!("GifFavorite is {size:#x} bytes"));
      }
      Ok(Self {
         url,
         src,
         width,
         height,
         video,
         size,
         gif_src,
      })
   }
}

struct ItemFields {
   url:       usize,
   favorite:  usize,
   kind:      usize,
   animation: usize,
   width:     usize,
   height:    usize,
   gif:       GifLayout,
}

fn serde_fields(ix: &Index<'_>) -> Found<ItemFields> {
   let fields = serde_layout::serializer(ix, b"MediaItem", &[
      b"url",
      b"kind",
      b"playable",
      b"gif_favorite",
   ])?
   .steps();
   let field = |name: &[u8]| serde_layout::offset(ix, &fields, name);
   let names: [&[u8]; 5] = [b"url", b"src", b"width", b"height", b"video"];
   let gif_fields = serde_layout::serializer(ix, b"GifFavorite", &names)?.steps();
   let mut offsets = [0; 5];
   for (offset, name) in offsets.iter_mut().zip(names) {
      *offset = serde_layout::offset(ix, &gif_fields, name)?;
   }
   let found = ItemFields {
      url:       field(b"url")?,
      favorite:  field(b"gif_favorite")?,
      kind:      field(b"kind")?,
      animation: field(b"animation")?,
      width:     field(b"width")?,
      height:    field(b"height")?,
      gif:       GifLayout::new(offsets, None)?,
   };
   let string = serde_layout::field_serializer(ix, &gif_fields, b"url")?;
   if serde_layout::field_serializer(ix, &fields, b"url")? != string
      || serde_layout::field_serializer(ix, &gif_fields, b"src")? != string
      || !serde_layout::serializes_string(ix, string)?
   {
      return Err("MediaItem and GifFavorite URLs are not one String layout".to_owned());
   }
   if !fields.windows(4).any(|window| {
      matches!(window[0].op, Op::Load { reg, offset, size: 8, .. }
         if usize::try_from(offset).ok() == Some(found.favorite)
            && window[1..].iter().any(|s| matches!(s.op,
               Op::Cmp { reg: compared, value: u64::MAX } if compared == reg)))
   }) {
      return Err("MediaItem optional String niche changed".to_owned());
   }
   Ok(found)
}

pub fn gif_debug_layout(ix: &Index<'_>) -> Found<debug_layout::Layout> {
   let gif = debug_layout::layout(ix, b"GifFavorite")?;
   let fmt = |name: &[u8]| -> Found<usize> {
      let vtable = gif.field(name)?.vtable;
      ix.image
         .read_usize(vtable + 3 * size_of::<usize>())
         .ok_or_else(|| {
            format!(
               "GifFavorite {} has no Debug vtable",
               String::from_utf8_lossy(name)
            )
         })
   };
   let string = fmt(b"url")?;
   if fmt(b"src")? != string || fmt(b"width")? == string || fmt(b"video")? == string {
      return Err("GifFavorite url and src are not one String layout".to_owned());
   }
   Ok(gif)
}

fn debug_fields(ix: &Index<'_>) -> Found<ItemFields> {
   let media = debug_layout::layout(ix, b"MediaItem")?;
   let gif = gif_debug_layout(ix)?;
   let fmt = |field: debug_layout::Field| {
      ix.image
         .read_usize(field.vtable + 3 * size_of::<usize>())
         .ok_or_else(|| "MediaItem has a field without a Debug vtable".to_owned())
   };
   let string = fmt(gif.field(b"url")?)?;
   if fmt(media.field(b"url")?)? != string || fmt(media.field(b"gif_favorite")?)? == string {
      return Err("MediaItem and GifFavorite URLs are not one String layout".to_owned());
   }
   let mut offsets = [0; 5];
   for (offset, name) in
      offsets
         .iter_mut()
         .zip([b"url".as_slice(), b"src", b"width", b"height", b"video"])
   {
      *offset = gif.offset(name)?;
   }
   Ok(ItemFields {
      url:       media.offset(b"url")?,
      favorite:  media.offset(b"gif_favorite")?,
      kind:      media.offset(b"kind")?,
      animation: media.offset(b"animation")?,
      width:     media.offset(b"width")?,
      height:    media.offset(b"height")?,
      gif:       GifLayout::new(offsets, gif.offset(b"gif_src").ok())?,
   })
}

pub fn favorite_media(ix: &Index<'_>) -> Found<FavoriteMedia> {
   let abi = Abi::of(ix.isa)?;
   let ItemFields {
      url,
      favorite,
      kind,
      animation,
      width,
      height,
      gif,
   } = serde_fields(ix)
      .or_else(|serde| debug_fields(ix).map_err(|debug| format!("{serde}; {debug}")))
      .or_else(|named| unnamed::fields(ix, abi).map_err(|err| format!("{named}; {err}")))?;

   let (build, attachment, test) = media_builder(ix, abi, &gif)?;
   let string_from_slice = string_constructor(ix, abi, attachment).ok();
   let animated_call = animated_check(ix, abi, build, test)?;
   let embed_animated_call = embed_animated_check(ix, abi, build, test)?;
   let (accessory, gif_format, animated) = accessory_selector(ix, abi)?;
   let video = video_star(ix, abi, accessory, animated).ok();
   let (render, render_extra) = attachment_renderer(ix, animation)?;
   let poster = video
      .as_ref()
      .and_then(|video| poster_star(ix, abi, render, video).ok());
   let item_size = item_stride(ix, abi, build)?;
   let (clickable, click_item) = match clickable_wrapper(ix, abi, render) {
      Ok(wrapper) => (wrapper, None),
      Err(wrapper) => {
         let (click, item) = captured_click(ix, abi, render, favorite..item_size)
            .map_err(|captured| format!("{wrapper}; {captured}"))?;
         (click, Some(item))
      },
   };
   let image_kind = media_kind(ix, b"image", b"Image")?;
   validate_ranges(item_size, &mut [
      (url, 24),
      (favorite, gif.size),
      (width, 8),
      (height, 8),
      (kind, 1),
      (animation, 24),
   ])?;
   Ok(FavoriteMedia {
      build: build.start,
      string_from_slice,
      accessory,
      gif_format,
      animated_call,
      embed_animated_call,
      render,
      render_extra,
      clickable,
      click_item,
      animation,
      item_size,
      url,
      favorite,
      width,
      height,
      kind,
      image_kind,
      gif,
      video,
      poster,
   })
}

pub const VIDEO_DIV_CAP: usize = 0x200;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct VideoStar {
   pub render:       usize,
   pub finish:       usize,
   pub children:     usize,
   pub div_size:     usize,
   pub context:      usize,
   pub no_accessory: u32,
   pub favorite:     usize,
   pub id:           usize,
   pub src:          usize,
   pub size:         usize,
}

const SRET: usize = 0;
const COMPONENT: usize = 1;

fn video_star(ix: &Index<'_>, abi: Abi, accessory: usize, animated: usize) -> Found<VideoStar> {
   let sites = ix
      .call_sites(accessory)
      .into_iter()
      .filter_map(|site| Some((ix.function(site)?.start, site)))
      .filter(|&(start, _)| start != animated)
      .collect();
   let (render, select) = only(sites, "video accessory callers")?;
   let body = Body::at(ix, abi, render).ok_or("video render is unreadable")?;
   let flow = body.flow(ix);
   let call = flow
      .calls
      .iter()
      .find(|c| body.code[c.index].ip() == select as u64)
      .ok_or("video accessory call is not an instruction")?;
   let field_addr = |n| {
      match call.int(n) {
         Some(Val::FieldAddr(COMPONENT, at)) => Some(at),
         _ => None,
      }
   };
   let context = field_addr(1).ok_or("video accessory has no context")?;
   let favorite = field_addr(2).ok_or("video accessory has no metadata")?;
   let Some(Val::Frame(out)) = call.int(0) else {
      return Err("video accessory has no slot".to_owned());
   };
   let Some(Val::Field(COMPONENT, id)) = call.int(3) else {
      return Err("video accessory id is not a field".to_owned());
   };
   let no_accessory = flow
      .compares
      .iter()
      .find(|c| c.value == Some(Val::Field(COMPONENT, context)))
      .and_then(|c| u32::try_from(c.imm?).ok())
      .ok_or("video render does not test its context")?;
   let (finish, children) = player_finish(&body, &flow, out)?;
   let (src, size) = media_args(&flow, id)?;
   Ok(VideoStar {
      render,
      finish,
      children,
      div_size: div_size(ix, children)?,
      context: at_offset(context)?,
      no_accessory,
      favorite: at_offset(favorite)?,
      id: at_offset(id)?,
      src,
      size,
   })
}

fn at_usize(value: u64) -> Found<usize> {
   usize::try_from(value).map_err(|_| format!("{value:#x} is out of range"))
}

fn at_offset(value: i64) -> Found<usize> {
   usize::try_from(value).map_err(|_| format!("{value:#x} is not a field offset"))
}

fn media_args(flow: &Flow, id: i64) -> Found<(usize, usize)> {
   let field = |v: Option<Val>| {
      match v {
         Some(Val::Field(COMPONENT, at)) => Some(at),
         _ => None,
      }
   };
   let sized = |c: &flow::Call| {
      c.floats()
         .windows(3)
         .filter_map(|w| {
            let width = field(w[0])?;
            (field(w[1]) == Some(width + 4) && field(w[2]) == Some(width + 8)).then_some(width)
         })
         .collect::<Vec<_>>()
   };
   let size = only(flow.calls.iter().flat_map(sized).collect(), "video sizes")?;
   let src = flow
      .calls
      .iter()
      .filter(|c| sized(c).contains(&size))
      .flat_map(|c| c.ints().windows(2))
      .filter_map(|w| {
         let (ptr, len) = (field(w[0])?, field(w[1])?);
         (len == ptr + 8 && id != len)
            .then(|| ptr.checked_sub(8))
            .flatten()
      })
      .collect();
   Ok((at_offset(only(src, "video sources")?)?, at_offset(size)?))
}

fn player_finish(body: &Body, flow: &Flow, out: i64) -> Found<(usize, usize)> {
   let mut player = Vec::new();
   let mut animated = 0;
   for (at, call) in flow.calls.iter().enumerate() {
      if call.int(0) != Some(Val::Arg(SRET)) || !matches!(call.int(1), Some(Val::Frame(_))) {
         continue;
      }
      let (Some(earlier), Some(last)) = (
         at.checked_sub(2).and_then(|n| flow.calls.get(n)),
         at.checked_sub(1).and_then(|n| flow.calls.get(n)),
      ) else {
         continue;
      };
      if (earlier.index..last.index).any(|n| body.slot(n) == Some(out)) {
         animated += 1;
      } else {
         player.push((body.code[call.index].ip(), last.target));
      }
   }
   if animated != 1 {
      return Err(format!("{animated} animated video finishes"));
   }
   let (finish, children) = crate::one("video player finish", &player)?;
   Ok((
      at_usize(finish)?,
      children.ok_or("video children call has no target")?,
   ))
}

fn div_size(ix: &Index<'_>, children: usize) -> Found<usize> {
   let len = ix.isa.arg(2).ok_or("no third argument register")?;
   let sizes = ix
      .function(children)
      .filter(|func| func.size() <= 256)
      .ok_or("video children is not a small function")?
      .steps()
      .iter()
      .filter_map(|s| {
         match s.op {
            Op::Imm { reg, value }
               if reg == len && matches!(s.native, Native::X86(Mnemonic::Mov)) =>
            {
               usize::try_from(value).ok()
            },
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   match sizes[..] {
      [size] if size <= VIDEO_DIV_CAP => Ok(size),
      _ => Err(format!("video root copies {sizes:?} bytes")),
   }
}

fn named_media_kind(ix: &Index<'_>, name: &[u8]) -> Found<u8> {
   const ANCHOR: &[u8] = b"EmbedThumbnail";
   let mut found = Vec::new();
   const REACH: usize = 0x40;
   let sites = ix
      .text(ANCHOR)
      .into_iter()
      .flat_map(|hit| ix.image.rip_refs(hit.saturating_sub(0x100)..hit + 1))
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
      seen.sort_unstable();
      seen.dedup();
      let bijective = seen.len() == starts.len()
         && seen
            .iter()
            .zip(&starts)
            .all(|(&offset, &(start, _))| usize::from(offset) == start);
      if !bijective {
         continue;
      }
      found.extend(offsets.iter().enumerate().filter_map(|(value, &offset)| {
         let word = starts
            .iter()
            .find(|&&(start, _)| start == usize::from(offset))?
            .1;
         (word == name).then(|| u8::try_from(value).ok()).flatten()
      }));
   }
   only(found, "MediaKind names")
}

fn media_kind(ix: &Index<'_>, name: &[u8], shown: &[u8]) -> Found<u8> {
   serde_media_kind(ix, name)
      .or_else(|serde| named_media_kind(ix, shown).map_err(|named| format!("{serde}; {named}")))
}

fn serde_media_kind(ix: &Index<'_>, name: &[u8]) -> Found<u8> {
   let kinds = serde_layout::serializers(ix, b"MediaKind", &[])?
      .into_iter()
      .filter(|func| {
         func.steps().iter().any(|s| {
            matches!(s.op, Op::Addr { target, .. }
               if ix.image.read(target, 15) == Some(b"embed_thumbnail"))
         })
      })
      .collect::<Vec<_>>();
   let value = serde_layout::variant(ix, crate::one("MediaKind serializer", &kinds)?, name)?;
   u8::try_from(value).map_err(|_| format!("MediaKind discriminant {value} is not a byte"))
}

fn validate_ranges(size: usize, ranges: &mut [(usize, usize)]) -> Found<()> {
   ranges.sort_unstable_by_key(|&(start, _)| start);
   let mut end = 0;
   for &(start, len) in ranges.iter() {
      if start < end {
         return Err("media fields overlap".to_owned());
      }
      end = start
         .checked_add(len)
         .filter(|&end| end <= size)
         .ok_or("media fields extend outside their allocation")?;
   }
   Ok(())
}

fn accessory_selector(ix: &Index<'_>, abi: Abi) -> Found<(usize, u8, usize)> {
   let render = ix.literal(b"media-anim-").one("animated media renderer")?;
   let mut selectors = render
      .calls()
      .into_iter()
      .filter_map(|target| Some((target, accessory_format(ix, abi, ix.function(target)?)?)))
      .collect::<Vec<_>>();
   if selectors.is_empty() {
      selectors = dyn_selectors(ix, abi, render);
   }
   let (target, format) = only(selectors, "GIF accessory selectors")?;
   Ok((target, format, render.start))
}

const MAX_SLOT: usize = 0x1000;
const MAX_WRAPPER: usize = 0x100;

fn dyn_slots(ix: &Index<'_>, render: Func<'_>) -> Vec<usize> {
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
   slots.sort_unstable();
   slots.dedup();
   slots
}

fn vtable_slots(ix: &Index<'_>, slots: &[usize]) -> Vec<usize> {
   let Some(&last) = slots.last() else {
      return Vec::new();
   };
   let code = ix
      .image
      .segments
      .iter()
      .filter(|segment| segment.executable)
      .map(|segment| segment.addr..segment.addr + segment.bytes.len())
      .collect::<Vec<_>>();
   let is_code = |at: usize| code.iter().any(|range| range.contains(&at));
   let mut found = Vec::new();
   for segment in ix
      .image
      .segments
      .iter()
      .filter(|segment| !segment.executable)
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
            && (drop == 0 || is_code(drop))
         {
            found.extend(
               slots
                  .iter()
                  .filter_map(|&slot| word(at + slot))
                  .filter(|&method| is_code(method)),
            );
         }
         at += 8;
      }
   }
   found.sort_unstable();
   found.dedup();
   found
}

fn dyn_selectors(ix: &Index<'_>, abi: Abi, render: Func<'_>) -> Vec<(usize, u8)> {
   let mut checked = std::collections::HashMap::new();
   let mut selectors = Vec::new();
   for method in vtable_slots(ix, &dyn_slots(ix, render)) {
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
            .and_then(|func| accessory_format(ix, abi, func))
      });
      if let Some(format) = format {
         selectors.push((inner, format));
      }
   }
   selectors
}

fn attachment_renderer(ix: &Index<'_>, animation: usize) -> Found<(usize, bool)> {
   let render = ix
      .literal(b"media-{}")
      .filter(|func| renderer_abi(ix, *func, animation).is_some())
      .one("attachment media renderer")?;
   let extra = renderer_abi(ix, render, animation).ok_or("attachment media renderer changed")?;
   Ok((render.start, extra))
}

fn clickable_wrapper(ix: &Index<'_>, abi: Abi, render: usize) -> Found<usize> {
   let flag = abi.reg(1);
   let writes = |insn: &Instruction| {
      insn.op0_kind() == OpKind::Register && insn.op0_register().full_register() == flag
   };
   let render = ix
      .function(render)
      .ok_or("attachment renderer is not a function")?;
   let found = render
      .calls()
      .into_iter()
      .filter_map(|callee| {
         let code = ix
            .function(callee)
            .filter(|func| func.size() <= 1024)
            .and_then(|func| decode(ix, func))?;
         code.iter().enumerate().find_map(|(at, load)| {
            let loads_byte = writes(load)
               && load.op1_kind() == OpKind::Memory
               && load.memory_size().size() == 1
               && matches!(load.mnemonic(), Mnemonic::Mov | Mnemonic::Movzx);
            if !loads_byte {
               return None;
            }
            let rest = &code[at + 1..];
            let invert = rest.iter().position(|i| writes(i) || flow::is_call(i))?;
            let inverts = rest[invert].mnemonic() == Mnemonic::Xor
               && writes(&rest[invert])
               && rest[invert].try_immediate(1).is_ok_and(|imm| imm == 1);
            if !inverts {
               return None;
            }
            let rest = &rest[invert + 1..];
            let call = rest.iter().position(|i| writes(i) || flow::is_call(i))?;
            flow::callee(ix, &rest[call])
         })
      })
      .collect();
   only(found, "attachment media click wrappers")
}

fn captured_click(
   ix: &Index<'_>,
   abi: Abi,
   render: usize,
   tail: std::ops::Range<usize>,
) -> Found<(usize, usize)> {
   let render = ix
      .function(render)
      .ok_or("attachment renderer is not a function")?;
   let found = render
      .calls()
      .into_iter()
      .filter_map(|callee| {
         let func = ix.function(callee).filter(|func| func.size() <= 1024)?;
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
         let target = call.target.filter(|&target| tests_captured_flag(ix, abi, target))?;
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
         let item = only(
            captured_items(&body, invert..call.index, captures, &tail),
            "captured media items",
         )
         .ok()?;
         Some((target, item))
      })
      .collect();
   only(found, "captured media clicks")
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

fn tests_captured_flag(ix: &Index<'_>, abi: Abi, func: usize) -> bool {
   let Some(code) = ix
      .function(func)
      .filter(|found| found.start == func)
      .and_then(|func| decode(ix, func))
   else {
      return false;
   };
   let head = &code[..code.iter().position(flow::is_call).unwrap_or(code.len())];
   head.iter().enumerate().any(|(at, load)| {
      load.mnemonic() == Mnemonic::Mov
         && load.op0_kind() == OpKind::Register
         && load.op0_register().is_gpr64()
         && load.op1_kind() == OpKind::Memory
         && load.memory_base() == abi.reg(1)
         && load.memory_index() == Register::None
         && load.memory_displacement64() == 0
         && head.get(at + 1).is_some_and(|test| {
            test.mnemonic() == Mnemonic::Cmp
               && test.op0_kind() == OpKind::Memory
               && test.memory_size().size() == 1
               && test.memory_base() == load.op0_register()
               && test.memory_displacement64() == 0
               && test.try_immediate(1).is_ok_and(|imm| imm <= 1)
         })
         && head.get(at + 2).is_some_and(|branch| {
            matches!(branch.mnemonic(), Mnemonic::Jne | Mnemonic::Je)
         })
   })
}

fn renderer_abi(ix: &Index<'_>, func: Func<'_>, animation: usize) -> Option<bool> {
   let (ints, play) = match ix.isa {
      Isa::X86_64 { win64: true } => (17, 0x68),
      _ => (14, 0x20),
   };
   let steps = func.steps();
   let mut reads_play = false;
   crate::index::flow::walk(ix.isa, &steps, |_, step, vals| {
      if let Op::Load {
         base,
         offset,
         size: 1,
         ..
      } = step.op
         && let crate::index::flow::Val::Stack(at) = vals[usize::from(base)]
      {
         reads_play |= at + offset == play && matches!(step.native, Native::X86(Mnemonic::Mov));
      }
   });
   let animated = steps.iter().any(|s| {
      matches!(s.op, Op::CmpMem { offset, size: 8, value: u64::MAX, .. }
         if usize::try_from(offset).ok() == Some(animation))
   });
   if !reads_play || !animated {
      return None;
   }
   match locate::stack_arity(ix, &func)? {
      arity if arity == ints => Some(false),
      arity if arity == ints + 1 => Some(true),
      _ => None,
   }
}

fn accessory_format(ix: &Index<'_>, abi: Abi, func: Func<'_>) -> Option<u8> {
   const OUT: usize = 0;
   const METADATA: usize = 2;
   const FORMAT: usize = 4;
   const SELECTED: usize = 6;
   const CONTEXT: usize = 7;
   if func.size() > 256 {
      return None;
   }
   let body = Body::new(ix, abi, func)?;
   let flow = body.flow(ix);
   let branch = |n: usize, mnemonic| {
      body
         .code
         .get(n + 1)
         .filter(|insn| insn.mnemonic() == mnemonic)
         .map(Instruction::near_branch_target)
   };
   let gate = flow.compares.iter().find(|c| {
      c.value == Some(Val::Arg(FORMAT)) && c.size == 1 && branch(c.index, Mnemonic::Jne).is_some()
   })?;
   let skipped = branch(gate.index, Mnemonic::Jne)?;
   let forwards = flow.calls.iter().any(|c| {
      (0..4).all(|n| c.int(n) == Some(Val::Arg(n)))
         && c.int(4) == Some(Val::Arg(SELECTED))
         && c.int(5) == Some(Val::Arg(CONTEXT))
   });
   let null = flow.compares.iter().any(|c| {
      c.imm.is_none()
         && c.value == Some(Val::Arg(METADATA))
         && branch(c.index, Mnemonic::Je) == Some(skipped)
   });
   let empty = flow.stores.iter().any(|s| {
      body.code[s.index].ip() == skipped
         && s.base == Some(Val::Arg(OUT))
         && s.offset == 0
         && s.size == 8
         && s.value == 0
   });
   (forwards && null && empty)
      .then(|| u8::try_from(gate.imm?).ok())
      .flatten()
}

fn loads_prefix(ix: &Index<'_>, func: &Func<'_>, prefix: &[u8]) -> bool {
   func
      .loads()
      .into_iter()
      .any(|at| ix.image.read(at, prefix.len()) == Some(prefix))
}

fn format_checks(ix: &Index<'_>, abi: Abi, func: Func<'_>) -> Vec<(usize, usize)> {
   const FORMAT: &[u8] = b"gif";
   let Some(body) = Body::new(ix, abi, func) else {
      return Vec::new();
   };
   body
      .flow(ix)
      .calls
      .iter()
      .filter(|call| {
         matches!(call.int(2), Some(Val::Addr(at))
            if usize::try_from(at)
               .is_ok_and(|at| ix.image.read(at, FORMAT.len()) == Some(FORMAT)))
            && call.int(3) == Some(Val::Imm(FORMAT.len() as u64))
      })
      .filter_map(|call| {
         let site = usize::try_from(body.code[call.index].ip()).ok()?;
         Some((site, call.target?))
      })
      .collect()
}

fn media_builder<'a>(
   ix: &'a Index<'a>,
   abi: Abi,
   gif: &GifLayout,
) -> Found<(Func<'a>, Func<'a>, usize)> {
   let checks = ix
      .literal(b"gif")
      .filter(|func| loads_prefix(ix, func, b"gif"));
   let starts = checks.iter().map(|func| func.start).collect::<Vec<_>>();
   let mut formats = checks
      .callers()
      .into_iter()
      .chain(checks)
      .collect::<Vec<_>>();
   formats.sort_unstable_by_key(|func| func.start);
   formats.dedup_by_key(|func| func.start);
   let attachment = formats
      .iter()
      .filter(|func| fills_favorite(ix, func, gif))
      .copied()
      .collect::<Vec<_>>();
   let attachment = crate::one("attachment favorite builder", &attachment)?;
   let tests = formats
      .iter()
      .filter(|func| {
         func.start != attachment.start
            && func.size() < 256
            && (starts.contains(&func.start)
               || func
                  .steps()
                  .iter()
                  .any(|s| matches!(s.op, Op::Jump(to) if starts.contains(&to))))
      })
      .map(|func| func.start)
      .collect::<Vec<_>>();
   let lists = attachment
      .callers()
      .filter(|func| loads_prefix(ix, func, b".gif"));
   let is_tested = |func: &Func<'_>| func.calls().iter().any(|c| tests.contains(c));
   if !lists.iter().any(is_tested) {
      let build = lists.one("media list builder")?;
      let checks = format_checks(ix, abi, build)
         .into_iter()
         .map(|(_, target)| target)
         .collect();
      return Ok((build, attachment, only(checks, "inlined animated format check")?));
   }
   let build = lists.filter(is_tested).one("media list builder")?;
   let calls = build.calls();
   let test = tests
      .into_iter()
      .filter(|test| calls.contains(test))
      .collect();
   Ok((build, attachment, only(test, "animated format check")?))
}

fn fills_favorite(ix: &Index<'_>, func: &Func<'_>, gif: &GifLayout) -> bool {
   let steps = func.steps();
   let stores = |at: usize, len: u8, on: Reg| {
      steps.iter().any(|s| {
         matches!(s.op, Op::Store { offset, size, base, .. }
            if base == on && size == len && usize::try_from(offset).ok() == Some(at))
      })
   };
   steps.iter().any(|s| {
      matches!(s.op, Op::Store { offset, size: 1, value, base }
         if usize::try_from(offset).ok() == Some(gif.video)
            && base != ix.isa.sp()
            && ix.isa.is_zero(value)
            && stores(gif.width, 4, base)
            && stores(gif.height, 4, base))
   })
}

fn check_sites(ix: &Index<'_>, abi: Abi, func: Func<'_>, test: usize) -> Vec<usize> {
   let named = format_checks(ix, abi, func)
      .into_iter()
      .filter(|&(_, target)| target == test)
      .map(|(site, _)| site)
      .collect::<Vec<_>>();
   if !named.is_empty() {
      return named;
   }
   func
      .steps()
      .iter()
      .filter(|s| s.op == Op::Call(test))
      .map(|s| s.at)
      .collect()
}

fn animated_check(ix: &Index<'_>, abi: Abi, build: Func<'_>, test: usize) -> Found<usize> {
   crate::one(
      "builder call to the animated format check",
      &check_sites(ix, abi, build, test),
   )
}

fn embed_animated_check(ix: &Index<'_>, abi: Abi, build: Func<'_>, test: usize) -> Found<usize> {
   let sites = |private: bool| {
      build
         .calls()
         .into_iter()
         .filter(|&callee| callee != test && callee != build.start)
         .filter_map(|callee| ix.function(callee))
         .filter(|func| {
            !private || func.callers().iter().all(|caller| caller.start == build.start)
         })
         .flat_map(|func| check_sites(ix, abi, func, test))
         .collect::<Vec<_>>()
   };
   let what = "embed calls to the animated format check";
   only(sites(false), what).or_else(|_| only(sites(true), what))
}

pub const POSTER_ELEMENT_CAP: usize = 0x200;
pub const POSTER_CONTEXT_CAP: usize = 0x400;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PosterStar {
   pub cover:         usize,
   pub node_new:      usize,
   pub component:     usize,
   pub push:          usize,
   pub element_size:  usize,
   pub context_clone: usize,
   pub context_drop:  usize,
   pub context_size:  usize,
}

pub fn poster(ix: &Index<'_>, found: &FavoriteMedia) -> Found<PosterStar> {
   let video = found
      .video
      .as_ref()
      .ok_or("the video star is not located")?;
   poster_star(ix, Abi::of(ix.isa)?, found.render, video)
}

fn poster_star(ix: &Index<'_>, abi: Abi, render: usize, video: &VideoStar) -> Found<PosterStar> {
   let body = Body::at(ix, abi, render).ok_or("attachment renderer is unreadable")?;
   let flow = body.flow(ix);
   let at = video_builder_call(ix, &body, &flow)?;
   let Some(Val::Frame(out)) = flow.calls[at].int(0) else {
      return Err("video builder has no return slot".to_owned());
   };
   let push = flow
      .calls
      .get(at + 1)
      .filter(|c| c.int(1) == Some(Val::Frame(out)))
      .and_then(|c| c.target)
      .ok_or("video component is not pushed into a node")?;
   let builder_at = flow.calls[at].target.ok_or("video builder is unreadable")?;
   let builder = Body::at(ix, abi, builder_at).ok_or("video builder is unreadable")?;
   let builder_flow = builder.flow(ix);
   let (context_clone, context_size) =
      context_clone(&builder_flow).map_err(|err| format!("{err} ({builder_at:#x})"))?;
   if context_size > POSTER_CONTEXT_CAP {
      return Err(format!("accessory context is {context_size:#x} bytes"));
   }
   let ret = builder
      .code
      .iter()
      .rposition(|i| i.mnemonic() == Mnemonic::Ret)
      .ok_or("video builder never returns")?;
   let wrapper = builder_flow
      .calls
      .iter()
      .rev()
      .find(|c| c.index < ret)
      .and_then(|c| c.target)
      .ok_or("video builder makes no component")?;
   let (keyed, vtable) = keyed_component(ix, abi, wrapper)?;
   let shared = ix
      .function(keyed)
      .and_then(|f| f.calls().first().copied())
      .ok_or("keyed component constructor makes no calls")?;
   Ok(PosterStar {
      cover: play_cover(ix, abi, &body, &flow, shared)?,
      node_new: node_new(ix, render)?,
      component: node_component(ix, abi, keyed)?,
      push,
      element_size: element_size(ix, push)?,
      context_clone,
      context_drop: context_drop(ix, vtable, video.context)?,
      context_size,
   })
}

fn video_builder_call(ix: &Index<'_>, body: &Body, flow: &Flow) -> Found<usize> {
   let creators = ix
      .literal(b"media-{}-{}")
      .into_iter()
      .map(|f| f.start)
      .collect::<Vec<_>>();
   let code = &body.code;
   let found = code
      .windows(4)
      .enumerate()
      .filter(|(_, w)| {
         let ors_al = (w[2].op0_register() == Register::AL && w[2].op1_kind() == OpKind::Register)
            || (w[2].op1_kind() == OpKind::Register
               && w[2].op1_register() == Register::AL
               && w[2].op0_kind() == OpKind::Register);
         w[0].mnemonic() == Mnemonic::Cmp
            && w[0].op1_kind() == OpKind::Immediate8
            && w[0].immediate8() == 4
            && w[1].mnemonic() == Mnemonic::Sete
            && w[1].op0_register() == Register::AL
            && w[2].mnemonic() == Mnemonic::Or
            && ors_al
            && w[2].op0_register() != w[2].op1_register()
            && (w[0].op0_kind() != OpKind::Register
               || ![w[2].op0_register(), w[2].op1_register()].contains(&w[0].op0_register()))
            && w[3].mnemonic() == Mnemonic::Je
      })
      .filter_map(|(at, _)| {
         let end = code[at + 4..]
            .iter()
            .take(80)
            .position(|i| matches!(i.mnemonic(), Mnemonic::Ret | Mnemonic::Jmp))
            .map_or(at + 84, |n| at + 4 + n);
         flow.calls.iter().position(|c| {
            c.index > at + 3
               && c.index < end.min(code.len())
               && c.target.is_some_and(|t| creators.contains(&t))
         })
      })
      .collect();
   only(found, "video builder calls")
}

fn play_cover(ix: &Index<'_>, abi: Abi, body: &Body, flow: &Flow, shared: usize) -> Found<usize> {
   let inline = cover_id(ix, abi, flow, shared).and_then(|id| cover(body, flow, id));
   if inline.is_ok() {
      return inline;
   }
   let called = flow
      .calls
      .iter()
      .filter_map(|c| c.target)
      .collect::<Vec<_>>();
   let mut helpers = ix
      .text(PLAY_COVER)
      .into_iter()
      .flat_map(|at| ix.loads_of(at..at + 1))
      .filter_map(|(site, _)| ix.function(site).map(|func| func.start))
      .filter(|start| called.contains(start))
      .collect::<Vec<_>>();
   helpers.sort_unstable();
   helpers.dedup();
   let sites = helpers
      .into_iter()
      .filter_map(|helper| {
         let body = Body::at(ix, abi, helper)?;
         let flow = body.flow(ix);
         cover(&body, &flow, cover_id(ix, abi, &flow, shared).ok()?).ok()
      })
      .collect::<Vec<_>>();
   if sites.is_empty() {
      return inline;
   }
   only(sites, "play cover helpers")
}

const PLAY_COVER: &[u8] = b"attachment-play-cover";

fn cover_id(ix: &Index<'_>, abi: Abi, flow: &Flow, shared: usize) -> Found<usize> {
   const ID: &[u8] = PLAY_COVER;
   let more = abi.reg(3);
   let sites = flow
      .calls
      .iter()
      .enumerate()
      .filter(|(_, c)| {
         matches!(c.int(1), Some(Val::Addr(at))
            if usize::try_from(at).is_ok_and(|at| ix.image.read(at, ID.len()) == Some(ID)))
            && c.int(2) == Some(Val::Imm(ID.len() as u64))
      })
      .filter_map(|(at, c)| {
         let callee = ix.function(c.target?)?;
         let head = decode(ix, callee)?;
         let head = &head[..head.iter().position(flow::is_call)?];
         let three = !head.iter().any(|i| {
            (0..i.op_count()).any(|n| {
               i.op_kind(n) == OpKind::Register && i.op_register(n).full_register() == more
            })
         });
         let makes_id = callee.calls().iter().position(|&call| call == shared);
         three.then_some((at, makes_id?))
      })
      .collect::<Vec<_>>();
   let first = sites
      .iter()
      .filter(|&&(_, made)| made == 0)
      .map(|&(at, _)| at)
      .collect();
   let second = sites
      .iter()
      .filter(|&&(_, made)| made == 1)
      .map(|&(at, _)| at)
      .collect();
   only(first, "play cover ids").or_else(|err| only(second, "play cover ids").map_err(|_| err))
}

fn cover(body: &Body, flow: &Flow, id: usize) -> Found<usize> {
   let Some(cover @ Val::Ret(_)) = flow.calls[id].int(0) else {
      return Err("play cover is not a node handle".to_owned());
   };
   let adds = flow.calls[id + 1..]
      .iter()
      .filter(|c| c.int(0) == Some(cover) && matches!(c.int(1), Some(Val::Ret(_))))
      .filter(|c| c.int(1) != Some(cover))
      .collect::<Vec<_>>();
   let mut targets = adds.iter().filter_map(|c| c.target).collect::<Vec<_>>();
   targets.sort_unstable();
   let repeated = targets
      .chunk_by(|a, b| a == b)
      .filter(|calls| calls.len() >= 2)
      .map(|calls| calls[0])
      .collect::<Vec<_>>();
   let child = match (&repeated[..], &adds[..]) {
      ([], []) => return at_usize(body.code[flow.calls[id].index].ip()),
      ([], [.., last]) => return at_usize(body.code[last.index].ip()),
      (&[child], _) => child,
      (..) => return Err(format!("{} play cover child adders", repeated.len())),
   };
   let last = adds
      .iter()
      .rev()
      .find(|c| c.target == Some(child))
      .ok_or("play cover gets no children")?;
   at_usize(body.code[last.index].ip())
}

fn node_new(ix: &Index<'_>, render: usize) -> Found<usize> {
   let this = ix.isa.arg(0).ok_or("no first argument register")?;
   let steps = ix
      .function(render)
      .ok_or("attachment renderer is not a function")?
      .steps();
   let calls = steps
      .iter()
      .enumerate()
      .filter_map(|(at, s)| {
         match s.op {
            Op::Call(callee) => Some((at, callee)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let sets_first = |at: usize| {
      steps[at.saturating_sub(3)..at]
         .iter()
         .any(|s| s.writes & 1 << this != 0)
   };
   let mut targets = calls
      .iter()
      .map(|&(_, callee)| callee)
      .filter(|&callee| {
         calls
            .iter()
            .filter(|&&(_, other)| other == callee)
            .all(|&(at, _)| !sets_first(at))
      })
      .collect::<Vec<_>>();
   targets.sort_unstable();
   let found = targets
      .chunk_by(|a, b| a == b)
      .filter(|calls| calls.len() >= 2)
      .map(|calls| calls[0])
      .filter(|&callee| pooled(ix, callee))
      .collect::<Vec<_>>();
   crate::one("node constructor", &found)
}

fn pooled(ix: &Index<'_>, mut func: usize) -> bool {
   const THUNKS: usize = 4;
   for _ in 0..THUNKS {
      let Ok(head) = ix.func(func).map(|f| f.head(4)) else {
         break;
      };
      let Some((jump, target)) = head.iter().enumerate().find_map(|(at, s)| {
         match s.op {
            Op::Jump(target) => Some((at, target)),
            _ => None,
         }
      }) else {
         break;
      };
      let frame = head[..jump].iter().all(|s| {
         matches!(s.native, Native::X86(Mnemonic::Push | Mnemonic::Pop))
            || matches!(s.op, Op::Move { src, .. } if src == ix.isa.sp())
      });
      if !frame {
         break;
      }
      func = target;
   }
   let Ok(head) = ix.func(func).map(|f| f.head(24)) else {
      return false;
   };
   header::takes_nothing(ix, func)
      && head
         .iter()
         .position(|s| matches!(s.op, Op::Call(_)))
         .and_then(|call| head.get(call + 1))
         .is_some_and(|s| matches!(s.native, Native::X86(Mnemonic::Test)))
}

fn context_clone(flow: &Flow) -> Found<(usize, usize)> {
   flow
      .calls
      .iter()
      .find_map(|call| {
         let (Some(Val::Frame(slot)), Some(Val::Arg(_) | Val::Ret(_))) = (call.int(0), call.int(1))
         else {
            return None;
         };
         let size = flow.copies.iter().find_map(|copy| {
            match (copy.src, copy.len) {
               (Some(Val::Frame(from)), Some(Val::Imm(len)))
                  if from == slot && copy.index > call.index =>
               {
                  usize::try_from(len).ok()
               },
               _ => None,
            }
         })?;
         Some((call.target?, size))
      })
      .ok_or_else(|| "video builder does not clone its accessory context".to_owned())
}

fn keyed_component(ix: &Index<'_>, abi: Abi, wrapper: usize) -> Found<(usize, usize)> {
   const VTABLE: usize = 4;
   let body = Body::at(ix, abi, wrapper).ok_or("video component wrapper is unreadable")?;
   body
      .flow(ix)
      .calls
      .iter()
      .find_map(|c| {
         match c.int(VTABLE) {
            Some(Val::Addr(vtable)) => Some((c.target?, usize::try_from(vtable).ok()?)),
            _ => None,
         }
      })
      .ok_or_else(|| "video component wrapper passes no closure vtable".to_owned())
}

fn returning_calls(func: Func<'_>) -> Vec<usize> {
   let end = func
      .steps()
      .iter()
      .rev()
      .find(|s| s.op == Op::Ret)
      .map_or(func.end, |s| s.at);
   func
      .calls_at()
      .into_iter()
      .filter(|&(site, _)| site < end)
      .map(|(_, callee)| callee)
      .collect()
}

fn node_component(ix: &Index<'_>, abi: Abi, keyed: usize) -> Found<usize> {
   let calls = returning_calls(
      ix.function(keyed)
         .ok_or("keyed component constructor is not a function")?,
   );
   let (Some(&key), Some(&element)) = (calls.first(), calls.last()) else {
      return Err("keyed component constructor makes no calls".to_owned());
   };
   let boxes_node = |boxer: usize| {
      Body::at(ix, abi, boxer).is_some_and(|body| {
         body
            .flow(ix)
            .calls
            .iter()
            .any(|c| c.int(0) == Some(Val::Imm(8)))
      })
   };
   let mut found = ix
      .call_sites(element)
      .into_iter()
      .filter_map(|site| ix.function(site))
      .filter(|f| f.start != keyed)
      .filter(|f| {
         let mut calls = returning_calls(*f);
         calls.sort_unstable();
         calls.dedup();
         calls.len() == 3
            && calls.contains(&key)
            && calls.contains(&element)
            && calls
               .iter()
               .find(|&&c| c != key && c != element)
               .is_some_and(|&boxer| boxes_node(boxer))
      })
      .map(|f| f.start)
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   found
      .into_iter()
      .min_by_key(|&start| start.abs_diff(keyed))
      .ok_or_else(|| "node component constructors matched 0 times".to_owned())
}

fn context_drop(ix: &Index<'_>, vtable: usize, context: usize) -> Found<usize> {
   const RBP: Reg = 5;
   let this = ix.isa.arg(0).ok_or("no first argument register")?;
   let drop = ix
      .image
      .read_usize(vtable)
      .and_then(|drop| ix.function(drop))
      .ok_or("video closure drop is unreadable")?;
   let found = drop
      .steps()
      .windows(2)
      .filter_map(|w| {
         match (w[0].op, w[1].op) {
            (Op::Offset { reg, base, offset }, Op::Call(callee))
               if reg == this
                  && base != ix.isa.sp()
                  && base != RBP
                  && usize::try_from(offset).ok() == Some(context) =>
            {
               Some(callee)
            },
            _ => None,
         }
      })
      .collect();
   only(found, "accessory context drops")
}

fn element_size(ix: &Index<'_>, push: usize) -> Found<usize> {
   let steps = ix
      .function(push)
      .and_then(|f| ix.function(*f.calls().first()?))
      .ok_or("component push makes no calls")?
      .steps();
   locate::copies(ix, &steps, &locate::regs_of(ix, &steps))
      .first()
      .map(|copy| copy.len)
      .filter(|&size| (0x20..=POSTER_ELEMENT_CAP).contains(&size))
      .ok_or_else(|| "component element size is unknown".to_owned())
}

fn string_constructor(ix: &Index<'_>, abi: Abi, attachment: Func<'_>) -> Found<usize> {
   let copies = Body::new(ix, abi, attachment)
      .ok_or("attachment favorite builder is unreadable")?
      .flow(ix)
      .calls
      .iter()
      .filter(|call| {
         matches!(call.int(0), Some(Val::Frame(_)))
            && call.int(1) == Some(Val::Arg(1))
            && call.int(2) == Some(Val::Arg(2))
      })
      .filter_map(|call| call.target)
      .collect::<Vec<_>>();
   let direct = returning_calls(attachment);
   let calls = direct
      .iter()
      .filter_map(|&callee| ix.function(callee))
      .flat_map(returning_calls)
      .chain(direct.iter().copied())
      .collect::<Vec<_>>();
   let twice = direct
      .iter()
      .copied()
      .filter(|callee| copies.contains(callee))
      .filter(|callee| calls.iter().filter(|other| *other == callee).count() == 2)
      .collect();
   only(twice, "twice-called String constructor")
}

fn item_stride(ix: &Index<'_>, abi: Abi, build: Func<'_>) -> Found<usize> {
   let args = abi
      .regs()
      .iter()
      .filter_map(|reg| u8::try_from(reg.number()).ok())
      .collect::<Vec<_>>();
   let strides = |func: Func<'_>| {
      let steps = func.steps();
      decode(ix, func)
         .into_iter()
         .flatten()
         .filter(|insn| {
            insn.mnemonic() == Mnemonic::Imul
               && matches!(
                  insn.op2_kind(),
                  OpKind::Immediate32 | OpKind::Immediate32to64
               )
         })
         .map(|insn| insn.immediate32())
         .filter(|&size| {
            size > 128
               && steps.iter().any(|s| {
                  matches!(s.op, Op::Imm { reg, value } if value == u64::from(size) && args.contains(&reg))
               })
         })
         .map(|size| size as usize)
         .collect::<Vec<_>>()
   };
   let mut sizes = build
      .calls()
      .into_iter()
      .filter_map(|callee| ix.function(callee))
      .filter(|func| func.size() <= 160)
      .flat_map(strides)
      .collect::<Vec<_>>();
   if sizes.is_empty() {
      sizes = strides(build);
   }
   only(sizes, "media vector strides")
}

#[cfg(test)]
mod tests {
   use super::{
      GifLayout,
      validate_ranges,
   };

   #[test]
   fn media_fields_cannot_overlap_or_leave_the_allocation() {
      assert!(validate_ranges(32, &mut [(24, 8), (0, 24)]).is_ok());
      assert!(validate_ranges(32, &mut [(0, 24), (16, 8)]).is_err());
      assert!(validate_ranges(32, &mut [(24, 9)]).is_err());
      assert!(validate_ranges(usize::MAX, &mut [(usize::MAX - 3, 8)]).is_err());
   }

   #[test]
   fn gif_favorite_size_covers_its_last_field() {
      assert_eq!(GifLayout::new([0, 24, 48, 52, 56], None).unwrap().size, 64);
      assert!(GifLayout::new([0, 16, 48, 52, 56], None).is_err());
      assert_eq!(
         GifLayout::new([0, 24, 72, 76, 80], Some(48)).unwrap().size,
         88
      );
      assert!(GifLayout::new([0, 24, 48, 52, 56], Some(40)).is_err());
   }
}
