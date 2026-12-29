use std::collections::HashMap;

use iced_x86::{
   Code,
   Mnemonic,
};

use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      Isa,
      Line,
      Native,
      Op,
      Place,
      Reg,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
   },
   locate::{
      entry_hookable,
      serde_layout,
      terms::{
         Term,
         evaluate,
         evaluate_flat,
      },
   },
   pick::Pick,
};

const OPS: &str = "ops/media_viewer.rs";
const COPY: &[u8] = b"can_copy_image";

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PictureViewer {
   pub build:        usize,
   pub items:        isize,
   pub without_menu: isize,
   pub copy:         isize,
   pub save:         isize,
}

pub fn picture_viewer(ix: &CodeMap<'_>) -> Found<PictureViewer> {
   let named = !ix.text(COPY).is_empty();
   if !named && !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("the viewer's item fields have no names in this build".to_owned());
   }
   let build = builder(ix)?;
   let (without_menu, copy, save) = if named {
      named_fields(ix)?
   } else {
      let body = build.flat_body();
      let without_menu = only_flag(ix, &build)?;
      let (copy, clone) = copy_flag(ix, item_size(ix, &body)?)?;
      let save = copy + 1;
      if !reads_after_clone(ix, clone, save) {
         return Err(format!(
            "the save button does not read +{save:#x} of its item"
         ));
      }
      (without_menu, copy, save)
   };
   let items = stored_list(ix, &build, without_menu)?;
   entry_hookable(ix, build.start)?;
   Ok(PictureViewer {
      build: build.start,
      items,
      without_menu,
      copy,
      save,
   })
}

fn named_fields(ix: &CodeMap<'_>) -> Found<(isize, isize, isize)> {
   let item = serde_layout::written_with(ix, COPY)?;
   let start = serde_layout::written_with(ix, b"has_gallery")?;
   let signed = |at: usize| isize::try_from(at).map_err(|err| err.to_string());
   let (copy, save) = (
      signed(item.offset(COPY)?)?,
      signed(item.offset(b"can_save")?)?,
   );
   if save != copy + 1 {
      return Err(format!(
         "ViewerItem keeps can_copy_image at +{copy:#x} and can_save at +{save:#x}"
      ));
   }
   Ok((signed(start.offset(b"hide_media_options")?)?, copy, save))
}

fn builder<'ix>(ix: &'ix CodeMap<'ix>) -> Found<Func<'ix>> {
   let ops = ix.source(OPS);
   let callees = ops
      .iter()
      .flat_map(Func::calls)
      .filter_map(|callee| ix.function(callee));
   let builders = ix.funcs(callees.map(|func| func.start));
   let builders = builders.filter(|func| names_avatar(ix, &func.steps()));
   let build = builders.one(&format!(
      "function {OPS} calls that names an item \"avatar\""
   ))?;
   let caller = build.callers().one(&format!("caller of {build:?}"))?;
   if !ops.starts_with(caller.start) {
      return Err(format!("{build:?} is not called by the avatar_viewer op"));
   }
   Ok(build)
}

fn names_avatar(ix: &CodeMap<'_>, steps: &[Step]) -> bool {
   const AVATAR: [u8; 6] = *b"avatar";
   const AVAT: u64 = u32::from_le_bytes(*b"avat") as u64;
   const AR: u64 = u16::from_le_bytes(*b"ar") as u64;
   let half = |step: &Step, wanted: u64, size: u8| {
      let (value, place) = step.op.store()?;
      (value == Value::Imm(wanted) && place.size == size).then_some((place.base, place.disp))
   };
   let spells = |first: &Step, second: &Step| {
      let (head, tail) = (half(first, AVAT, 4), half(second, AR, 2));
      head.is_some() && head.map(|(base, disp)| (base, disp + 4)) == tail
   };
   let mut texts = steps.iter().filter_map(|step| step.op.address());
   texts.any(|(_, text)| ix.bytes(text) == Some(AVATAR))
      || steps
         .windows(2)
         .any(|pair| spells(&pair[0], &pair[1]) || spells(&pair[1], &pair[0]))
}

fn item_size(ix: &CodeMap<'_>, body: &Body) -> Found<isize> {
   const LEAST: usize = 0x100;
   let copies = body
      .copies(ix)
      .filter(|copy| matches!(copy.from, Val::Stack(_)));
   let sizes = copies.map(|copy| copy.len).filter(|&len| len >= LEAST);
   isize::try_from(sizes.agreed("ViewerItem size")?).map_err(|err| err.to_string())
}

fn only_flag(ix: &CodeMap<'_>, build: &Func<'_>) -> Found<isize> {
   let out = ix.isa.returns_through()?;
   let body = Body::given(ix, build.flat_steps(), &[(out, 0)]);
   let flags = body.lines().flat_map(|line| {
      let stored = line.op().store().filter(|(_, place)| place.size <= 2);
      let bytes = stored.and_then(|(value, place)| {
         let bytes = line.number(value)?.to_le_bytes();
         let at = line.in_given(place)?;
         Some((at..).zip(bytes).take(usize::from(place.size)))
      });
      bytes.into_iter().flatten().filter(|&(_, byte)| byte != 0)
   });
   match flags.agreed("ViewerStart flag")? {
      (at, 1) => Ok(at),
      (_, value) => Err(format!("the ViewerStart flag is {value:#x}")),
   }
}

fn stored_list(ix: &CodeMap<'_>, build: &Func<'_>, flag: isize) -> Found<isize> {
   let out = Term::Arg(ix.isa.returns_through()?);
   let mut flags = 0;
   let mut lists = Vec::new();
   evaluate_flat(ix, build, |now| {
      for (value, place) in now.step.op.stores() {
         let Some(start) = now.reg(place.base).past(&out) else {
            continue;
         };
         let bytes = start + place.disp..start + place.disp + isize::from(place.size);
         match now.value(value) {
            Term::Number(_) if place.size <= 2 && bytes.contains(&flag) => flags += 1,
            Term::Returned(_) if place.size == 8 => lists.push(bytes.start),
            _ => {},
         }
      }
   });
   if flags != 1 {
      return Err(format!("the ViewerStart's flags are written {flags} times"));
   }
   lists
      .into_iter()
      .single("allocation stored in the ViewerStart")
}

fn tested_byte(line: &Line<'_>) -> Option<isize> {
   let place = match line.op() {
      Op::CmpMem {
         base, disp, size, ..
      }
      | Op::TestMem {
         base, disp, size, ..
      }
      | Op::Load {
         base, disp, size, ..
      } => Place { base, disp, size },
      _ => return None,
   };
   line.on_stack(place).filter(|_| place.size == 1)
}

fn copy_flag(ix: &CodeMap<'_>, item: isize) -> Found<(isize, usize)> {
   const BRANCH: usize = 2;
   const ARM: usize = 12;
   let label = b"media-viewer-copy-image";
   let button = ix.text_users(label).one("copy button")?.flat_body();
   let loads = ix.text_uses(label).collect::<Vec<_>>();
   let labelled = button
      .steps
      .iter()
      .position(|step| loads.contains(&step.at));
   let labelled = labelled.ok_or("the copy button does not decode")?;
   let past = button.steps[labelled].at;
   let gate = button.lines().take(labelled).rev().find_map(|line| {
      let flag = tested_byte(&line)?;
      let mut next = button.after(line.at).take(BRANCH);
      let skips = next.find(|line| matches!(line.op(), Op::Fork(to) if to > past))?;
      let mut arm = button.after(skips.at).take(ARM - 1);
      let clone = arm.find(|line| line.op().callee().is_some())?;
      let Val::Stack(from) = clone.arg(1) else {
         return None;
      };
      let field = flag - from;
      (0..item)
         .contains(&field)
         .then_some((field, clone.op().callee()?))
   });
   gate.ok_or_else(|| "the copy button checks no flag of its item".to_owned())
}

fn reads_after_clone(ix: &CodeMap<'_>, clone: usize, field: isize) -> bool {
   let Ok(button) = ix.text_users(b"media-viewer-save").one("save button") else {
      return false;
   };
   let button = button.flat_body();
   let clones = button.calls().filter(|&(_, callee)| callee == clone);
   let fields = clones.filter_map(|(line, _)| {
      if let Val::Stack(from) = line.arg(1) {
         Some(from + field)
      } else {
         None
      }
   });
   let fields = fields.collect::<Vec<_>>();
   button
      .lines()
      .filter_map(|line| tested_byte(&line))
      .any(|at| fields.contains(&at))
}

pub fn image_view(ix: &CodeMap<'_>) -> Found<usize> {
   let view = ix
      .literal(b"media-viewer-image-menu")
      .one("image viewer")?
      .start;
   entry_hookable(ix, view)?;
   Ok(view)
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct ImageViewer {
   pub view:   usize,
   pub index:  usize,
   pub zoom:   usize,
   pub items:  usize,
   pub count:  usize,
   pub stride: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Lookup {
   index:  isize,
   items:  isize,
   stride: usize,
}

pub fn image_viewer(ix: &CodeMap<'_>) -> Found<ImageViewer> {
   let view = image_view(ix)?;
   let func = ix.func(view)?;
   let is_x86 = matches!(ix.isa, Isa::X86_64 { .. });
   let viewer = ix.isa.takes(usize::from(is_x86))?;
   let body = Body::given(ix, func.flat_steps(), &[(viewer, 0)]);
   let floats = body
      .lines()
      .filter_map(|line| line.in_given(read_float(ix, line.step)?));
   let zoom = floats.agreed("image viewer zoom")?;
   let lookup = if is_x86 {
      let lookups = lookups(ix, &func, viewer, 0, true).into_iter();
      lookups.agreed("item lookup in the image viewer")?
   } else {
      const INDEX_TO_ZOOM: isize = 0x40;
      let shipped = Lookup {
         index:  zoom - INDEX_TO_ZOOM,
         items:  67 * 8,
         stride: 760,
      };
      let mut loads = body
         .lines()
         .filter_map(|line| line.in_given(line.op().load()?.1));
      if !loads.any(|at| at == shipped.index) {
         return Err(format!(
            "the image viewer zooms at +{zoom:#x} but reads no item index at +{:#x}",
            shipped.index
         ));
      }
      shipped
   };
   let field = |at: isize| usize::try_from(at).map_err(|err| err.to_string());
   Ok(ImageViewer {
      view,
      index: field(lookup.index)?,
      zoom: field(zoom)?,
      items: field(lookup.items)?,
      count: field(lookup.items + 8)?,
      stride: lookup.stride,
   })
}

fn read_float(ix: &CodeMap<'_>, step: &Step) -> Option<Place> {
   if let Op::VecLoad {
      base,
      disp,
      size: 4,
      ..
   } = step.op
   {
      return Some(Place {
         base,
         disp,
         size: 4,
      });
   }
   let is_movss = matches!(step.native, Native::X86(Mnemonic::Movss));
   let loads = is_movss && ix.x86(step)?.code() == Code::Movss_xmm_xmmm32;
   ix.touches(step)
      .into_iter()
      .map(|touch| touch.place)
      .find(|_| loads)
}

fn lookups(
   ix: &CodeMap<'_>,
   func: &Func<'_>,
   viewer: Reg,
   inside: isize,
   follows: bool,
) -> Vec<Lookup> {
   const SMALL: usize = 0x100;
   let viewer = Term::Arg(viewer);
   let mut asked = HashMap::<usize, (usize, isize)>::new();
   let mut checked = Vec::<(Term, isize, isize)>::new();
   let mut found = Vec::new();
   let mut written = 0_u32;
   evaluate(ix, &func.steps(), |now| {
      let before = std::mem::replace(&mut written, now.step.writes);
      for reg in (0..16).filter(|reg| before & 1 << reg != 0) {
         let element = now.reg(reg);
         found.extend(checked.iter().filter_map(|(index, at, count)| {
            let (items, stride) = element.element_of(&viewer, index)?;
            (items + 8 == *count).then_some(Lookup {
               index: at + inside,
               items: items + inside,
               stride,
            })
         }));
      }
      if flow::calls(now.step) {
         let callee = now.step.op.callee().zip(now.arg(0).past(&viewer));
         asked.extend(callee.map(|callee| (now.at, callee)));
         return;
      }
      let Some((left, right)) = now.compared() else {
         return;
      };
      for (index, count) in [(&left, &right), (&right, &left)] {
         let at = match index {
            Term::Returned(call) => {
               let getter = asked.get(call);
               getter.and_then(|&(getter, at)| Some(at + returned_field(ix, getter)?))
            },
            _ => index.field_of(&viewer, 8),
         };
         if let (Some(at), Some(count)) = (at, count.field_of(&viewer, 8)) {
            checked.push((index.clone(), at, count));
         }
      }
   });
   if found.is_empty()
      && follows
      && let Some(first) = ix.isa.arg(0)
   {
      for (callee, at) in asked.into_values().settled() {
         let small = ix.func(callee).ok().filter(|func| func.size() <= SMALL);
         found.extend(
            small
               .iter()
               .flat_map(|func| lookups(ix, func, first, inside + at, false)),
         );
      }
   }
   found
}

fn returned_field(ix: &CodeMap<'_>, getter: usize) -> Option<isize> {
   const HEAD: usize = 5;
   const FRAME: Op = Op::Move { dst: 5, src: 4 };
   let mut head = ix.func(getter).ok()?.head(HEAD);
   head.retain(|step| {
      let stacks = matches!(step.native, Native::X86(Mnemonic::Push | Mnemonic::Pop));
      !stacks && step.op != FRAME
   });
   let [load, ret, ..] = &head[..] else {
      return None;
   };
   let (reg, place) = load.op.load()?;
   let returns = reg == ix.isa.ret() && ret.op == Op::Ret;
   (returns && Some(place.base) == ix.isa.arg(0)).then_some(place.disp)
}
