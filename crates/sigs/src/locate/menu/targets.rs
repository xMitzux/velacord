use super::push::{
   inlined_growth,
   inlined_push,
};
use crate::{
   Found,
   index::{
      Body,
      CodeMap,
      Func,
      FuncList,
      Isa,
      Op,
      Reg,
      RegSet,
      Step,
      Value,
      flow::{
         self,
         Val,
      },
      passes,
   },
   layout::SCRATCH_BYTES,
   locate::{
      arguments_on_stack,
      hookable,
   },
   pick::Pick,
};

const HEAD: usize = 64;
const ZERO: Reg = 31;

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct TargetMenu {
   pub build:   usize,
   pub rows:    usize,
   pub id_from: usize,
   pub plain:   Option<ItemMenu>,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub enum AddRow {
   Push(usize),
   Grow(usize),
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct ItemMenu {
   pub bytes: usize,
   pub add:   AddRow,
   pub make:  usize,
   pub label: usize,
   pub pick:  RowPick,
}

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct RowPick {
   pub func:   usize,
   pub action: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TargetMenus {
   pub user:    Found<TargetMenu>,
   pub channel: Found<TargetMenu>,
   pub guild:   Found<TargetMenu>,
   pub group:   Found<TargetMenu>,
}

pub fn menus_on_target(ix: &CodeMap<'_>, item_size: usize) -> Found<TargetMenus> {
   let menu = |what: &str, ids: &[&[u8]]| {
      let found = builder(ix, ids).and_then(|build| target_menu(ix, build, item_size));
      found.map_err(|err| format!("{what} menu: {err}"))
   };
   let user = menu("user", &[b"GuildUserContextMenu", b"DMUserContextMenu"]);
   let channel = menu("channel", &[
      b"COLLAPSE_ALL_CATEGORIES",
      b"EDIT_CHANNEL",
      b"COPY_ID_CHANNEL",
   ]);
   let guild = menu("server", &[
      b"REPORT_SERVER_NO_NAME",
      b"MOVE_TO_MENU",
      b"GUILD_SERVER_LOCKDOWN_CONTEXT_MENU_LOCK",
   ]);
   let group = menu("group", &[
      b"LEAVE_GROUP_DM",
      b"INSTANT_INVITES",
      b"EDIT_GDM",
   ]);
   match (user, channel, guild) {
      (Err(user), Err(channel), Err(guild)) => Err([user, channel, guild].join("; ")),
      (user, channel, guild) => {
         Ok(TargetMenus {
            user,
            channel,
            guild,
            group,
         })
      },
   }
}

fn target_menu(ix: &CodeMap<'_>, build: Func<'_>, item_size: usize) -> Found<TargetMenu> {
   check_entry(ix, &build)?;
   let plain = |build: &Func<'_>| {
      Ok::<_, String>(TargetMenu {
         build:   build.start,
         rows:    rows_step(ix, build, item_size)?,
         id_from: 0,
         plain:   None,
      })
   };
   plain(&build).or_else(|direct| {
      let outer = wrapper(ix, &build).and_then(|outer| plain(&outer));
      outer.or_else(|outer| {
         item_menu(ix, &build).map_err(|items| format!("{direct}; {outer}; {items}"))
      })
   })
}

fn builder<'ix>(ix: &'ix CodeMap<'ix>, ids: &[&[u8]]) -> Found<Func<'ix>> {
   let named = ids.iter().map(|id| ix.text_users(id)).collect::<Vec<_>>();
   let all = named.iter().flat_map(FuncList::iter).copied();
   let all = all.collect::<Vec<_>>();
   let names_all = |func: &Func<'_>| named.iter().all(|users| users.starts_with(func.start));
   let mut found = ix
      .funcs(all.iter().map(|func| func.start))
      .filter(names_all);
   if found.is_empty() {
      found = through_helpers(ix, &named, &all);
   }
   found.one("function naming all its rows")
}

fn through_helpers<'ix>(
   ix: &'ix CodeMap<'ix>,
   named: &[FuncList<'ix>],
   all: &[Func<'ix>],
) -> FuncList<'ix> {
   let callers = all.iter().flat_map(|func| func.callers().starts());
   let near = ix.funcs(all.iter().map(|func| func.start).chain(callers));
   let reaches_all = near.filter(|func| {
      let mut reach = func.calls();
      reach.push(func.start);
      named
         .iter()
         .all(|users| reach.iter().any(|&start| users.starts_with(start)))
   });
   let starts = reaches_all.starts();
   reaches_all.filter(|func| {
      let calls = func.calls();
      let mut others = calls.iter().filter(|callee| **callee != func.start);
      !others.any(|callee| starts.contains(callee))
   })
}

fn few_args(ix: &CodeMap<'_>, func: &Func<'_>) -> bool {
   const MOST: usize = 8;
   arguments_on_stack(ix, func).is_none_or(|args| args <= MOST)
}

fn check_entry(ix: &CodeMap<'_>, build: &Func<'_>) -> Found<()> {
   let id = ix.isa.takes_after_slot(0)?;
   hookable(ix, build.start)?;
   if !few_args(ix, build) {
      return Err(format!(
         "{build:?} has more arguments than a hook passes on"
      ));
   }
   let mut head = build.plain_steps();
   head.truncate(HEAD);
   let holds = RegSet::along(ix.isa, &head, id);
   let reads = head.iter().zip(holds).any(|(step, holds)| {
      let mut loads = step.op.loads();
      loads.any(|(_, from)| holds.has(from.base))
   });
   if reads {
      return Err(format!("{build:?} reads through its id"));
   }
   Ok(())
}

fn wrapper<'ix>(ix: &'ix CodeMap<'ix>, build: &Func<'ix>) -> Found<Func<'ix>> {
   let id = ix.isa.takes_after_slot(0)?;
   let outer = build.callers().one("menu wrapper")?;
   if !passes(ix.isa, &outer.plain_steps(), id, build.start, id) {
      return Err(format!("{outer:?} keeps its id from {build:?}"));
   }
   check_entry(ix, &outer)?;
   Ok(outer)
}

fn changes_len(ix: &CodeMap<'_>, func: &Func<'_>, list: Reg, len: isize) -> bool {
   let steps = func.plain_steps();
   let holds = RegSet::along(ix.isa, &steps, list);
   steps.iter().zip(holds).any(|(step, holds)| {
      let stored = ix.stored(step);
      stored.is_some_and(|(_, into)| into.disp == len && holds.has(into.base))
   })
}

fn rows_step(ix: &CodeMap<'_>, build: &Func<'_>, item_size: usize) -> Found<usize> {
   const LEN: isize = 0x10;
   const WHAT: &str = "step over the menu's rows";
   let vec = ix.isa.takes_after_slot(0)?;
   let size = item_size as u64;
   let walks = |callee: usize| {
      let Ok(func) = ix.func(callee) else {
         return false;
      };
      let head = func.head(HEAD);
      let reads_len = |step: &Step| {
         let load = step.op.loads_word().map(|(_, from)| from);
         load.is_some_and(|from| (from.base, from.disp) == (vec, LEN))
      };
      let strides = |step: &Step| {
         match step.op {
            Op::Offset { disp, .. } => Ok(item_size) == usize::try_from(disp),
            Op::Imm { value, .. } => value == size,
            _ => false,
         }
      };
      head.iter().any(reads_len)
         && head.iter().any(strides)
         && !changes_len(ix, &func, vec, LEN)
         && few_args(ix, &func)
         && hookable(ix, callee).is_ok()
   };
   let callees = build.calls().into_iter().settled();
   let direct = callees.iter().copied().filter(|&callee| walks(callee));
   let direct = direct.collect::<Vec<_>>();
   if !direct.is_empty() {
      return direct.into_iter().single(WHAT);
   }
   let inner = callees
      .into_iter()
      .filter_map(|callee| ix.func(callee).ok())
      .flat_map(|func| func.calls());
   inner.filter(|&callee| walks(callee)).agreed(WHAT)
}

fn called_push(ix: &CodeMap<'_>, build: &Func<'_>, least: usize) -> Found<(usize, usize)> {
   const SMALLEST: usize = 0x100;
   let push = build.calls().into_iter().commonest(least);
   let push = push.ok_or("no row goes into the menu")?;
   let head = ix.func(push)?.head(HEAD);
   let numbers = head.iter().filter_map(|step| step.op.constant());
   let mut sizes = numbers.filter_map(|(_, value)| usize::try_from(value).ok());
   let size = sizes.find(|size| (SMALLEST..=SCRATCH_BYTES).contains(size));
   Ok((push, size.ok_or("the push of rows copies no item")?))
}

fn add_row(ix: &CodeMap<'_>, build: &Func<'_>, body: &Body) -> Found<(AddRow, usize)> {
   const ROWS: usize = 8;
   if let Some(push) = inlined_push(ix, body, None, ROWS) {
      return Ok((AddRow::Push(push.start), push.item));
   }
   match called_push(ix, build, ROWS) {
      Ok((push, size)) => Ok((AddRow::Push(push), size)),
      Err(err) => {
         let grown = inlined_growth(ix, body, None, ROWS);
         let (grow, size) = grown
            .filter(|&(_, size)| size <= SCRATCH_BYTES)
            .ok_or(err)?;
         Ok((AddRow::Grow(grow), size))
      },
   }
}

fn item_menu(ix: &CodeMap<'_>, build: &Func<'_>) -> Found<TargetMenu> {
   const TEXT: usize = 16;
   let body = build.flat_body();
   let (add, size) = add_row(ix, build, &body)?;
   let rows = rows_step(ix, build, size)?;
   let new = item_new(ix, &body.steps, b"privacy")?;
   let head = ix.func(new)?.head(TEXT);
   let text = head.iter().find_map(|step| step.op.callee());
   let id_arg = id_arg(ix, build).ok_or_else(|| format!("{build:?} keeps no id"))?;
   let (select, action_tag) = item_select(ix, build)?;
   Ok(TargetMenu {
      build: build.start,
      rows,
      id_from: id_arg,
      plain: Some(ItemMenu {
         bytes: size,
         add,
         make: new,
         label: text.ok_or("the constructor of a row makes no text")?,
         pick: RowPick {
            func:   select,
            action: action_tag,
         },
      }),
   })
}

pub(in crate::locate) fn item_new(ix: &CodeMap<'_>, steps: &[Step], id: &[u8]) -> Found<usize> {
   let (text, len) = (ix.isa.takes_after_slot(0)?, ix.isa.takes_after_slot(1)?);
   let mut passed = (None, None);
   let mut makers = Vec::new();
   for step in steps {
      if step.sets(text) {
         passed.0 = None;
      }
      if step.sets(len) {
         passed.1 = None;
      }
      match step.op {
         Op::Addr { reg, target } if reg == text => passed.0 = Some(target),
         Op::Imm { reg, value } if reg == len => passed.1 = Some(value),
         Op::Call(maker) => {
            if let (Some(at), Some(long)) = std::mem::take(&mut passed)
               && long == id.len() as u64
               && ix.image.read(at, id.len()) == Some(id)
            {
               makers.push(maker);
            }
         },
         _ => {},
      }
   }
   makers.into_iter().agreed("constructor of the menu row")
}

fn id_arg(ix: &CodeMap<'_>, build: &Func<'_>) -> Option<usize> {
   const ARGS: [usize; 3] = [0, 1, 2];
   let body = Body::new(ix, build.head(HEAD));
   let mut live = ARGS.map(|index| ix.isa.slot_arg(index));
   if live.contains(&None) {
      return None;
   }
   for line in body.lines() {
      if flow::calls(line.step) && !flow::checks_stack(ix.isa, &body.steps, line.at) {
         return None;
      }
      let on_stack = |into| line.on_stack(into).is_some();
      let kept = line.op().stores().find_map(|(value, into)| {
         let Value::Reg(value) = value else {
            return None;
         };
         let arg = live.iter().position(|&arg| arg == Some(value))?;
         (into.size == 8 && on_stack(into)).then_some(arg)
      });
      if kept.is_some() {
         return kept;
      }
      for arg in &mut live {
         arg.take_if(|reg: &mut Reg| line.step.sets(*reg));
      }
   }
   None
}

pub(in crate::locate) fn item_select(ix: &CodeMap<'_>, build: &Func<'_>) -> Found<(usize, u64)> {
   const CALL: usize = 5 * 8;
   const LARGEST: usize = 0x100;
   let out = ix.isa.returns_through()?;
   let steps = build
      .callers()
      .iter()
      .flat_map(Func::plain_steps)
      .collect::<Vec<_>>();
   let addresses = steps.iter().filter_map(|step| step.op.address());
   let handlers = addresses.filter_map(|(_, at)| {
      let call = ix.image.one_word_from(at.checked_add(CALL)?)?;
      ix.vtable(at).filter(|vtable| vtable.size <= LARGEST)?;
      Some((call, action_tag(ix, &ix.func(call).ok()?, out)?))
   });
   handlers.agreed("click handler of the menu")
}

fn action_tag(ix: &CodeMap<'_>, handler: &Func<'_>, out: Reg) -> Option<u64> {
   const VTABLE: isize = 16;
   let body = Body::new(ix, handler.head(HEAD));
   let holds = RegSet::along(ix.isa, &body.steps, out);
   let mut tag = None;
   let mut has_vtable = false;
   for (line, holds) in body.lines().zip(holds) {
      let stored = line.op().stores().chain(ix.stored(line.step));
      for (value, into) in stored.filter(|(_, into)| into.size == 8 && holds.has(into.base)) {
         has_vtable |= into.disp == VTABLE;
         let number = match value {
            Value::Imm(number) => Some(number),
            Value::Reg(ZERO) if ix.isa == Isa::Aarch64 => Some(0),
            Value::Reg(reg) => {
               match line.reg(reg) {
                  Val::Imm(number) => Some(number),
                  _ => None,
               }
            },
         };
         tag = number.filter(|_| into.disp == 0).or(tag);
      }
   }
   tag.filter(|_| has_vtable)
}
