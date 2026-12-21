use crate::{
   Found,
   index::{
      Func,
      Index,
      Op,
      Reg,
      Step,
      Value,
      flow::{
         Regs,
         Val,
      },
   },
   locate::{
      arg_offset,
      gif_menu::GifMenu,
      regs_of,
      seeded_steps,
   },
   only,
};

const COPY_ID: &[u8] = b"COPY_ID_EMOJI";
const IMAGE_LINK: &[u8] = b"COPY_EMOJI_IMAGE_LINK";
const EMOJI_TEXT: &[u8] = b"\x01<\xc0\x01:\xc0\x01:\xc0\x01>";
const STICKER_SOURCE: &str = "ops-expressions/src/sticker_picker.rs";
const EMOJI_VIEW: &[u8] = b"expression_picker_view::legacy_emoji";
const STICKER_VIEW: &[u8] = b"expression_picker_view::sticker:";
const PICKED: [[u8; 8]; 3] = [*b"devmode-", *b"favorite", *b"copy-ima"];
const CONTEXT: isize = 1 << 20;
const THIRD: isize = 2 << 20;
const MOST_FIELD: isize = 0x100;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct EmojiShape {
   pub build:    usize,
   pub tag:      usize,
   pub id:       usize,
   pub unicode:  usize,
   pub name:     usize,
   pub animated: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct EmojiMenu {
   pub build: usize,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct PickerMenu {
   pub rows:           usize,
   pub emoji_picked:   usize,
   pub sticker_picked: usize,
   pub icon:           usize,
   pub sticker:        usize,
   pub sticker_id:     usize,
}

fn arg(ix: &Index<'_>, index: usize) -> Found<Reg> {
   ix.isa
      .arg(index)
      .ok_or_else(|| format!("no argument registers for {:?}", ix.isa))
}

fn field(regs: &Regs, base: Reg, offset: isize, seed: isize) -> Option<isize> {
   let at = arg_offset(regs[usize::from(base)])? - seed + offset;
   (0..MOST_FIELD).contains(&at).then_some(at)
}

fn reads(steps: &[Step], regs: &[Regs], seed: isize, size: u8) -> Vec<usize> {
   let mut found = steps
      .iter()
      .zip(regs)
      .filter_map(|(step, regs)| {
         match step.op {
            Op::Load {
               base,
               offset,
               size: read,
               ..
            } if read == size => field(regs, base, offset, seed),
            _ => None,
         }
      })
      .filter_map(|at| usize::try_from(at).ok())
      .collect::<Vec<usize>>();
   found.sort_unstable();
   found.dedup();
   found
}

pub fn emoji_shape(ix: &Index<'_>) -> Found<EmojiShape> {
   let second = arg(ix, 1)?;
   let shapes = ix
      .literal(EMOJI_TEXT)
      .iter()
      .filter_map(|func| shape_of(ix, func, second))
      .collect::<Vec<EmojiShape>>();
   let &[shape] = &shapes[..] else {
      return Err(format!(
         "custom emoji text builder matched {} times",
         shapes.len()
      ));
   };
   Ok(shape)
}

fn shape_of(ix: &Index<'_>, func: &Func<'_>, second: Reg) -> Option<EmojiShape> {
   let steps = seeded_steps(ix, func.flat_steps(), &[(second, CONTEXT)]);
   let regs = regs_of(ix, &steps);
   let &[tag, id, unicode, ..] = &reads(&steps, &regs, CONTEXT, 8)[..] else {
      return None;
   };
   let &[animated] = &reads(&steps, &regs, CONTEXT, 1)[..] else {
      return None;
   };
   let mut names = steps
      .iter()
      .zip(&regs)
      .filter_map(|(step, regs)| {
         match step.op {
            Op::Offset { base, offset, .. } => field(regs, base, offset, CONTEXT),
            _ => None,
         }
      })
      .filter_map(|at| usize::try_from(at).ok())
      .collect::<Vec<usize>>();
   names.sort_unstable();
   names.dedup();
   let &[name] = &names[..] else {
      return None;
   };
   Some(EmojiShape {
      build: func.start,
      tag,
      id,
      unicode,
      name,
      animated,
   })
}

pub fn emoji_menu(ix: &Index<'_>, gif: &GifMenu) -> Found<EmojiMenu> {
   let builders = ix
      .literal(COPY_ID)
      .and(&ix.literal(IMAGE_LINK))
      .iter()
      .filter(|func| {
         let callees = func.calls();
         callees.contains(&gif.item_new) && callees.contains(&gif.push)
      })
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   Ok(EmojiMenu {
      build: only(builders, "expression picker actions menu builder")?,
   })
}

pub fn picker_menu(ix: &Index<'_>, item_new: usize, item_size: usize) -> Found<PickerMenu> {
   let out = arg(ix, 0)?;
   let second = arg(ix, 1)?;
   let builders = ix
      .literal(COPY_ID)
      .and(&ix.literal(IMAGE_LINK))
      .iter()
      .filter(|func| func.calls().contains(&item_new))
      .map(|func| func.start)
      .collect::<Vec<usize>>();
   let rows = ix.func(only(builders, "emoji picker menu rows")?)?;
   let steps = seeded_steps(ix, rows.flat_steps(), &[(second, CONTEXT)]);
   let regs = regs_of(ix, &steps);
   let icon = icon_field(&steps, &regs, out, item_new, item_size)?;
   let &[sticker, ..] = &reads(&steps, &regs, CONTEXT, 1)[..] else {
      return Err("emoji picker menu rows read no flag".to_owned());
   };
   let sticker_id = sticker_id(ix, sticker)?;
   let picked = |view: &[u8], what: &str| {
      ix.holding(&PICKED)
         .and(&ix.literal(view))
         .one(what)
         .map(|func| func.start)
   };
   Ok(PickerMenu {
      rows: rows.start,
      emoji_picked: picked(EMOJI_VIEW, "emoji picker menu click handler")?,
      sticker_picked: picked(STICKER_VIEW, "sticker picker menu click handler")?,
      icon,
      sticker,
      sticker_id,
   })
}

fn icon_field(
   steps: &[Step],
   regs: &[Regs],
   out: Reg,
   item_new: usize,
   item_size: usize,
) -> Found<usize> {
   let item = steps
      .iter()
      .zip(regs)
      .find_map(|(step, regs)| {
         match (step.op, regs[usize::from(out)]) {
            (Op::Call(callee), Val::Stack(item)) if callee == item_new => Some(item),
            _ => None,
         }
      })
      .ok_or("emoji picker menu rows: no item on the stack")?;
   let icons = steps
      .iter()
      .zip(regs)
      .filter_map(|(step, regs)| {
         let Op::Store {
            value: Value::Imm(_),
            base,
            offset,
            size: 2,
         } = step.op
         else {
            return None;
         };
         let Val::Stack(at) = regs[usize::from(base)] else {
            return None;
         };
         usize::try_from(at + offset - item)
            .ok()
            .filter(|&field| (8..item_size).contains(&field))
      })
      .collect::<Vec<usize>>();
   only(icons, "emoji picker menu icon field")
}

fn sticker_id(ix: &Index<'_>, flag: usize) -> Found<usize> {
   let mut found = Vec::new();
   for func in ix.source(STICKER_SOURCE).iter() {
      for callee in func.calls() {
         let Ok(callee) = ix.func(callee) else {
            continue;
         };
         for inner in callee.calls() {
            if let Ok(inner) = ix.func(inner)
               && let Some(at) = stores_id(ix, &inner, flag)
            {
               found.push(at);
            }
         }
      }
   }
   only(found, "sticker menu state id field")
}

fn stores_id(ix: &Index<'_>, func: &Func<'_>, flag: usize) -> Option<usize> {
   let (out, third) = (arg(ix, 0).ok()?, arg(ix, 2).ok()?);
   let steps = seeded_steps(ix, func.flat_steps(), &[(out, CONTEXT), (third, THIRD)]);
   let regs = regs_of(ix, &steps);
   let flag = isize::try_from(flag).ok()?;
   let mut marked = false;
   let mut ids = Vec::new();
   for (step, regs) in steps.iter().zip(&regs) {
      let Op::Store {
         value,
         base,
         offset,
         size,
      } = step.op
      else {
         continue;
      };
      let Some(at) = field(regs, base, offset, CONTEXT) else {
         continue;
      };
      match value {
         Value::Imm(1) if size == 1 && at == flag => marked = true,
         Value::Reg(held) if size == 8 && arg_offset(regs[usize::from(held)]) == Some(THIRD) => {
            ids.push(at);
         },
         _ => {},
      }
   }
   match (marked, &ids[..]) {
      (true, &[at]) => usize::try_from(at).ok(),
      _ => None,
   }
}
