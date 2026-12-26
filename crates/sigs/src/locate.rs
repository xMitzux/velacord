#[cfg(desktop_locators)]
pub mod autocomplete;
#[cfg(desktop_locators)]
pub mod call_idle;
#[cfg(desktop_locators)]
pub mod blob_mask;
pub mod blur;
#[cfg(desktop_locators)]
pub mod body_layout;
#[cfg(desktop_locators)]
pub mod side_panel;
#[cfg(desktop_locators)]
pub mod build_expiry;
#[cfg(desktop_locators)]
pub mod calls;
#[cfg(desktop_locators)]
pub mod camera;
#[cfg(desktop_locators)]
pub mod channel;
#[cfg(desktop_locators)]
pub mod channel_line;
#[cfg(desktop_locators)]
pub mod chat;
#[cfg(desktop_locators)]
pub mod clickable;
#[cfg(desktop_locators)]
pub mod clipboard;
#[cfg(desktop_locators)]
pub mod commands;
#[cfg(desktop_locators)]
pub mod composer;
#[cfg(desktop_locators)]
pub mod counts;
#[cfg(desktop_locators)]
pub mod dismiss_stack;
#[cfg(desktop_locators)]
pub mod fields;
#[cfg(desktop_locators)]
pub mod debug_layout;
#[cfg(desktop_locators)]
pub mod favorite_media;
#[cfg(desktop_locators)]
pub mod serde_layout;
#[cfg(desktop_locators)]
pub mod folder_icon;
#[cfg(desktop_locators)]
pub mod folder_menu;
#[cfg(desktop_locators)]
pub mod forward;
#[cfg(desktop_locators)]
pub mod frames;
#[cfg(desktop_locators)]
pub mod gateway;
#[cfg(desktop_locators)]
pub mod installed_build;
#[cfg(desktop_locators)]
pub mod gif_menu;
#[cfg(desktop_locators)]
pub mod emoji_menu;
#[cfg(desktop_locators)]
pub mod go_live;
#[cfg(desktop_locators)]
pub mod resend;
#[cfg(desktop_locators)]
pub mod gif_picker;
#[cfg(desktop_locators)]
pub mod header;
#[cfg(desktop_locators)]
pub mod hover_delete;
#[cfg(desktop_locators)]
pub mod hosted;
#[cfg(desktop_locators)]
pub mod http;
#[cfg(desktop_locators)]
pub mod image;
#[cfg(desktop_locators)]
pub mod macos;
#[cfg(desktop_locators)]
pub mod media_viewer;
#[cfg(desktop_locators)]
pub mod message;
#[cfg(desktop_locators)]
pub mod message_fade;
#[cfg(desktop_locators)]
pub mod own_drawing;
#[cfg(desktop_locators)]
pub mod post_bar;
#[cfg(desktop_locators)]
pub mod modal;
pub mod menu;
#[cfg(desktop_locators)]
pub mod mention_color;
#[cfg(desktop_locators)]
pub mod own_buttons;
#[cfg(desktop_locators)]
pub mod pending;
#[cfg(desktop_locators)]
pub mod profile_roles;
#[cfg(desktop_locators)]
pub mod dm_list;
#[cfg(desktop_locators)]
pub mod rail;
#[cfg(desktop_locators)]
pub mod rail_entries;
#[cfg(desktop_locators)]
pub mod rail_folders;
pub mod rail_pill;
#[cfg(desktop_locators)]
pub mod reactions;
#[cfg(desktop_locators)]
pub mod ready;
#[cfg(desktop_locators)]
pub mod rows;
#[cfg(desktop_locators)]
pub mod scale_fade;
#[cfg(desktop_locators)]
pub mod scroll;
#[cfg(desktop_locators)]
pub mod selectable;
#[cfg(desktop_locators)]
pub mod server_tooltip;
#[cfg(desktop_locators)]
pub mod settings;
#[cfg(desktop_locators)]
pub mod sounds;
pub mod spotify;
pub mod staff;
#[cfg(desktop_locators)]
pub mod sticker;
#[cfg(desktop_locators)]
pub mod svg;
#[cfg(desktop_locators)]
pub mod stream;
#[cfg(desktop_locators)]
pub mod stream_codec;
#[cfg(desktop_locators)]
pub mod stream_menu;
#[cfg(desktop_locators)]
pub mod stream_picture;
#[cfg(desktop_locators)]
pub mod front_account;
#[cfg(desktop_locators)]
pub mod user_link;
#[cfg(desktop_locators)]
pub mod user_panel;
#[cfg(desktop_locators)]
pub mod video;
#[cfg(desktop_locators)]
pub mod views;
#[cfg(desktop_locators)]
pub mod voice_join;
#[cfg(desktop_locators)]
pub mod profile_card;
#[cfg(desktop_locators)]
pub mod voice_request;
#[cfg(desktop_locators)]
pub mod voice_volume;
#[cfg(desktop_locators)]
pub mod role_menu;
#[cfg(desktop_locators)]
pub mod voice_slot;
#[cfg(desktop_locators)]
pub mod voice_name;
#[cfg(desktop_locators)]
pub mod reaction_pill;
#[cfg(desktop_locators)]
pub mod text_end;
#[cfg(desktop_locators)]
pub mod titlebar;
#[cfg(desktop_locators)]
pub mod tokio;
#[cfg(desktop_locators)]
pub mod wheel;

#[cfg(desktop_locators)]
pub mod gpui;
#[cfg(desktop_locators)]
pub mod gpui_layout;
#[cfg(desktop_locators)]
pub mod mana_theme;
#[cfg(desktop_locators)]
mod metallib;
#[cfg(desktop_locators)]
mod spirv;
#[cfg(desktop_locators)]
pub mod select;

use phoenix_hook::{
   arm64::Insn,
   image::Image,
};

#[cfg(desktop_locators)]
use crate::index::flow::{
   self,
   Regs,
   Val,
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
      Step,
   },
};

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct CodePatch {
   pub site:    usize,
   pub len:     usize,
   pub shipped: [u8; 4],
   pub patched: [u8; 4],
}

impl CodePatch {
   pub(crate) fn at(ix: &Index<'_>, site: usize, patched: &[u8]) -> Found<Self> {
      let len = patched.len();
      let shipped = ix
         .image
         .read(site, len)
         .ok_or_else(|| format!("{site:#x} is unmapped"))?;
      let mut patch = Self {
         site,
         len,
         shipped: [0; 4],
         patched: [0; 4],
      };
      patch.shipped[..len].copy_from_slice(shipped);
      patch.patched[..len].copy_from_slice(patched);
      Ok(patch)
   }
}

#[cfg(any(unix, windows))]
pub unsafe fn apply_all(
   image: &Image<'static>,
   patches: &[CodePatch],
   on: bool,
) -> Result<(), phoenix_hook::Error> {
   let write = |patch: &CodePatch| {
      let bytes = if on { patch.patched } else { patch.shipped };
      unsafe { image.write_code(patch.site, &bytes[..patch.len]) }
   };
   if on {
      patches.iter().try_for_each(write)
   } else {
      patches.iter().rev().try_for_each(write)
   }
}

#[cfg(desktop_locators)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Frame {
   Reg(#[serde(with = "register")] iced_x86::Register),
   Stack,
}

#[cfg(desktop_locators)]
mod register {
   use iced_x86::Register;
   use serde::{
      Deserialize,
      Deserializer,
      Serializer,
      de::Error,
   };

   #[expect(
      clippy::trivially_copy_pass_by_ref,
      reason = "serde's `with` passes the field by reference"
   )]
   pub fn serialize<S: Serializer>(register: &Register, serializer: S) -> Result<S::Ok, S::Error> {
      serializer.serialize_u8(*register as u8)
   }

   pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Register, D::Error> {
      let number = u8::deserialize(deserializer)?;
      Register::values()
         .find(|register| *register as u8 == number)
         .ok_or_else(|| D::Error::custom(format!("no register {number}")))
   }
}

#[cfg(desktop_locators)]
impl Frame {
   #[must_use]
   pub const fn of(abi: phoenix_hook::x86::Abi) -> Self {
      match abi {
         phoenix_hook::x86::Abi::Win64 => Self::Reg(iced_x86::Register::RBP),
         phoenix_hook::x86::Abi::SysV => Self::Stack,
      }
   }

   #[must_use]
   pub fn island(self, arg: iced_x86::Register) -> Vec<u8> {
      let split = |register: iced_x86::Register| {
         let number = u8::try_from(register.number()).unwrap_or(0);
         (number & 7, number >> 3 & 1)
      };
      let (to, to_ext) = split(arg);
      match self {
         Self::Reg(from) => {
            let (from, from_ext) = split(from);
            vec![0x48 | from_ext << 2 | to_ext, 0x89, 0xC0 | from << 3 | to]
         },
         Self::Stack => vec![0x48 | to_ext << 2, 0x8D, 0x44 | to << 3, 0x24, 0x08],
      }
   }
}

#[cfg(desktop_locators)]
impl std::fmt::Display for Frame {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match self {
         Self::Reg(register) => f.write_str(&format!("{register:?}").to_lowercase()),
         Self::Stack => f.write_str("rsp"),
      }
   }
}

#[cfg(desktop_locators)]
pub(crate) fn hosted_type(ix: &Index<'_>, path: &str) -> Vec<usize> {
   ["mana_html", "leyline"]
      .into_iter()
      .flat_map(|krate| ix.text(format!("{krate}::hosted::{path}").as_bytes()))
      .collect()
}

#[cfg(desktop_locators)]
pub(crate) fn clears(ix: &Index<'_>, step: &Step) -> Option<(Reg, isize, u8)> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
   };
   if !matches!(step.native, Native::X86(Mnemonic::And)) {
      return None;
   }
   let (base, offset, size) = x86_memory(ix, step)?;
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
   if insn.op1_kind() == OpKind::Register || insn.immediate(1) != 0 {
      return None;
   }
   Some((base, offset, u8::try_from(size).ok()?))
}

#[cfg(desktop_locators)]
pub(crate) fn x86_memory(ix: &Index<'_>, step: &Step) -> Option<(Reg, isize, usize)> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      OpKind,
      Register,
   };
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let insn = Decoder::with_ip(64, code, step.at as u64, DecoderOptions::NONE).decode();
   let base = insn.memory_base().full_register();
   if insn.op0_kind() != OpKind::Memory || insn.memory_index() != Register::None || !base.is_gpr64()
   {
      return None;
   }
   Some((
      Reg::try_from(base.number()).ok()?,
      isize::try_from(insn.memory_displacement64().cast_signed()).ok()?,
      insn.memory_size().size(),
   ))
}

#[cfg(desktop_locators)]
pub(crate) fn regs_of(ix: &Index<'_>, steps: &[Step]) -> Vec<Regs> {
   let mut regs = Vec::with_capacity(steps.len());
   flow::walk(ix.isa, steps, |_, _, before| regs.push(*before));
   regs
}

#[cfg(desktop_locators)]
pub(crate) fn off_stack(ix: &Index<'_>, regs: &Regs, base: Reg) -> bool {
   base != ix.isa.sp() && !matches!(regs[usize::from(base)], Val::Stack(_))
}

#[cfg(desktop_locators)]
pub(crate) const ARG: isize = 1 << 40;

#[cfg(desktop_locators)]
pub(crate) fn seeded_steps(
   ix: &Index<'_>,
   mut steps: Vec<Step>,
   seeds: &[(Reg, isize)],
) -> Vec<Step> {
   for step in &mut steps {
      match step.native {
         Native::Arm64(Insn::Writeback { rn, imm, .. }) => step.writeback = Some((rn, imm)),
         _ => {
            if let Some(reg) = incremented(ix, step) {
               step.op = Op::Offset {
                  reg,
                  base: reg,
                  offset: 1,
               };
            }
         },
      }
   }
   let sp = ix.isa.sp();
   let Some(&first) = steps.first() else {
      return steps;
   };
   let seeded = seeds.iter().map(|&(reg, offset)| {
      Step {
         at: first.at.wrapping_sub(1),
         len: 0,
         op: Op::Offset {
            reg,
            base: sp,
            offset: ARG + offset,
         },
         writeback: None,
         writes: 0,
         ..first
      }
   });
   steps.splice(0..0, seeded);
   steps
}

#[cfg(desktop_locators)]
pub(crate) const fn arg_offset(value: Val) -> Option<isize> {
   match value {
      Val::Stack(at) if at >= ARG / 2 => Some(at - ARG),
      _ => None,
   }
}

#[cfg(desktop_locators)]
fn incremented(ix: &Index<'_>, step: &Step) -> Option<Reg> {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Mnemonic,
      OpKind,
   };
   if !matches!(step.native, Native::X86(Mnemonic::Inc)) {
      return None;
   }
   let code = ix.image.read(step.at, usize::from(step.len))?;
   let insn = Decoder::new(64, code, DecoderOptions::NONE).decode();
   let reg = insn.op0_register();
   (insn.op0_kind() == OpKind::Register && reg.is_gpr64())
      .then(|| Reg::try_from(reg.number()).ok())?
}

#[cfg(desktop_locators)]
#[derive(Clone, Copy)]
pub(crate) struct Copied {
   pub step: usize,
   pub dest: Val,
   pub src:  Val,
   pub len:  usize,
}

#[cfg(desktop_locators)]
pub(crate) fn rep_movsb(ix: &Index<'_>, step: &Step) -> bool {
   matches!(step.native, Native::X86(iced_x86::Mnemonic::Movsb))
      && ix
         .image
         .read(step.at, usize::from(step.len))
         .is_some_and(|code| {
            iced_x86::Decoder::new(64, code, iced_x86::DecoderOptions::NONE)
               .decode()
               .has_rep_prefix()
         })
}

#[cfg(desktop_locators)]
pub(crate) fn copies(ix: &Index<'_>, steps: &[Step], regs: &[Regs]) -> Vec<Copied> {
   const RDI: Reg = 7;
   const RSI: Reg = 6;
   const RCX: Reg = 1;
   let (Some(dest), Some(src), Some(len)) = (ix.isa.arg(0), ix.isa.arg(1), ix.isa.arg(2)) else {
      return Vec::new();
   };
   steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         if ix.image.format == phoenix_hook::image::Format::Pe
            && matches!(step.native, Native::Arm64(_))
            && let Op::Call(target) | Op::Jump(target) = step.op
            && !ix.is_block_copy(target)
         {
            return None;
         }
         let (to, from, bytes) = match step.native {
            _ if rep_movsb(ix, step) => (RDI, RSI, RCX),
            Native::Arm64(Insn::Br { .. }) => (dest, src, len),
            _ if flow::calls(step) || matches!(step.op, Op::Jump(_)) => (dest, src, len),
            _ => return None,
         };
         let Val::Imm(bytes) = regs[at][usize::from(bytes)] else {
            return None;
         };
         Some(Copied {
            step: at,
            dest: regs[at][usize::from(to)],
            src:  regs[at][usize::from(from)],
            len:  usize::try_from(bytes).ok()?,
         })
      })
      .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
   Desktop,
   Mobile,
}

pub mod mobile;
pub mod mobile_theme;

const DESKTOP: &[Family] = &[Family::Desktop];
const MOBILE: &[Family] = &[Family::Mobile];
const ALL: &[Family] = &[Family::Desktop, Family::Mobile];

pub struct Locator {
   pub name:     &'static str,
   pub families: &'static [Family],
   pub run:      for<'ix> fn(&'ix Index<'ix>) -> Found<String>,
}

#[cfg(desktop_locators)]
const fn redraw_desktop(ix: &Index<'_>) -> bool {
   use crate::index::Isa;
   use phoenix_hook::image::Format;
   matches!(ix.isa, Isa::X86_64 { .. })
      || matches!((ix.isa, ix.image.format), (Isa::Aarch64, Format::MachO))
}

pub const LOCATORS: &[Locator] = &[
   Locator {
      name:     "access gate",
      families: DESKTOP,
      run:      |ix| access_gate(ix).map(|func| format!("{func:?}")),
   },
   Locator {
      name:     "access evaluator",
      families: MOBILE,
      run:      |ix| mobile::access_evaluator(ix).map(|func| format!("{func:#x}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "build expiry",
      families: DESKTOP,
      run:      |ix| build_expiry::state(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "installed build",
      families: DESKTOP,
      run:      |ix| installed_build::only_newer(ix).map(|found| format!("{found:x?}")),
   },
   Locator {
      name:     "media fetch",
      families: DESKTOP,
      run:      |ix| media_fetch(ix).map(|func| format!("{func:?}")),
   },
   Locator {
      name:     "spotify auto pause",
      families: DESKTOP,
      run:      |ix| spotify::auto_pause(ix).map(|patch| format!("{patch:x?}")),
   },
   Locator {
      name:     "spotify idle activity",
      families: DESKTOP,
      run:      |ix| spotify::idle_activity(ix).map(|patch| format!("{patch:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "gpui builders",
      families: DESKTOP,
      run:      |ix| {
         let found = gpui::gpui(ix)?;
         if found.div_push_any.is_none() || found.str_into_any.is_none() {
            return Err(format!("no div_push_any or str_into_any in {found:x?}"));
         }
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "gpui text styles",
      families: DESKTOP,
      run:      |ix| {
         let style = gpui_layout::gpui_layouts(ix, &gpui::gpui(ix)?)?.style;
         match (
            style.font_weight,
            style.font_style,
            style.underline,
            style.strikethrough,
         ) {
            (Some(weight), Some(italic), Some(underline), Some(strike)) => {
               Ok(format!(
                  "family +{:#x}, weight +{weight:#x}, style +{italic:#x}, underline \
                   {underline:x?}, strikethrough {strike:x?}",
                  style.font_family
               ))
            },
            missing => Err(format!("text styles missing from {missing:x?}")),
         }
      },
   },
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   Locator {
      name:     "composer buttons",
      families: DESKTOP,
      run:      |ix| {
         let bar = composer::composer_buttons(ix)?;
         let emoji = composer::composer_emoji(ix, bar)?;
         Ok(emoji.map_or_else(
            || format!("{bar:#x}"),
            |emoji| format!("{bar:#x}, emoji button {emoji:#x}"),
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "composer insertion",
      families: DESKTOP,
      run:      |ix| gpui::composer_input::locate(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "rich text focus",
      families: DESKTOP,
      run:      |ix| gpui::composer_input::focus(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "message header",
      families: DESKTOP,
      run:      |ix| header::message_header(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "header name color",
      families: DESKTOP,
      run:      |ix| {
         header::message_header(ix)
            .and_then(|found| header::name_color(ix, &found))
            .map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "header text",
      families: DESKTOP,
      run:      |ix| {
         if !redraw_desktop(ix) {
            return Ok("unsupported desktop target".to_owned());
         }
         header::message_header(ix)
            .and_then(|found| header::node_text(ix, &found))
            .map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "header image",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, Isa::X86_64 { .. }) {
            return Ok("unsupported desktop target".to_owned());
         }
         header::message_header(ix)
            .and_then(|found| header::node_image(ix, &found))
            .map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "header tooltip",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, Isa::X86_64 { .. }) {
            return Ok("unsupported desktop target".to_owned());
         }
         header::message_header(ix)
            .and_then(|found| header::node_tooltip(ix, &found))
            .map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "composer gift",
      families: DESKTOP,
      run:      |ix| composer::composer_gift(ix).map(|patch| format!("{patch:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "native text fields",
      families: DESKTOP,
      run:      |ix| {
         fields::text_fields(ix).map(|found| {
            format!(
               "single={:#x}, multi={:#x}, ti={:#x}, ta={:#x}, get={:#x}, set={:#x}{} {:x?}",
               found.cx_new_single,
               found.cx_new_multiline,
               found.text_input_new,
               found.text_area_new,
               found.text_get,
               found.set_value,
               match found.set_value_arg {
                  fields::ValueArg::Borrowed => "",
                  fields::ValueArg::Windowless => " (no window)",
                  fields::ValueArg::Promoted => " (data, len)",
               },
               found.layout,
            )
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "dismiss stack",
      families: DESKTOP,
      run:      |ix| dismiss_stack::dismiss_stack(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "radio group",
      families: DESKTOP,
      run:      |ix| hosted::radio::radio(ix).map(|found| hosted::shown(found.as_ref())),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "segmented control",
      families: DESKTOP,
      run:      |ix| hosted::segmented::segmented(ix).map(|found| hosted::shown(found.as_ref())),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "progress bar",
      families: DESKTOP,
      run:      |ix| hosted::progress::progress(ix).map(|found| hosted::shown(found.as_ref())),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "slider",
      families: DESKTOP,
      run:      |ix| hosted::slider::slider(ix).map(|found| hosted::shown(found.as_ref())),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "checkbox",
      families: DESKTOP,
      run:      |ix| hosted::checkbox::checkbox(ix).map(|found| hosted::shown(found.as_ref())),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "text badge",
      families: DESKTOP,
      run:      |ix| hosted::badge::text_badge(ix).map(|found| hosted::shown(found.as_ref())),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "mana select",
      families: DESKTOP,
      run:      |ix| select::select(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "svg builders",
      families: DESKTOP,
      run:      |ix| svg::svg_builders(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "asset loader",
      families: DESKTOP,
      run:      |ix| svg::asset_load(ix).map(|func| format!("{func:#x}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "emoji sheet lookup",
      families: DESKTOP,
      run:      |ix| svg::emoji_sheet_url(ix).map(|func| format!("{func:#x}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "gif picker",
      families: DESKTOP,
      run:      |ix| gif_picker::gif_picker(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "gif send",
      families: DESKTOP,
      run:      |ix| gif_picker::gif_send(ix).and_then(|func| hookable(ix, func)),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "voice join",
      families: DESKTOP,
      run:      |ix| {
         let found = voice_join::voice_join(ix)?;
         for &join in &found.joins {
            hookable(ix, join)?;
         }
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "stay after forward",
      families: DESKTOP,
      run:      |ix| forward::stay_after_forward(ix).map(|patch| format!("{patch:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "unloaded user check",
      families: DESKTOP,
      run:      |ix| user_link::open_unloaded_users(ix).map(|patch| format!("{patch:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "quick reaction take",
      families: DESKTOP,
      run:      |ix| reactions::quick_reaction_take(ix).map(|at| format!("{at:#x}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "reaction polls",
      families: DESKTOP,
      run:      |ix| {
         reactions::reaction_polls(ix)?
            .iter()
            .map(|found| hookable(ix, found.poll).map(|poll| format!("{poll} {found:x?}")))
            .collect::<Found<Vec<_>>>()
            .map(|polls| polls.join(", "))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "burst entry",
      families: DESKTOP,
      run:      |ix| {
         let found = reactions::burst_entry(ix, &reactions::reaction_polls(ix)?)?;
         Ok(format!(
            "entry {}, has reacted {}",
            hookable(ix, found.entry)?,
            hookable(ix, found.has_reacted)?
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "call buttons",
      families: DESKTOP,
      run:      |ix| calls::call_buttons(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sticker send",
      families: DESKTOP,
      run:      |ix| sticker::sticker_send(ix).and_then(|func| hookable(ix, func)),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sticker queue",
      families: DESKTOP,
      run:      |ix| sticker::sticker_queue(ix).and_then(|func| hookable(ix, func)),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sticker gates",
      families: DESKTOP,
      run:      |ix| sticker::locked_gates(ix).map(|patches| format!("{patches:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sticker picker close",
      families: DESKTOP,
      run:      |ix| sticker::picker_close(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sticker lock badges",
      families: DESKTOP,
      run:      |ix| sticker::lock_badges(ix).map(|patches| format!("{patches:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sticker picker upsells",
      families: DESKTOP,
      run:      |ix| sticker::picker_upsells(ix).map(|patches| format!("{patches:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sticker server icons",
      families: DESKTOP,
      run:      |ix| {
         sticker::server_icons(ix).and_then(|found| {
            Ok(format!(
               "rail {}, header {}, from_str {:#x}",
               hookable(ix, found.rail)?,
               hookable(ix, found.header)?,
               found.from_str
            ))
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "stream quality",
      families: DESKTOP,
      run:      |ix| {
         stream::stream_quality(ix).and_then(|found| {
            let hd = match found.hd {
               stream::HdGate::Check(at) => format!("check {}", hookable(ix, at)?),
               stream::HdGate::Feature(at) => format!("feature {}", hookable(ix, at)?),
            };
            let perks = hookable(ix, found.perks)?;
            Ok(format!(
               "hd {hd}, perks={perks}, mid=+{:#x}, high=+{:#x}",
               found.stream_mid, found.stream_high
            ))
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "stream shape",
      families: DESKTOP,
      run:      |ix| {
         stream_picture::shape(ix).and_then(|found| {
            Ok(format!("{}, stream=+{:#x}", hookable(ix, found.settle)?, found.is_stream))
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "stream menus",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            let menu = menu::message_context_menu(ix)?;
            let menus = stream_menu::stream_menus(ix, menu.layout.size, menu.props_new)?;
            let quality = menus.quality?;
            hookable(ix, quality.rows)?;
            let camera = menus.camera?;
            hookable(ix, camera.rows)?;
            let start = menus.start?;
            hookable(ix, start.boxed)?;
            Ok(format!(
               "{quality:x?}, {start:x?}, watched={:#x}, camera={camera:x?}",
               menus.watched?
            ))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "folder menu",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            let menu = menu::message_context_menu(ix)?;
            let server = menu::target_menus(ix, menu.layout.size)?.guild?;
            let items = server.items.ok_or("the server menu has no item rows")?;
            let found = folder_menu::folder_menu(ix, server.build, items)?;
            Ok(format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "camera picture",
      families: DESKTOP,
      run:      |ix| camera::picture_decoder(ix).and_then(|at| hookable(ix, at)),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "stream upscaler",
      families: DESKTOP,
      run:      |ix| {
         stream_picture::upscale(ix).and_then(|found| {
            Ok(format!(
               "{}, renew={:#x}, platform={:#x}",
               hookable(ix, found.mode)?,
               found.refresh,
               found.platform
            ))
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "go live",
      families: DESKTOP,
      run:      |ix| go_live::go_live(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "voice codecs",
      families: DESKTOP,
      run:      |ix| stream_codec::codec_writer(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "state resend",
      families: DESKTOP,
      run:      |ix| resend::resend(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "message context menu",
      families: DESKTOP,
      run:      |ix| menu::message_context_menu(ix).map(|menu| format!("{menu:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "target context menus",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            let item = menu::message_context_menu(ix)?.layout.size;
            let menus = menu::target_menus(ix, item)?;
            for (what, menu) in
               [("person", &menus.user), ("channel", &menus.channel), ("server", &menus.guild)]
            {
               menu.as_ref().map_err(|err| format!("{what} menu: {err}"))?;
            }
            Ok(format!("{menus:x?}"))
         }
      },
   },
   Locator {
      name:     "menu submenu",
      families: DESKTOP,
      run:      |ix| menu::submenu(ix).map(|layout| format!("{layout:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "pane commands",
      families: DESKTOP,
      run:      |ix| chat::pane_commands(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "hover delete",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            hover_delete::hover_delete(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "delete ask",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            hover_delete::delete_ask(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "reply start",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            chat::reply_start(ix).map(|start| format!("{start:#x}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "clickable",
      families: DESKTOP,
      run:      |ix| clickable::clickable(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "commands",
      families: DESKTOP,
      run:      |ix| commands::commands(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "built-in commands",
      families: DESKTOP,
      run:      |ix| {
         let table = commands::builtin_table(ix)?;
         let code = commands::builtin_code(ix, &table)?;
         let run = commands::builtin_run(ix, &code)?;
         let submit = commands::submit(ix)?;
         let lookup = commands::builtin_lookup(ix, &table, &run, submit)?;
         let used = commands::builtin_analytics(ix, &lookup)?;
         Ok(format!(
            "{} {code:x?} {run:x?} {submit:x?} {lookup:x?} {used:x?}",
            table.names.join(" ")
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "built-in command lists",
      families: DESKTOP,
      run:      |ix| {
         let table = commands::builtin_table(ix)?;
         let code = commands::builtin_code(ix, &table)?;
         let choices = commands::builtin_choices(ix, &code)?;
         let options = commands::builtin_option_layout(ix, &choices)?;
         let sections = commands::builtin_sections(ix, &table, &code)?;
         Ok(format!("{choices:x?} {options:x?} {sections:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "client new",
      families: DESKTOP,
      run:      |ix| commands::client_new(ix).map(|func| format!("{func:#x}")),
   },
   Locator {
      name:     "staff flag",
      families: ALL,
      run:      |ix| staff::staff(ix).map(|staff| staff.to_string()),
   },
   Locator {
      name:     "color tables",
      families: MOBILE,
      run:      |ix| {
         mobile_theme::color_tables(ix).map(|found| {
            let cell = found.cell;
            let mirrors = found
               .mirrors
               .iter()
               .map(|mirror| format!("{:#x}", mirror.at))
               .collect::<Vec<String>>()
               .join(", ");
            format!(
               "table {:#x}, size {:#x} ({} slots), {} names, template {:#x} (base {}), cell \
                {:#x} getter {:#x} (base +{:#x}, bytes +{:#x} +{:#x}, tag +{:#x}, colors \
                +{:#x}), mirrors [{mirrors}]",
               found.table.at,
               found.size,
               found.size / mobile_theme::SLOT,
               found.names.len(),
               found.template.slot,
               found.template.base,
               cell.key,
               cell.getter,
               cell.base,
               cell.saturation,
               cell.contrast,
               cell.tag,
               cell.colors
            )
         })
      },
   },
   Locator {
      name:     "viewer star",
      families: MOBILE,
      run:      |ix| {
         if ix.isa != crate::index::Isa::Aarch64 {
            return Ok("arm64 only".to_owned());
         }
         mobile::viewer_star(ix)
            .map(|patches| patches.map(|patch| format!("{:#x}", patch.site)).join(", "))
      },
   },
   Locator {
      name:     "emoji check",
      families: ALL,
      run:      |ix| {
         emoji_check(ix).map(|check| {
            let line = format!("{:#x}, intention +{:#x}", check.func, check.intention);
            if (check.context, check.args) == (1, 2) {
               line
            } else {
               format!("{line}, context arg {}, {} args", check.context, check.args)
            }
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "profile roles",
      families: DESKTOP,
      run:      |ix| profile_roles::expand_roles(ix).map(|patches| format!("{patches:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "video fallbacks",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format == phoenix_hook::image::Format::Elf {
            video::video_fallbacks(ix).map(|found| format!("{found:x?}"))
         } else {
            Ok("not a Linux build".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "video HTTP source check",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format == phoenix_hook::image::Format::Elf
            && matches!(ix.isa, crate::index::Isa::X86_64 { win64: false })
         {
            video::http_source_check(ix).map(|patch| format!("{patch:x?}"))
         } else {
            Ok("not a Linux x86-64 build".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "member row",
      families: DESKTOP,
      run:      |ix| rows::member_row(ix).map(|row| format!("{row:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "member node row",
      families: DESKTOP,
      run:      |ix| {
         match rows::member_row(ix)? {
            rows::MemberRow {
               func,
               name: rows::MemberName::Calls { .. },
               ..
            } => rows::node_row(ix, func).map(|row| format!("{row:x?}")),
            rows::MemberRow {
               name: rows::MemberName::Builder { .. },
               ..
            } => Ok("rows are nodes".to_owned()),
            _ => Ok("not located on arm64".to_owned()),
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "dm row",
      families: DESKTOP,
      run:      |ix| rows::dm_row(ix).map(|row| format!("{row:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "message row",
      families: DESKTOP,
      run:      |ix| message::message_row(ix).map(|row| format!("{row:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "message to_value",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 serializes through the writer".to_owned())
         } else {
            message::message_json(ix)
               .map(|found| format!("{found:x?}"))
               .or_else(|value| {
                  message::message_writer(ix)
                     .map(|found| format!("writer {found:x?}"))
                     .map_err(|writer| format!("{value}; {writer}"))
               })
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "scroll handle",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            scroll::scroll_handle(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "wheel line height",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format != phoenix_hook::image::Format::Elf {
            Ok(wheel::LINUX_ONLY.to_owned())
         } else if ix.isa == crate::index::Isa::Aarch64 {
            Ok(wheel::X86_ONLY.to_owned())
         } else {
            wheel::wheel(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "window decorations",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format != phoenix_hook::image::Format::Elf {
            return Ok(titlebar::LINUX_ONLY.to_owned());
         }
         let found = titlebar::decorations(ix)?;
         Ok(format!(
            "wayland {}, x11 {}",
            hookable(ix, found.wayland)?,
            hookable(ix, found.x11)?
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "message fade",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            message_fade::message_fade(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "post bar",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            post_bar::post_bar(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "post bar fill",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            post_bar::post_fill(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "own drawing",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            let drawn = post_bar::post_fill(ix)?.drawn;
            let child_node = header::message_header(ix)?.child_node;
            own_drawing::own_drawing(ix, drawn, child_node).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "render blur",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            blur::blur(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "mouse move",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            scroll::mouse_move(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "selectable text",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            selectable::selectable(ix).map(|found| format!("{found:x?}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "selection copy",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            Ok("arm64 not supported yet".to_owned())
         } else {
            selectable::copy_selection(ix).map(|copy| format!("{copy:#x}"))
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "GPUI shortcuts",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format == phoenix_hook::image::Format::MachO
            || matches!(ix.isa, crate::index::Isa::X86_64 { .. })
         {
            gpui::keystroke_dispatch(ix).map(|found| {
               format!(
                  "dispatch {:#x}, drop {:#x}",
                  found.dispatch, found.drop_event
               )
            })
         } else {
            Ok("legacy shortcuts on this platform".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "window validation",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format == phoenix_hook::image::Format::Pe {
            gpui::window_validation(ix)
               .map(|found| format!("+{:#x}, forced by {:#x}", found.offset, found.message))
         } else {
            Ok("not a Windows build".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "message body",
      families: DESKTOP,
      run:      |ix| {
         message::message_row(ix)
            .and_then(|row| message::message_body(ix, row.func))
            .map(|body| format!("{body:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings label",
      families: DESKTOP,
      run:      |ix| {
         settings::settings_label(ix).map(|label| {
            format!(
               "{:#x} (id {:#x}, suffix {:#x})",
               label.name, label.id, label.suffix
            )
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings visibility",
      families: DESKTOP,
      run:      |ix| {
         settings::settings_visibility(ix).map(|guards| {
            guards
               .iter()
               .map(|guard| {
                  format!(
                     "{:#x} (imm8 {:#x}, page {})",
                     guard.cmp,
                     guard.imm8(),
                     guard.page()
                  )
               })
               .collect::<Vec<_>>()
               .join(", ")
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings section",
      families: DESKTOP,
      run:      |ix| {
         settings::settings_section(ix).map(|section| {
            let args = match section.args {
               settings::SectionArgs::Direct => "",
               settings::SectionArgs::Captured => ", captured arguments",
            };
            format!(
               "{:#x} (page +{:#x}{args})",
               section.func, section.page_offset
            )
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings sidebar rows",
      families: DESKTOP,
      run:      |ix| {
         let section = settings::settings_section(ix)?;
         let rows = settings::settings_sidebar_rows(ix, section.page_offset)?;
         Ok(format!(
            "{rows:x?}, hooks {}, {}, {}",
            hookable(ix, rows.sidebar)?,
            hookable(ix, rows.selected).or_else(|err| {
               match (rows.selected_via, ix.isa) {
                  (Some(slot), _) => Ok(format!("through {slot:#x}")),
                  (None, crate::index::Isa::Aarch64) => {
                     Ok(format!("call {:#x} rewritten", rows.selected_call))
                  },
                  (None, _) => Err(err),
               }
            })?,
            match rows.push {
               settings::Push::Call(push) => hookable(ix, push)?,
               settings::Push::Inline { .. } => "rows put in by hand".to_owned(),
            }
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings sidebar group",
      families: DESKTOP,
      run:      |ix| {
         let section = settings::settings_section(ix)?;
         let rows = settings::settings_sidebar_rows(ix, section.page_offset)?;
         settings::settings_sidebar_group(ix, &rows).map(|group| format!("{group:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings title",
      families: DESKTOP,
      run:      |ix| {
         let section = settings::settings_section(ix)?;
         let title = settings::settings_title(ix, section.page_offset)?;
         Ok(format!(
            "name {:#x}, translate {:#x}, header {}, call {:#x}, {} arg {}",
            title.name,
            title.translate,
            hookable(ix, title.header)?,
            title.call,
            if title.takes_page { "page" } else { "state" },
            title.state_arg
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings page changed",
      families: DESKTOP,
      run:      |ix| {
         settings::settings_section(ix)
            .and_then(|section| settings::settings_page_changed(ix, section.page_offset))
            .and_then(|func| hookable(ix, func))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings page select",
      families: DESKTOP,
      run:      |ix| {
         let section = settings::settings_section(ix)?;
         let changed = settings::settings_page_changed(ix, section.page_offset)?;
         let pages = settings::settings_page_select(ix, section.page_offset, changed)?;
         Ok(format!(
            "setter {:#x}, select {}",
            pages.setter,
            hookable(ix, pages.select)?
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "settings layer",
      families: DESKTOP,
      run:      |ix| settings::settings_layer(ix).map(|func| format!("{func:#x}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "animation frame",
      families: DESKTOP,
      run:      |ix| modal::animation_frame(ix).map(|func| format!("{func:#x}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "GPUI view notify",
      families: DESKTOP,
      run:      |ix| {
         if redraw_desktop(ix) {
            gpui::view_notify(ix).map(|found| format!("{found:x?}"))
         } else {
            Ok("unsupported desktop target".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "GPUI app borrow",
      families: DESKTOP,
      run:      |ix| {
         if redraw_desktop(ix) {
            gpui::app_borrow(ix).map(|found| format!("{found:x?}"))
         } else {
            Ok("unsupported desktop target".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "GPUI linux loop",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format == phoenix_hook::image::Format::Elf
            && matches!(ix.isa, crate::index::Isa::X86_64 { win64: false })
         {
            gpui::linux_event_loop(ix).map(|found| format!("{found:x?}"))
         } else {
            Ok("Linux x86-64 only".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "GPUI linux clipboard",
      families: DESKTOP,
      run:      |ix| {
         if ix.image.format == phoenix_hook::image::Format::Elf
            && matches!(ix.isa, crate::index::Isa::X86_64 { win64: false })
         {
            clipboard::clipboard(ix).map(|found| format!("{found:x?}"))
         } else {
            Ok("Linux x86-64 only".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "mana theme",
      families: DESKTOP,
      run:      |ix| {
         mana_theme::mana_theme(ix).and_then(|found| {
            Ok(format!(
               "set_global {}, pool {:#x}, pool_set {}, sync {:#x}, drop {:#x}, size {:#x}, \
                get_mut {:#x}, colors {:#x} of {:#x}, {:x?}",
               hookable(ix, found.set_global)?,
               found.sync_pool,
               match found.pool_set {
                  Some(pool_set) => hookable(ix, pool_set)?,
                  None => "none".to_owned(),
               },
               found.sync_theme,
               found.drop_in_place,
               found.size,
               found.get_mut,
               found.colors_size,
               found.table_size,
               found.layout,
            ))
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "scene draw",
      families: DESKTOP,
      run:      |ix| {
         mana_theme::scene_draw(ix).and_then(|found| {
            let entry = if found.entry == found.draw {
               "draw".to_owned()
            } else {
               hookable(ix, found.entry)?
            };
            let offset =
               |at: Option<usize>| at.map_or_else(|| "off".to_owned(), |at| format!("+{at:#x}"));
            Ok(format!(
               "draw {}, entry {entry}, quads +{:#x}, shadows {}, clips {}, layers {}",
               hookable(ix, found.draw)?,
               found.quads,
               offset(found.shadows),
               offset(found.clips),
               offset(found.layers.map(|layers| layers.list)),
            ))
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "window frames",
      families: DESKTOP,
      run:      |ix| {
         if matches!(ix.isa, crate::index::Isa::X86_64 { .. })
            && ix.image.format != phoenix_hook::image::Format::MachO
         {
            frames::window_frames(ix).and_then(|found| {
               Ok(format!(
                  "present {}, needs_present +{:#x}, damage_switch {:#x}",
                  hookable(ix, found.present)?,
                  found.needs_present,
                  found.damage_switch
               ))
            })
         } else {
            Ok("Windows and Linux x86-64 only".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "optimistic delete",
      families: DESKTOP,
      run:      |ix| {
         settings::optimistic_delete_of(ix).map(|found| {
            let deletes = found.deletes.iter().map(|func| format!("{func:#x}"));
            let ephemeral = |dismisses| if dismisses { " ephemeral" } else { "" };
            format!(
               "{} {:?}{} (sibling {:#x} {:?}{})",
               deletes.collect::<Vec<_>>().join(", "),
               found.deletes_ids,
               ephemeral(found.deletes_ephemeral),
               found.sibling,
               found.sibling_ids,
               ephemeral(found.sibling_ephemeral)
            )
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "pending delete",
      families: DESKTOP,
      run:      |ix| {
         pending::pending_delete(ix).map(|found| {
            let copy = found.announced.map_or_else(String::new, |copy| {
               format!(
                  ", copy {:#x} announcing {:#x} through {:#x}",
                  copy.remove, copy.event, copy.notify
               )
            });
            let remove = found
               .remove
               .map_or_else(|| "no replay removal".to_owned(), |at| format!("remove {at:#x}"));
            format!("record {:#x}, {remove}{copy}", found.record)
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "views",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            return Ok("arm64 not supported yet".to_owned());
         }
         let found = views::views(ix)?;
         let known = ["user_panel_view::PanelView", "pane::ChatPaneView"]
            .iter()
            .filter_map(|suffix| {
               found
                  .entries
                  .iter()
                  .find(|entry| entry.name.ends_with(suffix))
                  .map(|entry| hookable(ix, entry.render).map(|at| format!("{suffix} {at}")))
            })
            .collect::<Found<Vec<String>>>()?;
         Ok(format!(
            "{} named ({} entities, {} checked), {} unnamed of {} calls, cached {:#x}, \
             placeholder {:#x}, update {:#x}; {}",
            found.entries.len(),
            found.entries.iter().filter(|entry| entry.entity).count(),
            found.checked,
            found.unnamed.len(),
            found.calls,
            found.cached,
            found.placeholder,
            found.update,
            known.join(", ")
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "user panel",
      families: DESKTOP,
      run:      |ix| {
         let found = user_panel::user_panels(ix, modal::div_id(ix)?)?;
         hookable(ix, found.render).map(|render| {
            format!(
               "render {render} ({} args), wrap call {:#x} to {:#x}, anchor {}, account pair {}",
               found.args,
               found.wrap,
               found.wrapper,
               found.anchor,
               if found.account_pair { "in a Div" } else { "elsewhere, own row" }
            )
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "front session",
      families: DESKTOP,
      run:      |ix| {
         let panel = user_panel::user_panels(ix, modal::div_id(ix)?)?;
         let found = front_account::front_session(ix, panel.render, panel.args)?;
         Ok(format!(
            "accessor {:#x} (window field {:#x}, args {} and {}), reads {:?}",
            found.accessor, found.field, found.window, found.app, found.reads
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "user panel slot",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, Isa::X86_64 { .. }) {
            return Ok("unsupported desktop target".to_owned());
         }
         let panel = user_panel::user_panels(ix, modal::div_id(ix)?)?;
         let found = voice_slot::voice_slot(ix, panel.render)?;
         Ok(format!("{:#x}, {} a call", found.slot, if found.gate.is_some() { "opened without" } else { "needs" }))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "sound volume",
      families: DESKTOP,
      run:      |ix| {
         sounds::play(ix)
            .and_then(|play| hookable(ix, play))
            .map(|play| format!("play {play}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "mention colors",
      families: DESKTOP,
      run:      |ix| {
         mention_color::mention_color(ix).and_then(|found| {
            (found.span_at.is_some() || found.run.is_some())
               .then(|| format!("{found:x?}"))
               .ok_or_else(|| "the span lookup is inlined, mention text keeps its color".to_owned())
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "composer mention",
      families: DESKTOP,
      run:      |ix| {
         mention_color::composer_mention(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "member header",
      families: DESKTOP,
      run:      |ix| {
         mention_color::composer_mention(ix)
            .and_then(|found| mention_color::member_group(ix, found.colors))
            .map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "mention avatar",
      families: DESKTOP,
      run:      |ix| {
         mention_color::mention_avatar(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "voice name",
      families: DESKTOP,
      run:      |ix| {
         voice_name::voice_name(ix).and_then(|found| {
            found
               .model
               .map(|_| format!("{found:x?}"))
               .ok_or_else(|| "name styles not found".to_owned())
         })
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "image viewer",
      families: DESKTOP,
      run:      |ix| {
         media_viewer::image_viewer(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "reaction pill",
      families: DESKTOP,
      run:      |ix| {
         reaction_pill::reaction_pill(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "list row",
      families: DESKTOP,
      run:      |ix| {
         rows::list_row(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "role menu",
      families: DESKTOP,
      run:      |ix| {
         role_menu::role_menu(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "dispatch observers",
      families: DESKTOP,
      run:      |ix| {
         gateway::dispatch_observers(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "gateway sink",
      families: DESKTOP,
      run:      |ix| {
         gateway::send(ix).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "plugin requests",
      families: DESKTOP,
      run:      |ix| {
         http::http_transport(ix)
            .and_then(|http| http::plugin_requests(ix, &http))
            .map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "own activity buttons",
      families: DESKTOP,
      run:      |ix| {
         if matches!(ix.isa, crate::index::Isa::X86_64 { .. })
            && ix.image.format == phoenix_hook::image::Format::Pe
         {
            own_buttons::own_buttons(ix).map(|found| format!("{found:x?}"))
         } else {
            Ok("Windows x86-64 only".to_owned())
         }
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "profile card",
      families: DESKTOP,
      run:      |ix| profile_card::profile_card(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "voice join request",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { win64: true }) {
            return Ok("Windows only".to_owned());
         }
         let found = voice_request::voice_request(ix)?;
         hookable(ix, found.session)?;
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "user volume",
      families: DESKTOP,
      run:      |ix| voice_volume::sites(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "call idle",
      families: DESKTOP,
      run:      |ix| {
         let dm = call_idle::dm_idle(ix)?;
         let afk = call_idle::guild_afk(ix)?;
         Ok(format!(
            "dm {}, afk move {}, afk disconnect {}",
            hookable(ix, dm)?,
            hookable(ix, afk.move_poll)?,
            hookable(ix, afk.disconnect_poll)?
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "pending counts",
      families: DESKTOP,
      run:      |ix| {
         let found = counts::pending_counts(ix)?;
         let badges = found
            .badges
            .funcs()
            .into_iter()
            .map(|badge| hookable(ix, badge))
            .collect::<Found<Vec<String>>>()?;
         Ok(format!(
            "badges {}, friend requests {}, message requests {:#x}",
            badges.join(", "),
            hookable(ix, found.friend_requests)?,
            found.message_requests
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "home count",
      families: DESKTOP,
      run:      |ix| {
         let found = counts::pending_counts(ix)?;
         hookable(ix, counts::home_count(ix, &found)?.func)
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "home badge",
      families: DESKTOP,
      run:      |ix| {
         let found = counts::pending_counts(ix)?;
         hookable(ix, counts::home_badge(ix, &found)?.func)
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "relationship counts",
      families: DESKTOP,
      run:      |ix| {
         counts::relationship_counts(ix)?
            .into_iter()
            .map(|tally| hookable(ix, tally))
            .collect::<Found<Vec<String>>>()
            .map(|tallies| tallies.join(", "))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "favorite media",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let found = favorite_media::favorite_media(ix)?;
         for func in [found.build, found.render, found.clickable, found.accessory] {
            hookable(ix, func)?;
         }
         if let Some(video) = &found.video {
            hookable(ix, video.render)?;
         }
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "favorite poster",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let found = favorite_media::favorite_media(ix)?;
         Ok(format!("{:x?}", favorite_media::poster(ix, &found)?))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "gif menu",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let found = gif_menu::gif_menu(ix)?;
         hookable(ix, found.build)?;
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "emoji menu",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let found = emoji_menu::emoji_menu(ix, &gif_menu::gif_menu(ix)?)?;
         hookable(ix, found.build)?;
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "emoji picker menu",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let item = menu::message_context_menu(ix)?.layout.size;
         let items = menu::target_menus(ix, item)?
            .guild?
            .items
            .ok_or("the server menu has no item rows")?;
         let picker = emoji_menu::picker_menu(ix, items.new, items.size)?;
         hookable(ix, picker.rows)?;
         hookable(ix, picker.emoji_picked)?;
         hookable(ix, picker.sticker_picked)?;
         Ok(format!("{picker:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "emoji shape",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let found = emoji_menu::emoji_shape(ix)?;
         hookable(ix, found.build)?;
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "gif item",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let found = gif_menu::gif_item(ix)?;
         hookable(ix, found.clone)?;
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "autocomplete",
      families: DESKTOP,
      run:      |ix| {
         if !matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
            return Ok("x86-64 only".to_owned());
         }
         let found = autocomplete::autocomplete(ix)?;
         hookable(ix, found.build)?;
         Ok(format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "avatar viewer",
      families: DESKTOP,
      run:      |ix| {
         let found = media_viewer::avatar_viewer(ix)?;
         Ok(format!(
            "build {}, items +{:#x}, hide options +{:#x}, copy +{:#x}, save +{:#x}",
            hookable(ix, found.build)?,
            found.items,
            found.hide_options,
            found.copy,
            found.save
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "dm list rows",
      families: DESKTOP,
      run:      |ix| {
         let found = dm_list::dm_list(ix)?;
         Ok(format!(
            "row {}, lookup {:#x}, channels {:#x}",
            hookable(ix, found.row)?,
            found.lookup,
            found.channels
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server list entry",
      families: DESKTOP,
      run:      |ix| {
         hookable(ix, rail::item(ix)?)
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server list entries",
      families: DESKTOP,
      run:      |ix| rail_entries::entries(ix, rail::item(ix)?).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server folders",
      families: DESKTOP,
      run:      |ix| rail_folders::folders(ix, rail::item(ix)?).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server list rows",
      families: DESKTOP,
      run:      |ix| {
         let item = rail::item(ix)?;
         rail_folders::rows(ix, item, rail_folders::folders(ix, item)?.open).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server list names",
      families: DESKTOP,
      run:      |ix| rail::tips(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server list drop zones",
      families: DESKTOP,
      run:      |ix| rail::drop_zone(ix).map(|found| format!("{found:#x}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server icon shape",
      families: DESKTOP,
      run:      |ix| blob_mask::blob_mask(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server list unread mark",
      families: DESKTOP,
      run:      |ix| rail_pill::pill(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "picture fit",
      families: DESKTOP,
      run:      |ix| {
         let layouts = gpui_layout::gpui_layouts(ix, &gpui::gpui(ix)?)?;
         image::img_builders(ix, layouts.div.interactivity_size)?
            .fit
            .map(|fit| format!("{fit:#x}"))
            .ok_or_else(|| "no fit field".to_owned())
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "deferred element",
      families: DESKTOP,
      run:      |ix| modal::deferred(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "loaded pictures",
      families: DESKTOP,
      run:      |ix| {
         image::forget_media(ix, &gpui::app_borrow(ix)?).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server folder grid",
      families: DESKTOP,
      run:      |ix| {
         let layouts = gpui_layout::gpui_layouts(ix, &gpui::gpui(ix)?)?;
         let img = image::img_builders(ix, layouts.div.interactivity_size)?;
         let found = folder_icon::folder_grid(ix, img.new)?;
         let id = found.check(ix.isa, || Ok(scale_fade::scale_fade(ix)?.layout))?;
         Ok(format!(
            "grid {} (args {:?}), layer {:#x} (mask {:#x}), source {:#x}, folder id {}, {:x?}, \
             {:x?}",
            hookable(ix, found.grid)?,
            found.args,
            found.layer,
            found.mask_size,
            found.source,
            found
               .folder_id
               .map_or_else(|| "kept as is".to_owned(), |folder_id| format!("{folder_id:#x}")),
            found.layout,
            id,
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server list heights",
      families: DESKTOP,
      run:      |ix| {
         let found = rail::list(ix)?;
         Ok(format!(
            "render {}, list at self+{:#x} (borrow +{:#x}), remeasure {:#x}",
            hookable(ix, found.render)?,
            found.field,
            found.borrow,
            found.remeasure
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "server tooltip",
      families: DESKTOP,
      run:      |ix| {
         let found = server_tooltip::tooltip(ix)?;
         Ok(format!(
            "render {}, server id at self+{:#x}",
            hookable(ix, found.render)?,
            found.guild
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "side panel",
      families: DESKTOP,
      run:      |ix| {
         side_panel::side_panel(ix, gpui::gpui(ix)?.div_new).map(|found| format!("{found:x?}"))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "page",
      families: DESKTOP,
      run:      |ix| {
         let found = side_panel::page(ix, gpui::gpui(ix)?.div_new)?;
         hookable(ix, found)
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "text end",
      families: DESKTOP,
      run:      |ix| text_end::text_end(ix).map(|found| format!("{found:x?}")),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "body layout",
      families: DESKTOP,
      run:      |ix| {
         let style = gpui_layout::gpui_layouts(ix, &gpui::gpui(ix)?)?.style;
         let sidebar = channel::channel_sidebar(ix)?;
         let found = body_layout::body_layout(ix, &sidebar, &style)?;
         Ok(format!("{} {found:x?}", hookable(ix, found.func)?))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "channel sidebar",
      families: DESKTOP,
      run:      |ix| {
         let found = channel::channel_sidebar(ix)?;
         let gate = match found.gate {
            channel::HandleGate::Call { covered, site } => {
               format!("covered {} (call {site:#x})", hookable(ix, covered)?)
            },
            channel::HandleGate::Field(patch) => {
               format!("covered flag {:#x} -> {:x?}", patch.site, &patch.patched[..patch.len])
            },
         };
         let workspace = found
            .workspace_site
            .map_or_else(String::new, |site| format!(" and inline at {site:#x}"));
         Ok(format!(
            "width {}, column {} (call {:#x}), publish {}{workspace}, {gate}, rail {:#x}",
            hookable(ix, found.width)?,
            hookable(ix, found.column)?,
            found.column_site,
            hookable(ix, found.publish)?,
            found.rail
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "channel row",
      families: DESKTOP,
      run:      |ix| {
         let row = channel::channel_row(ix)?;
         let (frame, entry) = if ix.isa == crate::index::Isa::Aarch64 {
            let setter = hookable(ix, row.setter)?;
            ("sp".to_owned(), format!(", setter {setter}, name [sp+{:#x}]", row.name))
         } else {
            (row.frame.to_string(), String::new())
         };
         Ok(format!(
            "{} (label call {:#x}, channel [{frame}+{:#x}], label +{:#x}, {}{entry})",
            hookable(ix, row.func)?,
            row.site,
            row.channel,
            row.label,
            row.args.map_or_else(
               || "no window".to_owned(),
               |args| format!("window +{:#x}, app +{:#x}", args.window, args.app)
            )
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "channel line",
      families: DESKTOP,
      run:      |ix| {
         let line = channel_line::channel_line(ix)?;
         Ok(format!(
            "{}, name {}, channel +{:#x}, type +{:#x}, muted +{:#x}, buttons +{:#x} +{:#x}",
            hookable(ix, line.func)?,
            hookable(ix, line.name)?,
            line.channel,
            line.kind,
            line.muted,
            line.buttons[0],
            line.buttons[1],
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "channel buttons",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa == crate::index::Isa::Aarch64 {
            return Ok("unsupported desktop target".to_owned());
         }
         let buttons = channel_line::channel_buttons(ix)?;
         Ok(format!(
            "{}, shown +{:#x}, channel +{:#x}, filled +{:#x}, badge +{:#x} ({} bytes)",
            hookable(ix, buttons.func)?,
            buttons.shown,
            buttons.channel,
            buttons.filled,
            buttons.badge,
            buttons.size,
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "channel row start slot",
      families: DESKTOP,
      run:      |ix| {
         if ix.isa != (crate::index::Isa::X86_64 { win64: true }) {
            return Ok("unsupported desktop target".to_owned());
         }
         let start = channel::channel_row_start(ix)?;
         Ok(format!("call {:#x}, slot +{:#x}", start.site, start.slot))
      },
   },
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   Locator {
      name:     "channel toolbar",
      families: DESKTOP,
      run:      |ix| {
         let found = channel::channel_toolbar(ix)?;
         Ok(format!(
            "button {}, append {}, id {:#x}, sizes {:#x}/{:#x}, click +{:#x}, {}",
            hookable(ix, found.button)?,
            hookable(ix, found.append)?,
            found.members_id,
            found.button_size,
            found.toolbar_size,
            found.on_click,
            if found.flag { "with flag" } else { "no flag" }
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "ready text",
      families: DESKTOP,
      run:      |ix| hookable(ix, ready_source(ix)?.text),
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "ready source",
      families: DESKTOP,
      run:      |ix| {
         let source = ready_source(ix)?;
         Ok(format!(
            "{} (text {})",
            hookable(ix, source.handler)?,
            hookable(ix, source.text)?
         ))
      },
   },
   #[cfg(desktop_locators)]
   Locator {
      name:     "ready supplemental",
      families: DESKTOP,
      run:      |ix| {
         let registry = ix.registry()?;
         let id = registry
            .id("READY_SUPPLEMENTAL")
            .ok_or("the registry has no READY_SUPPLEMENTAL")?;
         hookable(ix, ready::supplemental_parse(ix, registry.entry(id).handler)?)
      },
   },
   #[cfg(any(target_arch = "x86_64", target_os = "macos"))]
   Locator {
      name:     "resolve font",
      families: DESKTOP,
      run:      |ix| resolve_font(ix).and_then(|func| hookable(ix, func.start)),
   },
];

pub fn resolve_font<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   ix.literal(b"failed to resolve font")
      .callers()
      .one("resolve_font")
}

#[cfg(desktop_locators)]
pub const WINDOWS_RESTART_SCRIPT: &str = r#"
            $pidToWaitFor = $env:ZED_RESTART_PID
            $exePath = $env:ZED_RESTART_EXECUTABLE
            $argumentList = $env:ZED_RESTART_ARGUMENTS

            [Environment]::SetEnvironmentVariable("ZED_RESTART_PID", $null)
            [Environment]::SetEnvironmentVariable("ZED_RESTART_EXECUTABLE", $null)
            [Environment]::SetEnvironmentVariable("ZED_RESTART_ARGUMENTS", $null)

            while ($true) {
                $process = Get-Process -Id $pidToWaitFor -ErrorAction SilentlyContinue
                if (-not $process) {
                    if ([string]::IsNullOrEmpty($argumentList)) {
                        Start-Process -FilePath $exePath
                    } else {
                        Start-Process -FilePath $exePath -ArgumentList $argumentList
                    }
                    break
                }
                Start-Sleep -Seconds 0.1
            }
            "#;

#[cfg(desktop_locators)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RestartVars {
   Zed,
   Gpui,
}

#[cfg(desktop_locators)]
impl RestartVars {
   pub const SHIPPED: &str = "ZED_RESTART_";

   #[must_use]
   pub const fn prefix(self) -> &'static str {
      match self {
         Self::Zed => Self::SHIPPED,
         Self::Gpui => "GPUI_RESTART_",
      }
   }

   #[must_use]
   pub fn named(self, script: &str) -> String {
      script.replace(Self::SHIPPED, self.prefix())
   }
}

#[cfg(desktop_locators)]
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct RestartScript {
   pub at:   usize,
   pub len:  usize,
   pub vars: RestartVars,
}

#[cfg(desktop_locators)]
pub fn windows_restart_script(image: &Image<'_>) -> Found<RestartScript> {
   let mut found = Vec::new();
   for vars in [RestartVars::Zed, RestartVars::Gpui] {
      let script = vars.named(WINDOWS_RESTART_SCRIPT);
      found.extend(image.find_data(script.as_bytes()).into_iter().map(|at| {
         RestartScript {
            at,
            len: script.len(),
            vars,
         }
      }));
   }
   crate::one("Windows restart script", &found)
}

pub fn access_gate<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   const STUB: usize = 64;

   let mut pages = ix
      .literal(b"desktop_access_gate_blocked")
      .into_iter()
      .chain(ix.literal(b"access gate shown blocked"))
      .collect::<Vec<Func<'ix>>>();
   pages.sort_unstable_by_key(|func| func.start);
   pages.dedup_by_key(|func| func.start);
   if pages.is_empty() {
      return Err("access gate page matched 0 times".into());
   }
   let mut reads = pages
      .iter()
      .filter_map(|page| {
         let reads = page
            .calls()
            .windows(2)
            .filter_map(|pair| {
               let stub = ix.func(pair[0]).ok()?;
               (stub.size() <= STUB && stub.calls().first() == Some(&pair[1]))
                  .then(|| ix.func(pair[1]).ok())
                  .flatten()
            })
            .collect::<Vec<Func<'ix>>>();
         crate::one("access gate read", &reads)
            .or_else(|_| gate_read_by_cmp(ix, page))
            .ok()
      })
      .collect::<Vec<Func<'ix>>>();
   reads.sort_unstable_by_key(|func| func.start);
   reads.dedup_by_key(|func| func.start);

   crate::one("access gate read", &reads)
}

fn gate_read_by_cmp<'ix>(ix: &'ix Index<'ix>, page: &Func<'ix>) -> Found<Func<'ix>> {
   let ret = ix.isa.ret();
   let steps = page.steps();
   let mut reads = steps
      .iter()
      .enumerate()
      .filter_map(|(at, step)| {
         let Op::Call(target) = step.op else {
            return None;
         };
         let next = steps.get(at + 1)?;
         let tested = match zero_extend(next) {
            Some((dst, src)) if src == ret => {
               matches!(steps.get(at + 2)?.op, Op::Cmp { reg, value: 2 } if reg == dst)
            },
            _ => matches!(next.op, Op::Cmp { reg, value: 2 } if reg == ret),
         };
         tested.then(|| ix.func(target).ok()).flatten()
      })
      .collect::<Vec<Func<'ix>>>();
   reads.sort_unstable_by_key(|func| func.start);
   reads.dedup_by_key(|func| func.start);
   if reads.len() > 1 {
      let calls = page.calls();
      reads.retain(|read| calls.iter().filter(|&&call| call == read.start).count() >= 2);
   }

   crate::one("access gate read", &reads)
}

fn zero_extend(step: &Step) -> Option<(Reg, Reg)> {
   let Native::Arm64(Insn::Other(word)) = step.native else {
      return None;
   };
   if word & 0xFFFF_FC00 != 0x1200_1C00 {
      return None;
   }
   Some((u8::try_from(word & 0x1F).ok()?, u8::try_from((word >> 5) & 0x1F).ok()?))
}

pub const NO_GATE: [u8; 8] = [0x40, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6];

pub const RETURN_FALSE: [u8; 8] = [0x00, 0x00, 0x80, 0x52, 0xC0, 0x03, 0x5F, 0xD6];

pub const X86_RETURN_FALSE: [u8; 3] = [0x31, 0xC0, 0xC3];

pub fn access_enforced<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   const OPEN: usize = 3;
   const MOST: usize = 0x40;
   #[cfg(desktop_locators)]
   if matches!(ix.isa, crate::index::Isa::X86_64 { .. }) {
      return x86_access_enforced(ix);
   }
   let this = ix.isa.arg(0).ok_or("no first argument register")?;
   if let Ok(first) = access_gate(ix).and_then(|read| read.call(0))
      && enforced_shape(ix, &first.steps(), this)
   {
      return Ok(first);
   }
   let opens = |step: &Step| {
      matches!(step.op, Op::Call(_))
         || matches!(step.op, Op::Load { base, offset: 0, size: 8, .. } if base == this)
   };
   ix.heads(OPEN, |head| head.iter().any(opens))
      .filter(|func| func.size() <= MOST && enforced_shape(ix, &func.steps(), this))
      .one("client_access::enforced")
}

#[cfg(desktop_locators)]
pub fn access_enforced_patches(ix: &Index<'_>) -> Found<Vec<CodePatch>> {
   match access_enforced(ix) {
      Ok(func) => {
         let answer: &[u8] = match ix.isa {
            Isa::X86_64 { .. } => &X86_RETURN_FALSE,
            _ => &RETURN_FALSE,
         };
         answer
            .chunks(4)
            .enumerate()
            .map(|(at, code)| CodePatch::at(ix, func.start + at * 4, code))
            .collect()
      },
      Err(why) => inlined_enforced(ix).map_err(|inlined| format!("{why}; {inlined}")),
   }
}

#[cfg(desktop_locators)]
fn inlined_enforced(ix: &Index<'_>) -> Found<Vec<CodePatch>> {
   let source = ix.source("ops-surfaces/src/client_access.rs");
   let readers = ix
      .literal(b"-phoenix-app-access")
      .and(&source)
      .into_iter()
      .collect::<Vec<_>>();
   let mut funcs = source
      .into_iter()
      .chain(readers.iter().flat_map(Func::flat_callers))
      .collect::<Vec<_>>();
   funcs.sort_unstable_by_key(|func| func.start);
   funcs.dedup_by_key(|func| func.start);
   let mut sites = Vec::new();
   for func in &funcs {
      let steps = func.steps();
      for (at, step) in steps.iter().enumerate() {
         if flow::calls(step)
            && let Some((flag, patch)) = opens_unenforced(ix, &steps[at + 1..])
         {
            sites.push((flag, func.start, patch?));
         }
      }
   }
   let gates = sites
      .iter()
      .filter(|(_, func, _)| {
         ix.func(*func).is_ok_and(|func| {
            let calls = func.calls();
            readers.iter().any(|reader| calls.contains(&reader.start))
         })
      })
      .count();
   match sites[..] {
      [(flag, ..), ..] if gates >= 2 && sites.iter().all(|&(other, ..)| other == flag) => {
         Ok(sites.into_iter().map(|(.., patch)| patch).collect())
      },
      _ => {
         Err(format!(
            "client_access is inlined in {} places, {gates} before reading the experiment",
            sites.len()
         ))
      },
   }
}

#[cfg(desktop_locators)]
fn opens_unenforced(ix: &Index<'_>, after: &[Step]) -> Option<(isize, Found<CodePatch>)> {
   use iced_x86::Mnemonic;
   const WINDOW: usize = 4;
   const NOP: [u8; 4] = [0x1F, 0x20, 0x03, 0xD5];
   let ret = ix.isa.ret();
   let after = &after[..after.len().min(WINDOW)];
   let at = after.iter().position(|step| {
      matches!(
         step.op,
         Op::CmpMem { base, size: 1, value: 0, .. } | Op::Load { base, size: 1, .. } if base == ret
      )
   })?;
   if after[..at].iter().any(|step| {
      flow::calls(step)
         || step.writes & 1 << ret != 0
         || matches!(step.op, Op::Branch(_) | Op::Jump(_))
   }) {
      return None;
   }
   let branch = after.get(at + 1)?;
   let patch = |code: &[u8]| CodePatch::at(ix, branch.at, code);
   match (after[at].op, branch.native) {
      (Op::CmpMem { offset, .. }, Native::X86(Mnemonic::Jne)) => {
         let code: &[u8] = if branch.len == 2 {
            &[0xEB]
         } else {
            &[0x90, 0xE9]
         };
         Some((offset, patch(code)))
      },
      (
         Op::Load { reg, offset, .. },
         Native::Arm64(
            Insn::Tbz {
               rt,
               bit: 0,
               nonzero,
               target,
            }
            | Insn::Cbz {
               rt,
               nonzero,
               target,
               ..
            },
         ),
      ) if rt == reg => {
         let code = if nonzero {
            arm64_b(branch.at, target).map(u32::to_le_bytes)
         } else {
            Ok(NOP)
         };
         Some((offset, code.and_then(|code| patch(&code))))
      },
      _ => None,
   }
}

fn enforced_shape(ix: &Index<'_>, steps: &[Step], this: Reg) -> bool {
   const STUB: usize = 3;
   let steps = steps
      .iter()
      .flat_map(|step| {
         let Op::Call(stub) = step.op else {
            return vec![*step];
         };
         let mut inner = ix.outlined(stub, STUB).unwrap_or_default();
         let Some(last) = inner.last_mut() else {
            return vec![*step];
         };
         let Op::Jump(tail) = last.op else {
            return vec![*step];
         };
         last.op = Op::Call(tail);
         inner
      })
      .collect::<Vec<_>>();
   steps.iter().enumerate().any(|(at, load)| {
      let Op::Load {
         reg: state,
         base,
         offset: 0,
         size: 8,
      } = load.op
      else {
         return false;
      };
      let rest = match &steps[at + 1..] {
         [
            Step {
               op: Op::Offset { reg, base, .. },
               ..
            },
            Step {
               op: Op::Call(_), ..
            },
            rest @ ..,
         ] if *reg == this && *base == state => rest,
         _ => return false,
      };
      let [flag, one, bic, tail @ ..] = rest else {
         return false;
      };
      let (
         Op::Load {
            reg: flag,
            base: from,
            size: 1,
            ..
         },
         Op::Imm { reg: one, value: 1 },
      ) = (flag.op, one.op)
      else {
         return false;
      };
      base == this
         && from == this
         && matches!(
            bic.native,
            Native::Arm64(Insn::Bic { rd, rn, rm, wide: false })
               if rd == this && rn == one && rm == flag
         )
         && tail.iter().take(2).any(|step| step.op == Op::Ret)
   })
}

#[cfg(desktop_locators)]
fn x86_access_enforced<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   const ENFORCED: usize = 9;
   fn body<'st>(ix: &Index<'_>, head: &'st [Step]) -> &'st [Step] {
      match x86_frame(ix, head) {
         0 => head.get(1..).unwrap_or_default(),
         frame => &head[frame..],
      }
   }
   let this = ix.isa.arg(0).ok_or("no first argument register")?;
   ix.heads(3, |head| {
      match body(ix, head) {
         [
            Step {
               op: Op::Imm { reg: 0, .. },
               ..
            },
            ..,
         ] => true,
         [
            Step {
               op:
                  Op::Load {
                     reg,
                     base,
                     offset: 0,
                     size: 8,
                  },
               ..
            },
            ..,
         ] => *reg == this && *base == this,
         _ => false,
      }
   })
   .filter(|func| x86_enforced_shape(ix, body(ix, &func.head(ENFORCED + 2)), this))
   .one("client_access::enforced")
}

pub(crate) fn x86_frame(ix: &Index<'_>, head: &[Step]) -> usize {
   match head {
      [
         push,
         Step {
            op: Op::Move { dst: 5, src: 4 },
            ..
         },
         ..,
      ] if !matches!(ix.isa, Isa::Aarch64 | Isa::Thumb2)
         && ix.image.read(push.at, 1) == Some(&[0x55][..]) =>
      {
         2
      },
      _ => 0,
   }
}

#[cfg(desktop_locators)]
fn x86_enforced_shape(ix: &Index<'_>, body: &[Step], this: Reg) -> bool {
   use iced_x86::{
      Decoder,
      DecoderOptions,
      Instruction,
      Mnemonic,
      OpKind,
      Register,
   };
   let decode = |step: &Step| -> Option<Instruction> {
      let code = ix.image.read(step.at, usize::from(step.len))?;
      Some(Decoder::new(64, code, DecoderOptions::NONE).decode())
   };
   let tail = match body {
      [state, add, arg, tail @ ..]
         if matches!(
            (state.op, arg.op),
            (Op::Imm { reg: 0, .. }, Op::Move { dst, src: 0 }) if dst == this
         ) && decode(add).is_some_and(|insn| {
            insn.mnemonic() == Mnemonic::Add
               && insn.op0_register() == Register::RAX
               && insn.op1_kind() == OpKind::Memory
               && insn.memory_base().number() == usize::from(this)
               && insn.memory_index() == Register::None
               && insn.memory_displacement64() == 0
         }) =>
      {
         tail
      },
      [load, add, tail @ ..]
         if matches!(
            (load.op, add.op),
            (
               Op::Load { reg, base, offset: 0, size: 8 },
               Op::Offset { reg: to, base: from, offset: 1.. },
            ) if reg == this && base == this && to == this && from == this
         ) =>
      {
         tail
      },
      _ => return false,
   };
   let [call, flag, xor, _, ret] = tail else {
      return false;
   };
   matches!(
      (call.op, flag.op, ret.op),
      (
         Op::Call(_),
         Op::Load {
            reg: 0,
            base: 0,
            size: 1,
            ..
         },
         Op::Ret
      )
   ) && decode(xor).is_some_and(|insn| {
      insn.mnemonic() == Mnemonic::Xor
         && insn.op0_register() == Register::AL
         && insn.op1_kind() == OpKind::Immediate8
         && insn.immediate8() == 1
   })
}

#[cfg(desktop_locators)]
pub(crate) fn arm64_b(site: usize, target: usize) -> Found<u32> {
   const B: u32 = 0x1400_0000;
   const REACH: isize = 1 << 27;
   let delta = target.wrapping_sub(site).cast_signed();
   if !(-REACH..REACH).contains(&delta) || delta % 4 != 0 {
      return Err(format!(
         "{target:#x} is out of a branch's reach from {site:#x}"
      ));
   }
   let offset = u32::try_from((delta >> 2) & 0x03FF_FFFF).map_err(|err| err.to_string())?;
   Ok(B | offset)
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct LinuxPrimaryDisplay {
   pub primary_display: usize,
   pub displays:        usize,
}

#[cfg(desktop_locators)]
pub fn linux_primary_display(ix: &Index<'_>) -> Found<LinuxPrimaryDisplay> {
   const HEAD: usize = 16;
   let this = ix.isa.arg(0).ok_or("no first argument register")?;
   let slot = ix.isa.slot().ok_or("no return slot register")?;
   let displays_this = ix.isa.slot_arg(0).ok_or("no first argument register")?;
   let found = ix
      .heads(HEAD, |head| borrows_and_matches(head, this, slot).is_some())
      .iter()
      .filter_map(|func| {
         let borrow = borrows_and_matches(&func.head(HEAD), this, slot)?;
         let code_at = |at: usize| {
            ix.image
               .read_usize(at)
               .filter(|&func| ix.image.is_code(func))
         };
         let slots = ix
            .image
            .pointers_to(func.start)
            .into_iter()
            .filter(|&at| at >= 8 && code_at(at - 8).is_some() && code_at(at + 8).is_some())
            .collect::<Vec<_>>();
         let [at] = slots[..] else {
            return None;
         };
         let displays = code_at(at - 8)?;
         let displays_fn = ix.func(displays).ok()?;
         let returns_vec = returns_empty_vec(&displays_fn.steps(), slot);
         let same_cell = borrow_checks(&displays_fn.head(HEAD), displays_this)
            .any(|(_, _, offset)| offset == borrow);
         (returns_vec && same_cell).then_some(LinuxPrimaryDisplay {
            primary_display: func.start,
            displays,
         })
      })
      .collect::<Vec<_>>();
   crate::one("Linux primary_display", &found)
}

#[cfg(desktop_locators)]
fn returns_empty_vec(steps: &[Step], slot: Reg) -> bool {
   const ZERO: Reg = 31;
   let holders = steps.iter().fold(1u32 << slot, |holders, step| {
      match step.op {
         Op::Move { dst, src } if holders & (1 << src) != 0 => holders | 1 << dst,
         _ => holders,
      }
   });
   let held = |base: Reg| holders & (1 << base) != 0;
   let stores = |window: &[Step], at: isize, value: u64| {
      window.iter().any(|step| {
         matches!(step.op, Op::Store { value: stored, base, offset, size: 8 }
         if held(base) && offset == at && match stored {
            crate::index::Value::Imm(imm) => imm == value,
            crate::index::Value::Reg(reg) => value == 0 && reg == ZERO,
         })
      })
   };
   steps.windows(3).any(|window| {
      let pair = window.iter().any(|step| {
         let Op::StorePair {
            values: [ZERO, ptr],
            base,
            offset: 0,
            size: 8,
         } = step.op
         else {
            return false;
         };
         held(base)
            && window
               .iter()
               .any(|set| matches!(set.op, Op::Imm { reg, value: 8 } if reg == ptr))
      });
      (pair || stores(window, 0, 0) && stores(window, 8, 8)) && stores(window, 16, 0)
   })
}

#[cfg(desktop_locators)]
fn borrow_checks(head: &[Step], this: Reg) -> impl Iterator<Item = (usize, Reg, isize)> + '_ {
   head.iter().enumerate().filter_map(move |(at, step)| {
      let Op::Load {
         reg: flag,
         base,
         offset,
         size: 8,
      } = step.op
      else {
         return None;
      };
      let checked = head[at.saturating_sub(2)..head.len().min(at + 3)]
         .iter()
         .any(|near| matches!(near.op, Op::Imm { value, .. } if value == i64::MAX.cast_unsigned()));
      (base == this && checked).then_some((at, flag, offset))
   })
}

#[cfg(desktop_locators)]
fn borrows_and_matches(head: &[Step], this: Reg, slot: Reg) -> Option<isize> {
   if slot != this
      && head
         .iter()
         .any(|step| matches!(step.op, Op::Move { src, .. } if src == slot))
   {
      return None;
   }
   borrow_checks(head, this).find_map(|(at, flag, borrow)| {
      let rest = &head[at + 1..];
      let client_at = borrow.checked_add(8)?;
      let increments = rest.iter().any(|next| {
         matches!(next.op, Op::Offset { base, offset: 1, .. } if base == flag)
      });
      let stores = rest.iter().any(|next| {
         matches!(next.op, Op::Store { base, offset, size: 8, .. } if base == this && offset == borrow)
      });
      let client = rest.iter().enumerate().find_map(|(i, next)| {
         match next.op {
            Op::Load {
               reg,
               base,
               offset,
               size: 8,
            } if base == this && offset == client_at => Some((i, reg)),
            _ => None,
         }
      });
      let compares = client.is_some_and(|(i, kind)| {
         rest[i + 1..]
            .iter()
            .any(|next| matches!(next.op, Op::Cmp { reg, value: 2 } if reg == kind))
      }) || rest.iter().any(|next| {
         matches!(next.op, Op::CmpMem { base, offset, value: 2, .. } if base == this && offset == client_at)
      });
      (increments && stores && compares).then_some(borrow)
   })
}

#[cfg(desktop_locators)]
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct WaylandFrame {
   pub frame:        usize,
   pub force_render: usize,
   pub ping:         usize,
}

#[cfg(desktop_locators)]
pub fn wayland_frame(ix: &Index<'_>) -> Found<WaylandFrame> {
   const HEAD: usize = 80;
   const STATUS: isize = 0x10;
   const REQUEST_MOST: usize = 0x80;
   let this = ix.isa.arg(0).ok_or("no first argument register")?;
   let loads = |head: &[Step], offset: isize| {
      head.iter().find_map(|step| {
         match step.op {
            Op::Load {
               reg,
               base,
               offset: at,
               size: 8,
            } if base == this && at == offset => Some(reg),
            _ => None,
         }
      })
   };
   let frame = ix
      .heads(HEAD, |head| {
         loads(head, 0).is_some()
            && head.iter().any(|step| {
               matches!(step.op, Op::Store {
                  offset: STATUS,
                  size: 1,
                  ..
               })
            })
      })
      .filter(|func| {
         let steps = seeded_steps(ix, func.head(HEAD), &[(this, 0)]);
         let regs = regs_of(ix, &steps);
         let loads_this = |offset: isize| {
            steps.iter().zip(&regs).any(|(step, regs)| {
               matches!(step.op, Op::Load { base, offset: at, size: 8, .. }
                  if at == offset && arg_offset(regs[usize::from(base)]) == Some(0))
            })
         };
         marks_in_flight(&steps, &regs).is_some() && loads_this(0) && loads_this(8)
      })
      .and(&ix.source("linux/wayland/window.rs"))
      .one("Wayland frame")?;
   let force_render = force_render(ix, &frame.head(HEAD), this)
      .ok_or("Wayland frame force_render did not decode")?;
   let requests = ix
      .heads(8, |head| {
         loads(head, STATUS).is_some_and(|status| {
            head.iter().any(|step| {
               matches!(step.op, Op::Load { base, offset: STATUS, size: 1, .. } if base == status)
            }) && head.iter().any(|step| matches!(step.op, Op::Cmp { value: 7, .. }))
         })
      })
      .filter(|func| func.size() <= REQUEST_MOST)
      .iter()
      .filter_map(|func| {
         let steps = func.steps();
         let requested = steps.iter().any(|step| {
            matches!(
               step.op,
               Op::Imm { value: 5, .. }
                  | Op::Store {
                     value: crate::index::Value::Imm(5),
                     offset: STATUS,
                     size: 1,
                     ..
                  }
            )
         });
         let Op::Jump(ping) = steps.last()?.op else {
            return None;
         };
         (requested && passes_ping(ix, &steps, this) && ix.image.is_code(ping)).then_some(ping)
      })
      .collect::<Vec<_>>();
   let ping = crate::one("Wayland request_frame", &requests)?;
   Ok(WaylandFrame {
      frame: frame.start,
      force_render,
      ping,
   })
}

#[cfg(desktop_locators)]
fn marks_in_flight(steps: &[Step], regs: &[Regs]) -> Option<usize> {
   const STATUS: isize = 0x10;
   steps.iter().enumerate().find_map(|(at, step)| {
      let Op::Load {
         reg: status,
         base,
         offset: STATUS,
         size: 8,
      } = step.op
      else {
         return None;
      };
      if arg_offset(regs[at][usize::from(base)]) != Some(0) {
         return None;
      }
      steps
         .iter()
         .enumerate()
         .skip(at + 1)
         .take_while(|(_, step)| step.writes & 1 << status == 0)
         .find(|(_, step)| {
            let Op::Store {
               value,
               base,
               offset: STATUS,
               size: 1,
            } = step.op
            else {
               return false;
            };
            base == status
               && match value {
                  crate::index::Value::Imm(imm) => imm == 1,
                  crate::index::Value::Reg(value) => {
                     steps
                        .iter()
                        .any(|set| matches!(set.op, Op::Imm { reg, value: 1 } if reg == value))
                  },
               }
         })
         .map(|(store, _)| store)
   })
}

#[cfg(desktop_locators)]
fn force_render(ix: &Index<'_>, head: &[Step], this: Reg) -> Option<usize> {
   let steps = seeded_steps(ix, head.to_vec(), &[(this, 0)]);
   let regs = regs_of(ix, &steps);
   let marked = marks_in_flight(&steps, &regs)?;
   steps[marked..]
      .iter()
      .zip(&regs[marked..])
      .find_map(|(step, regs)| {
         let Op::Load {
            base,
            offset,
            size: 1,
            ..
         } = step.op
         else {
            return None;
         };
         let Val::Spilled { slot, bias } = regs[usize::from(base)] else {
            return None;
         };
         (arg_offset(Val::Stack(slot)) == Some(0)).then(|| {
            bias
               .checked_add(offset)
               .and_then(|at| usize::try_from(at).ok())
         })
      })?
}

#[cfg(desktop_locators)]
fn passes_ping(ix: &Index<'_>, steps: &[Step], this: Reg) -> bool {
   const PING: isize = 0x18;
   let steps = seeded_steps(ix, steps.to_vec(), &[(this, 0)]);
   regs_of(ix, &steps)
      .last()
      .is_some_and(|regs| arg_offset(regs[usize::from(this)]) == Some(PING))
}

pub fn media_fetch<'ix>(ix: &'ix Index<'ix>) -> Found<Func<'ix>> {
   ix.tracing("libdiscord_media::fetch")
      .one("libdiscord_media::fetch")
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct EmojiCheck {
   pub func:      usize,
   pub intention: usize,
   pub context:   usize,
   pub args:      usize,
}

pub fn emoji_check(ix: &Index<'_>) -> Found<EmojiCheck> {
   const HEAD: usize = 8;
   const FRAME: usize = 2;
   let context = ix.isa.arg(1).ok_or("no second argument register")?;
   let opens = |step: &Step| matches!(step.op, Op::Load { base, size: 1, .. } if base == context);
   let checks = ix
      .heads(FRAME + 1, |head| {
         head.get(x86_frame(ix, head)).is_some_and(opens)
      })
      .filter(|func| {
         let head = func.head(FRAME + HEAD);
         let ops = head[x86_frame(ix, &head)..]
            .iter()
            .take(HEAD)
            .skip(1)
            .map(|step| step.op);
         ops.clone()
            .any(|op| matches!(op, Op::Cmp { value: 14, .. }))
            && ops.clone().any(|op| matches!(op, Op::Imm { value: 3, .. }))
            && ops.clone().any(|op| op == Op::Ret)
            && ops.clone().any(|op| matches!(op, Op::Branch(_)))
      });
   let func = match checks.one("emoji check") {
      Ok(func) => func,
      #[cfg(desktop_locators)]
      Err(err) => return inlined_emoji_check(ix).map_err(|inlined| format!("{err}, {inlined}")),
      #[cfg(not(desktop_locators))]
      Err(err) => return Err(err),
   };
   let head = func.head(FRAME + 1);
   let Some(Op::Load { offset, .. }) = head.get(x86_frame(ix, &head)).map(|step| step.op) else {
      return Err(format!("emoji check at {func:?} reads no context byte"));
   };
   Ok(EmojiCheck {
      func:      func.start,
      intention: usize::try_from(offset)
         .map_err(|_| format!("emoji check at {func:?} reads a negative offset"))?,
      context:   1,
      args:      2,
   })
}

#[cfg(desktop_locators)]
fn inlined_emoji_check(ix: &Index<'_>) -> Found<EmojiCheck> {
   const NEAR: usize = 6;
   const MOST: usize = 8;
   let mut callees = ix
      .source("expressions/src/autocomplete.rs")
      .iter()
      .flat_map(Func::calls)
      .collect::<Vec<_>>();
   callees.sort_unstable();
   callees.dedup();
   let found = callees
      .into_iter()
      .filter_map(|callee| ix.func(callee).ok())
      .filter_map(|func| {
         let steps = func.flat_steps();
         let test = steps.iter().position(|step| matches!(step.op, Op::Cmp { value: 14, .. }))?;
         let (offset, base, at) = (test.saturating_sub(NEAR)..test).rev().find_map(|at| {
               match steps[at].op {
                  Op::Load {
                     base,
                     offset,
                     size: 1,
                     ..
                  } => Some((offset, base, at)),
                  _ => None,
               }
            })?;
         steps[at..steps.len().min(test + NEAR)]
            .iter()
            .any(|step| matches!(step.op, Op::Imm { value: 3, .. }))
            .then_some((func, offset, base, at))
      })
      .collect::<Vec<_>>();
   let [(func, offset, base, at)] = found[..] else {
      return Err(format!("inlined emoji check matched {} times", found.len()));
   };
   let steps = func.flat_steps();
   let context = (0..MOST)
      .find(|&index| {
         ix.isa.arg(index).is_some_and(|arg| {
            let mut held = false;
            crate::index::flow::follow(ix.isa, &steps[..=at], arg, |step, holds| {
               if step.at == steps[at].at {
                  held = holds(base);
               }
            });
            held
         })
      })
      .ok_or_else(|| format!("the inlined emoji check at {func:?} reads no argument"))?;
   let registers = (0..MOST).take_while(|&n| ix.isa.arg(n).is_some()).count();
   let args = stack_arity(ix, &func).unwrap_or(registers);
   if args > MOST {
      return Err(format!("the inlined emoji check at {func:?} takes {args} arguments"));
   }
   Ok(EmojiCheck {
      func: func.start,
      intention: usize::try_from(offset)
         .map_err(|_| format!("emoji check at {func:?} reads a negative offset"))?,
      context,
      args,
   })
}

#[cfg(desktop_locators)]
fn ready_source(ix: &Index<'_>) -> Found<ready::ReadySource> {
   let registry = ix.registry()?;
   let id = registry.id("READY").ok_or("the registry has no READY")?;
   ready::source(ix, registry.entry(id).handler)
}

#[cfg(desktop_locators)]
pub fn hookable(ix: &Index<'_>, func: usize) -> Found<String> {
   match ix.isa {
      crate::index::Isa::X86_64 { .. } => {
         entry_moved(ix.image, func).map(|moved| format!("{func:#x} ({moved} bytes moved)"))
      },
      _ => entry_hookable(ix, func).map(|()| format!("{func:#x}")),
   }
}

#[cfg(desktop_locators)]
pub fn entry_moved(image: &Image<'_>, func: usize) -> Found<usize> {
   phoenix_hook::x86::displaced(image, func)
      .map(|displaced| displaced.iter().map(iced_x86::Instruction::len).sum())
      .map_err(|err| format!("{func:#x}: {err}"))
}

#[must_use]
pub fn stack_arity(ix: &Index<'_>, func: &Func<'_>) -> Option<usize> {
   let mut highest = None::<usize>;
   crate::index::flow::walk(ix.isa, &framed_steps(func), |_, step, vals| {
      if let Op::Load { base, offset, .. } = step.op
         && let crate::index::flow::Val::Stack(at) = vals[usize::from(base)]
      {
         highest = highest.max(stack_arg(ix, at + offset));
      }
   });
   highest.map(|arg| arg + 1)
}

#[must_use]
pub fn framed_steps(func: &Func<'_>) -> Vec<crate::index::Step> {
   let mut steps = func.flat_steps();
   for step in &mut steps {
      if let Native::Arm64(Insn::Writeback { rn, imm, .. }) = step.native {
         step.writeback = Some((rn, imm));
      }
   }
   steps
}

#[must_use]
pub fn stack_arg(ix: &Index<'_>, at: isize) -> Option<usize> {
   const MOST: isize = 32;
   let regs = (0..16).take_while(|&n| ix.isa.arg(n).is_some()).count();
   let first: isize = match ix.isa {
      #[cfg(desktop_locators)]
      crate::index::Isa::X86_64 { win64: true } => 0x28,
      #[cfg(desktop_locators)]
      crate::index::Isa::X86_64 { win64: false } => 8,
      crate::index::Isa::Aarch64 | crate::index::Isa::Thumb2 => 0,
   };
   let width = isize::try_from(ix.image.pointer_width).ok()?;
   let slot = at - first;
   if slot % width != 0 || slot >= MOST * width {
      return None;
   }
   Some(regs + usize::try_from(slot / width).ok()?)
}

pub fn entry_hookable(ix: &Index<'_>, func: usize) -> Found<()> {
   if ix.isa != crate::index::Isa::Aarch64 {
      return Ok(());
   }
   opening_hookable(ix.image, func, ix.func(func)?.end)
}

pub fn opening_hookable(image: &Image<'_>, func: usize, end: usize) -> Found<()> {
   const DISPLACED: usize = 4;
   const JUMP: usize = 20;
   const SCRATCH: u32 = 3 << 16;
   if end.saturating_sub(func) < JUMP {
      return Err(format!(
         "{func:#x} is {} bytes, shorter than sunhook's {JUMP}-byte jump",
         end.saturating_sub(func)
      ));
   }
   let sets =
      crate::index::op::decode_head(image, crate::index::Isa::Aarch64, func, end, DISPLACED)
         .iter()
         .fold(0, |seen, step| seen | step.writes & SCRATCH);
   if sets == SCRATCH {
      return Err(format!(
         "{func:#x} sets x16 and x17 as it opens, leaving sunhook no register to jump back through"
      ));
   }
   Ok(())
}

#[cfg(desktop_locators)]
pub(crate) fn one_decoded<C, T>(
   what: &str,
   candidates: impl IntoIterator<Item = C>,
   decode: impl Fn(C) -> Found<T>,
) -> Found<T> {
   let mut found = Vec::new();
   let mut refusal = None;
   for candidate in candidates {
      match decode(candidate) {
         Ok(value) => found.push(value),
         Err(err) => refusal = Some(err),
      }
   }
   match (found.len(), refusal) {
      (1, _) => Ok(found.remove(0)),
      (0, Some(err)) => Err(err),
      (count, _) => Err(format!("{what} matched {count} times")),
   }
}

#[cfg(desktop_locators)]
pub(crate) fn clear_winner(
   what: &str,
   counts: impl IntoIterator<Item = (usize, usize)>,
   margin: usize,
) -> Found<usize> {
   let mut ranked = counts.into_iter().collect::<Vec<_>>();
   ranked.sort_unstable_by(|a, b| b.cmp(a));
   match ranked[..] {
      [(top, value), ref rest @ ..]
         if rest.first().is_none_or(|&(next, _)| top >= margin * next) =>
      {
         Ok(value)
      },
      _ => {
         Err(format!(
            "{what} is ambiguous ({:x?})",
            &ranked[..ranked.len().min(4)]
         ))
      },
   }
}

#[cfg(all(test, desktop_locators))]
mod tests {
   use iced_x86::Register;

   use super::Frame;

   #[test]
   fn islands_hand_over_the_frame() {
      let text = |frame: Frame, arg: Register| {
         let code = frame.island(arg);
         let lines = phoenix_hook::x86::disasm(&code, 0, usize::MAX);
         assert_eq!(lines.iter().map(|line| line.len).sum::<usize>(), code.len());
         lines
            .into_iter()
            .map(|line| line.text)
            .collect::<Vec<_>>()
            .join("; ")
      };
      assert_eq!(text(Frame::Reg(Register::RBP), Register::R9), "mov r9,rbp");
      assert_eq!(text(Frame::Reg(Register::RBP), Register::R8), "mov r8,rbp");
      assert_eq!(
         text(Frame::Reg(Register::RBX), Register::RCX),
         "mov rcx,rbx"
      );
      assert_eq!(
         text(Frame::Reg(Register::R14), Register::RCX),
         "mov rcx,r14"
      );
      assert_eq!(text(Frame::Stack, Register::RCX), "lea rcx,[rsp+8]");
      assert_eq!(text(Frame::Stack, Register::RDX), "lea rdx,[rsp+8]");
      assert_eq!(text(Frame::Stack, Register::R9), "lea r9,[rsp+8]");
   }
}
