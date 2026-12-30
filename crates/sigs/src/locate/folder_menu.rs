use super::menu::{
   ItemMenu,
   item_new,
   item_select,
};
use crate::{
   Found,
   index::{
      CodeMap,
      Func,
      Isa,
      Op,
      Step,
      Value,
   },
   one,
};

const ROW_IDS: [&[u8]; 3] = [b"mark-folder-read", b"folder-collapse", b"delete-folder"];
const MOVE_IDS: [&[u8]; 2] = [b"move-to-first", b"move-to-last"];
const MOVE_ROW: &[u8] = b"move-to";
const ROW_WITH_CHECK: &[u8] = b"hide-muted-channels";
const BUILD_ARGS: usize = 6;
const OPEN_ARGS: usize = 5;
const SELECT_ARGS: usize = 8;
const CLOSURE_LIMIT: usize = 0x100;
const SLOT_IN_CALL: usize = 5;
const TAG_LIMIT: u64 = 0x10;

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct FolderMenu {
   pub build:      usize,
   pub open:       usize,
   pub select:     usize,
   pub action_tag: u64,
   pub separator:  Option<u64>,
   pub submenu:    usize,
   pub mark:       usize,
   pub items:      ItemMenu,
}

fn closures(ix: &CodeMap<'_>, build: &Func<'_>) -> Vec<usize> {
   let mut found = build
      .callers()
      .iter()
      .flat_map(Func::plain_steps)
      .filter_map(|step| {
         let Op::Addr { target, .. } = step.op else {
            return None;
         };
         let size = ix.image.one_word_from(target + 8)?;
         let align = ix.image.one_word_from(target + 16)?;
         let call = ix.image.one_word_from(target + SLOT_IN_CALL * 8)?;
         (size <= CLOSURE_LIMIT && align.is_power_of_two() && ix.func(call).is_ok()).then_some(call)
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut found);
   found
}

fn hookable(ix: &CodeMap<'_>, what: &str, at: usize, most: usize) -> Found<usize> {
   super::hookable(ix, at)?;
   if super::arguments_on_stack(ix, &ix.func(at)?).is_some_and(|args| args > most) {
      return Err(format!("{what} takes too many arguments"));
   }
   Ok(at)
}

fn set_byte(ix: &CodeMap<'_>, what: &str, made_by: usize, size: usize) -> Found<usize> {
   let found = ix
      .func(made_by)?
      .steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Imm(1),
               base,
               disp,
               size: 1,
            } if base != ix.isa.sp() => usize::try_from(disp).ok().filter(|&at| at + 1 < size),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   one(what, &found)
}

fn separator(steps: &[Step]) -> Option<u64> {
   let mut tags = steps
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Imm(tag),
               disp: 0,
               size: 8,
               ..
            } if tag < TAG_LIMIT => Some(tag),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   crate::distinct(&mut tags);
   match tags[..] {
      [tag] => Some(tag),
      _ => None,
   }
}

pub fn folder_menu(ix: &CodeMap<'_>, server_menu: usize, items: ItemMenu) -> Found<FolderMenu> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("folders only have a menu on x86-64".to_owned());
   }
   let build = one("the menu on folders", &ix.loading_every(&ROW_IDS))?;
   let build = hookable(ix, "the menu on folders", build, BUILD_ARGS)?;
   let func = ix.func(build)?;
   let steps = func.plain_steps();
   if item_new(ix, &steps, ROW_IDS[2])? != items.make {
      return Err("folder rows are not made like server rows".to_owned());
   }
   let calls = closures(ix, &func);
   let opens = ix
      .loading_every(&MOVE_IDS)
      .into_iter()
      .filter(|&at| {
         ix.func(at).is_ok_and(|open| {
            open
               .callers()
               .iter()
               .any(|caller| calls.contains(&caller.start))
         })
      })
      .collect::<Vec<_>>();
   let open = one("the submenu of the folder menu", &opens)?;
   let (select, action_tag) = item_select(ix, &func)?;
   let submenu = item_new(ix, &steps, MOVE_ROW)?;
   let check = item_new(ix, &ix.func(server_menu)?.plain_steps(), ROW_WITH_CHECK)?;
   Ok(FolderMenu {
      build,
      open: hookable(ix, "the submenu of the folder menu", open, OPEN_ARGS)?,
      select: hookable(ix, "a click in the folder menu", select, SELECT_ARGS)?,
      action_tag,
      separator: separator(&steps),
      submenu: set_byte(ix, "the arrow of a submenu row", submenu, items.bytes)?,
      mark: set_byte(ix, "the box of a row", check, items.bytes)?,
      items,
   })
}
