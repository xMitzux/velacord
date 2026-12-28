use super::menu::{
   ItemMenu,
   item_new,
   item_select,
};
use crate::{
   Found,
   index::{
      Func,
      Index,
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
const CHECK_ROW: &[u8] = b"hide-muted-channels";
const BUILD_ARGS: usize = 6;
const OPEN_ARGS: usize = 5;
const SELECT_ARGS: usize = 8;
const MOST_CLOSURE: usize = 0x100;
const CALL_SLOT: usize = 5;
const MOST_TAG: u64 = 0x10;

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

fn loaders(ix: &Index<'_>, needles: &[&[u8]]) -> Vec<usize> {
   let mut kept: Option<Vec<usize>> = None;
   for needle in needles {
      let mut found = ix
         .text(needle)
         .into_iter()
         .flat_map(|hit| ix.loads_of(hit..hit + 1))
         .filter_map(|(site, _)| Some(ix.function(site)?.start))
         .collect::<Vec<_>>();
      found.sort_unstable();
      found.dedup();
      kept = Some(match kept {
         Some(kept) => kept.into_iter().filter(|at| found.contains(at)).collect(),
         None => found,
      });
   }
   kept.unwrap_or_default()
}

fn closures(ix: &Index<'_>, build: &Func<'_>) -> Vec<usize> {
   let mut found = build
      .callers()
      .iter()
      .flat_map(Func::flat_steps)
      .filter_map(|step| {
         let Op::Addr { target, .. } = step.op else {
            return None;
         };
         let size = ix.image.read_usize(target + 8)?;
         let align = ix.image.read_usize(target + 16)?;
         let call = ix.image.read_usize(target + CALL_SLOT * 8)?;
         (size <= MOST_CLOSURE && align.is_power_of_two() && ix.func(call).is_ok()).then_some(call)
      })
      .collect::<Vec<_>>();
   found.sort_unstable();
   found.dedup();
   found
}

fn hookable(ix: &Index<'_>, what: &str, at: usize, most: usize) -> Found<usize> {
   super::hookable(ix, at)?;
   if super::stack_arity(ix, &ix.func(at)?).is_some_and(|args| args > most) {
      return Err(format!("{what} takes too many arguments"));
   }
   Ok(at)
}

fn set_byte(ix: &Index<'_>, what: &str, made_by: usize, size: usize) -> Found<usize> {
   let found = ix
      .func(made_by)?
      .steps()
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               value: Value::Imm(1),
               base,
               offset,
               size: 1,
            } if base != ix.isa.sp() => usize::try_from(offset).ok().filter(|&at| at + 1 < size),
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
               offset: 0,
               size: 8,
               ..
            } if tag < MOST_TAG => Some(tag),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   tags.sort_unstable();
   tags.dedup();
   match tags[..] {
      [tag] => Some(tag),
      _ => None,
   }
}

pub fn folder_menu(ix: &Index<'_>, server_menu: usize, items: ItemMenu) -> Found<FolderMenu> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("the folder menu is x86-64 only".to_owned());
   }
   let build = one("the folder menu", &loaders(ix, &ROW_IDS))?;
   let build = hookable(ix, "the folder menu", build, BUILD_ARGS)?;
   let func = ix.func(build)?;
   let steps = func.flat_steps();
   if item_new(ix, &steps, ROW_IDS[2])? != items.make {
      return Err("folder rows are not made like server rows".to_owned());
   }
   let calls = closures(ix, &func);
   let opens = loaders(ix, &MOVE_IDS)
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
   let check = item_new(ix, &ix.func(server_menu)?.flat_steps(), CHECK_ROW)?;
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
