use iced_x86::{
   Instruction,
   Mnemonic,
   OpKind,
   Register,
};

use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
   },
   locate::{
      check_entry_for_hook,
      rail::loader,
      rail_entries::{
         decode,
         head,
         memory_at,
         targets,
      },
   },
   one,
};

const KEY_IN_STORE: &[u8] = b"guilds_bar.expanded_folders";
const UNREAD_MARK: &[u8] = b"rail-unread-bottom";
const LEAST_FIELD: isize = 0x100;
const NEAR_INSNS: usize = 5;
const FOLDER_INSNS: usize = 8;
const CASE_INSNS: usize = 8;
const ROWS_INSNS: usize = 60;
const MOST_TILE_BYTES: usize = 0x100;
const ARC_HEAD: u64 = 0x10;
const FULL_OPACITY: u32 = 0x3F80_0000;
const SINGLE: u64 = u64::MAX;
pub const SET_ITEMS: isize = 0x18;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RailFolders {
   pub set:           usize,
   pub reload:        usize,
   pub scope:         usize,
   pub client:        usize,
   pub open:          usize,
   pub tile:          usize,
   pub shown:         usize,
   pub expanded:      isize,
   pub selected:      isize,
   pub positions:     isize,
   pub positions_len: isize,
   pub position_tag:  u32,
   pub stride:        usize,
   pub guilds:        isize,
   pub guilds_len:    isize,
   pub folder_id:     isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RailRows {
   pub draw:  usize,
   pub index: isize,
}

struct Store {
   set:    usize,
   reader: usize,
   reload: usize,
}

struct Reload {
   scope:    usize,
   client:   usize,
   expanded: isize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct Folder {
   stride:     usize,
   folder_id:  isize,
   guilds_len: isize,
}

fn whole(ix: &CodeMap<'_>, start: usize) -> Found<Vec<Instruction>> {
   let func = ix.func(start)?;
   Ok(decode(ix, func.start, func.end, usize::MAX))
}

fn callers(ix: &CodeMap<'_>, callee: usize) -> Vec<usize> {
   let mut starts = ix.func(callee).map_or_else(
      |_| Vec::new(),
      |func| {
         func
            .callers()
            .iter()
            .map(|caller| caller.start)
            .collect::<Vec<_>>()
      },
   );
   crate::distinct(&mut starts);
   starts
}

fn calls(ix: &CodeMap<'_>, func: usize) -> Vec<usize> {
   ix.func(func).map_or_else(
      |_| Vec::new(),
      |func| {
         func
            .calls_near()
            .into_iter()
            .map(|(_, callee)| callee)
            .collect()
      },
   )
}

fn field(insn: &Instruction, operand: u32) -> Option<(Register, isize)> {
   let (base, index, _, disp) = memory_at(insn, operand)?;
   (base.is_gpr64() && index == Register::None).then_some((base, disp))
}

fn frame(register: Register) -> bool {
   matches!(register, Register::RSP | Register::RBP)
}

fn is_call_to(insn: &Instruction, callee: usize) -> bool {
   insn.mnemonic() == Mnemonic::Call && insn.near_branch_target() == callee as u64
}

fn tests_single(insn: &Instruction) -> Option<Register> {
   if insn.mnemonic() != Mnemonic::Cmp || insn.memory_size().size() != 8 {
      return None;
   }
   let (base, disp) = field(insn, 0)?;
   (disp == 0 && insn.op1_kind() == OpKind::Immediate8to64 && insn.immediate(1) == SINGLE)
      .then_some(base)
}

fn store(ix: &CodeMap<'_>) -> Found<Store> {
   let mut users = ix
      .text(KEY_IN_STORE)
      .into_iter()
      .flat_map(|at| {
         ix.words_above(at)
            .filter(move |slot| slot.ptr == at && slot.len == KEY_IN_STORE.len())
            .map(|slot| slot.slot)
            .collect::<Vec<_>>()
      })
      .flat_map(|slot| ix.reads_of(slot..slot + 1))
      .filter_map(|(site, _)| ix.function(site).map(|func| func.start))
      .collect::<Vec<_>>();
   crate::distinct(&mut users);
   let mut found = Vec::new();
   for &reader in &users {
      let &[reload] = callers(ix, reader).as_slice() else {
         continue;
      };
      let mut opens_and_closes = Vec::new();
      for user in callers(ix, reload) {
         let insns = whole(ix, user)?;
         opens_and_closes.extend(users.iter().copied().filter(|&set| {
            let asked = |open: bool| told(ix.isa, &insns, set, open);
            set != reader && asked(true) && asked(false)
         }));
      }
      found.extend(
         opens_and_closes
            .into_iter()
            .map(|set| (set, reader, reload)),
      );
   }
   let (set, reader, reload) = one("the open folders' setter and reload", &found)?;
   Ok(Store {
      set,
      reader,
      reload,
   })
}

fn told(isa: Isa, insns: &[Instruction], set: usize, open: bool) -> bool {
   let flag = if matches!(isa, Isa::X86_64 { win64: true }) {
      Register::R8
   } else {
      Register::RDX
   };
   insns
      .iter()
      .enumerate()
      .filter(|(_, insn)| is_call_to(insn, set))
      .any(|(at, _)| {
         insns[at.saturating_sub(NEAR_INSNS)..at]
            .iter()
            .rev()
            .find(|insn| {
               insn.op0_kind() == OpKind::Register && insn.op0_register().full_register() == flag
            })
            .is_some_and(|insn| {
               if open {
                  insn.mnemonic() == Mnemonic::Mov
                     && matches!(insn.op1_kind(), OpKind::Immediate8 | OpKind::Immediate32)
                     && insn.immediate(1) == 1
               } else {
                  insn.mnemonic() == Mnemonic::Xor
                     && insn.op1_kind() == OpKind::Register
                     && insn.op1_register() == insn.op0_register()
               }
            })
      })
}

fn counts_open(ix: &CodeMap<'_>, store: &Store, expanded: isize) -> Found<bool> {
   for user in callers(ix, store.reload) {
      let counted = whole(ix, user)?.iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Cmp
            && field(insn, 0).is_some_and(|(_, disp)| disp == expanded + SET_ITEMS)
            && insn.op1_kind() == OpKind::Immediate8to64
            && insn.immediate(1) == 0
      });
      if counted {
         return Ok(true);
      }
   }
   Ok(false)
}

fn reload(ix: &CodeMap<'_>, store: &Store) -> Found<Reload> {
   let called = calls(ix, store.reload);
   let at = called
      .iter()
      .position(|&callee| callee == store.reader)
      .ok_or("the folder reload never reads the store")?;
   let &[scope, client] = &called[..at] else {
      return Err(format!(
         "the folder reload makes {at} calls before it reads the store, not two"
      ));
   };
   let both = callers(ix, store.reload)
      .iter()
      .filter(|&&user| {
         calls(ix, user)
            .windows(2)
            .any(|pair| pair == [scope, client])
      })
      .count();
   if both < 2 {
      return Err(format!(
         "{both} other users of the folder reload fetch the client the same way"
      ));
   }
   let insns = whole(ix, store.reload)?;
   let read = insns
      .iter()
      .position(|insn| is_call_to(insn, store.reader))
      .ok_or("the folder reload has no direct call to the reader")?;
   let mut offsets = insns[read..]
      .iter()
      .filter_map(|insn| {
         match insn.mnemonic() {
            Mnemonic::Add
               if insn.op0_kind() == OpKind::Register
                  && insn.op1_kind() == OpKind::Immediate32to64 =>
            {
               (insn.op0_register() != Register::RSP).then(|| insn.immediate(1) as isize)
            },
            Mnemonic::Lea => {
               let (base, disp) = field(insn, 1)?;
               (!frame(base)).then_some(disp)
            },
            _ => None,
         }
      })
      .filter(|&disp| disp >= LEAST_FIELD)
      .collect::<Vec<_>>();
   crate::distinct(&mut offsets);
   let expanded = one("which folders in the server list are open", &offsets)?;
   Ok(Reload {
      scope,
      client,
      expanded,
   })
}

fn asks_open(ix: &CodeMap<'_>, store: &Store, expanded: isize) -> Found<usize> {
   let mut asked = Vec::new();
   for user in callers(ix, store.reload) {
      let insns = whole(ix, user)?;
      let mut found = insns
         .iter()
         .enumerate()
         .filter(|(_, insn)| {
            insn.mnemonic() == Mnemonic::Lea
               && field(insn, 1).is_some_and(|(base, disp)| !frame(base) && disp == expanded)
         })
         .filter_map(|(at, _)| {
            insns[at..]
               .iter()
               .take(NEAR_INSNS)
               .find(|insn| insn.mnemonic() == Mnemonic::Call)
               .map(|call| call.near_branch_target() as usize)
         })
         .collect::<Vec<_>>();
      crate::distinct(&mut found);
      asked.extend(found);
   }
   asked.sort_unstable();
   let twice = asked
      .chunk_by(|one, other| one == other)
      .filter(|group| group.len() >= 2)
      .map(|group| group[0])
      .collect::<Vec<_>>();
   one("the check for an open folder", &twice)
}

fn folder(insns: &[Instruction], open: usize) -> Vec<Folder> {
   let mut out = Vec::new();
   for (at, _) in insns
      .iter()
      .enumerate()
      .filter(|(_, insn)| is_call_to(insn, open))
   {
      let before = &insns[at.saturating_sub(FOLDER_INSNS)..at];
      let Some((test, node)) = before
         .iter()
         .enumerate()
         .rev()
         .find_map(|(at, insn)| tests_single(insn).map(|node| (at, node)))
      else {
         continue;
      };
      let id = before[test..].iter().find_map(|insn| {
         let (base, disp) = field(insn, 1)?;
         (insn.mnemonic() == Mnemonic::Lea && base == node && disp > 0).then_some(disp)
      });
      let len = insns[at + 1..].iter().take(NEAR_INSNS).find_map(|insn| {
         let (base, disp) = field(insn, 1)?;
         (insn.mnemonic() == Mnemonic::Mov && base == node && disp > 0).then_some(disp)
      });
      let step = before[..test].iter().rev().find_map(|insn| {
         let (base, index, scale, disp) = memory_at(insn, 1)?;
         (insn.mnemonic() == Mnemonic::Lea && base == node && index != Register::None && disp == 0)
            .then_some((index, scale as usize))
      });
      let stride = step.and_then(|(index, scale)| {
         before[..test].iter().find_map(|insn| {
            let (base, by, times, disp) = memory_at(insn, 1)?;
            (insn.mnemonic() == Mnemonic::Lea
               && insn.op0_register() == index
               && base == by
               && disp == 0)
               .then_some((1 + times as usize) * scale)
         })
      });
      if let (Some(folder_id), Some(guilds_len), Some(stride)) = (id, len, stride) {
         out.push(Folder {
            stride,
            folder_id,
            guilds_len,
         });
      }
   }
   out
}

fn picks(insns: &[Instruction], stride: usize) -> Option<(Register, Register, isize)> {
   let (multiply, shift) = insns.iter().enumerate().find_map(|(at, insn)| {
      let (base, index, scale, disp) = memory_at(insn, 1)?;
      if insn.mnemonic() != Mnemonic::Lea || base != index || base == Register::None || disp != 0 {
         return None;
      }
      let shift = insns.get(at + 1)?;
      (shift.mnemonic() == Mnemonic::Shl
         && shift.op0_register() == insn.op0_register()
         && shift.op1_kind() == OpKind::Immediate8
         && (1 + scale as usize) << shift.immediate8() == stride)
         .then_some((insn, at + 1))
   })?;
   let picked = multiply.op0_register();
   insns[shift..].iter().find_map(|insn| {
      let (rail, positions) = field(insn, 1)?;
      (insn.mnemonic() == Mnemonic::Add
         && insn.op0_register() == picked
         && positions >= LEAST_FIELD)
         .then_some((picked, rail, positions))
   })
}

fn position_case(ix: &CodeMap<'_>, item: usize, stride: usize) -> Found<(u32, isize)> {
   let func = ix.func(item)?;
   let table = head(ix, func.start, func.end)?.table;
   let cases = targets(ix, table, func.start..func.end)
      .into_iter()
      .filter_map(|(tag, target)| {
         let insns = decode(ix, target, func.end, CASE_INSNS);
         let (_, rail, positions) = picks(&insns, stride)?;
         insns
            .iter()
            .any(|insn| {
               insn.mnemonic() == Mnemonic::Cmp && field(insn, 1) == Some((rail, positions + 8))
            })
            .then_some((tag, positions))
      })
      .collect::<Vec<_>>();
   one("the server and folder case", &cases)
}

fn guild_list(insns: &[Instruction], positions: isize, folder: Folder) -> (bool, Vec<isize>) {
   let mut id_seen = false;
   let mut lists = Vec::new();
   for (at, insn) in insns.iter().enumerate() {
      let Some(node) = tests_single(insn) else {
         continue;
      };
      let from_positions = picks(&insns[at.saturating_sub(FOLDER_INSNS)..at], folder.stride)
         .is_some_and(|(picked, _, found)| picked == node && found == positions);
      if !from_positions {
         continue;
      }
      let after = &insns[at + 1..insns.len().min(at + 1 + FOLDER_INSNS)];
      id_seen |= after.iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Mov && field(insn, 1) == Some((node, folder.folder_id))
      });
      let loaded = |disp: Option<isize>| {
         after.iter().find_map(move |insn| {
            let (base, found) = field(insn, 1)?;
            (insn.mnemonic() == Mnemonic::Mov
               && base == node
               && disp.map_or(found > 0 && found != folder.guilds_len, |disp| {
                  disp == found
               }))
            .then_some((insn.op0_register(), found))
         })
      };
      let (Some((list, guilds)), Some((len, _))) = (loaded(None), loaded(Some(folder.guilds_len)))
      else {
         continue;
      };
      if after.iter().any(|insn| {
         insn.mnemonic() == Mnemonic::Lea && memory_at(insn, 1) == Some((list, len, 8, 0))
      }) {
         lists.push(guilds);
      }
   }
   (id_seen, lists)
}

fn tile(
   ix: &CodeMap<'_>,
   item: usize,
   open: usize,
   expanded: isize,
) -> Found<(usize, usize, isize)> {
   let mut small = calls(ix, item);
   crate::distinct(&mut small);
   let found = small
      .into_iter()
      .filter_map(|callee| {
         let func = ix.func(callee).ok()?;
         if func.size() > MOST_TILE_BYTES {
            return None;
         }
         let insns = whole(ix, callee).ok()?;
         let &[tile] = calls(ix, callee).as_slice() else {
            return None;
         };
         let selected = insns.iter().find_map(|insn| {
            let (base, disp) = field(insn, 1)?;
            (insn.mnemonic() == Mnemonic::Movups && !frame(base) && disp >= LEAST_FIELD)
               .then_some(disp)
         })?;
         let opaque = insns.iter().any(|insn| {
            insn.mnemonic() == Mnemonic::Mov
               && insn.op1_kind() == OpKind::Immediate32
               && insn.immediate32() == FULL_OPACITY
         });
         let counted = insns.iter().any(|insn| {
            insn.mnemonic() == Mnemonic::Add
               && insn.op0_kind() == OpKind::Register
               && insn.op0_register() != Register::RSP
               && insn.op1_kind() == OpKind::Immediate8to64
               && insn.immediate(1) == ARC_HEAD
         });
         (opaque && counted).then_some((callee, tile, selected))
      })
      .collect::<Vec<_>>();
   let (single, tile, selected) = one("the server tile", &found)?;
   let users = callers(ix, tile);
   let rows = users
      .iter()
      .copied()
      .filter(|&row| row != single && calls(ix, row).contains(&open))
      .filter(|&row| {
         whole(ix, row).is_ok_and(|insns| {
            let reads = |disp: isize| {
               insns.iter().any(|insn| {
                  insn.mnemonic() == Mnemonic::Mov
                     && field(insn, 1).is_some_and(|(base, found)| !frame(base) && found == disp)
               })
            };
            let asks = insns.iter().any(|insn| {
               insn.mnemonic() == Mnemonic::Lea
                  && field(insn, 1).is_some_and(|(base, found)| !frame(base) && found == expanded)
            });
            reads(selected) && reads(selected + 8) && asks
         })
      })
      .collect::<Vec<_>>();
   let row = one("the folder row that draws the same tile", &rows)?;
   let inside = users
      .into_iter()
      .filter(|&user| user != single && user != row)
      .collect::<Vec<_>>();
   let inside = one("the view of a server inside a folder", &inside)?;
   Ok((tile, shown(ix, inside, tile)?, selected))
}

fn shown(ix: &CodeMap<'_>, inside: usize, tile: usize) -> Found<usize> {
   let insns = whole(ix, inside)?;
   let drawn = insns
      .iter()
      .position(|insn| is_call_to(insn, tile))
      .ok_or("the server inside a folder has no direct call to its tile")?;
   let faded = insns[..drawn]
      .iter()
      .rev()
      .take_while(|insn| insn.mnemonic() != Mnemonic::Call)
      .any(|insn| {
         matches!(insn.mnemonic(), Mnemonic::Movd | Mnemonic::Movss)
            && insn.op1_kind() == OpKind::Register
            && insn.op1_register() == Register::XMM0
            && field(insn, 0).is_some_and(|(base, _)| base == Register::RSP)
      });
   if !faded {
      return Err("a server inside a folder gets no opacity from a call".to_owned());
   }
   let called = calls(ix, inside);
   let found = called
      .windows(2)
      .filter_map(|pair| (pair[1] == tile && callers(ix, pair[0]) == [inside]).then_some(pair[0]))
      .collect::<Vec<_>>();
   one("how far a folder is open", &found)
}

pub fn rows(ix: &CodeMap<'_>, item: usize, open: usize) -> Found<RailRows> {
   let func = ix.func(item)?;
   let len = head(ix, func.start, func.end)?.len;
   let given = if matches!(ix.isa, Isa::X86_64 { win64: true }) {
      Register::RCX
   } else {
      Register::RDI
   };
   let found = callers(ix, item)
      .into_iter()
      .filter(|&func| calls(ix, func).contains(&open))
      .filter_map(|func| {
         let insns = whole(ix, func).ok()?;
         let head = &insns[..insns.len().min(ROWS_INSNS)];
         let taken = head.iter().find_map(|insn| {
            (insn.mnemonic() == Mnemonic::Mov && field(insn, 1) == Some((given, 0)))
               .then(|| insn.op0_register())
         })?;
         let once = head.iter().any(|insn| {
            insn.mnemonic() == Mnemonic::Cmp
               && field(insn, 0) == Some((taken, 0))
               && insn.op1_kind() == OpKind::Immediate8to64
               && insn.immediate(1) == 0
         });
         let compared = head.iter().position(|insn| {
            insn.mnemonic() == Mnemonic::Cmp
               && insn.op0_kind() == OpKind::Register
               && field(insn, 1).is_some_and(|(base, disp)| !frame(base) && disp == len)
         })?;
         let asked = head[compared].op0_register();
         let slot = head[..compared].iter().rev().find_map(|insn| {
            (insn.mnemonic() == Mnemonic::Mov
               && insn.op0_kind() == OpKind::Register
               && insn.op0_register() == asked)
               .then(|| field(insn, 1))
         })??;
         let kept = head[..compared].iter().find_map(|insn| {
            (insn.mnemonic() == Mnemonic::Mov
               && insn.op1_kind() == OpKind::Register
               && field(insn, 0) == Some(slot))
            .then(|| insn.op1_register())
         })?;
         let index = head[..compared].iter().find_map(|insn| {
            let (base, disp) = field(insn, 1)?;
            (insn.mnemonic() == Mnemonic::Mov
               && insn.op0_register() == kept
               && base == taken
               && disp > 0)
               .then_some(disp)
         })?;
         once.then_some(RailRows { draw: func, index })
      })
      .collect::<Vec<_>>();
   one("the rows of the server list", &found)
}

pub fn unread(ix: &CodeMap<'_>, render: usize, open: usize) -> Found<usize> {
   let mark = loader(ix, UNREAD_MARK)?;
   let steps = calls(ix, render);
   let drawn = steps.iter().position(|&callee| callee == mark);
   let marked = drawn
      .and_then(|at| steps[..at].last().copied())
      .ok_or("the server list never draws its unread mark")?;
   if !calls(ix, marked).contains(&open) {
      return Err(format!(
         "{marked:#x} looks for unread servers without asking for open folders"
      ));
   }
   check_entry_for_hook(ix, marked).map(|()| marked)
}

pub fn folders(ix: &CodeMap<'_>, item: usize) -> Found<RailFolders> {
   if !matches!(ix.isa, Isa::X86_64 { .. }) {
      return Err("server folders are x86-64 only".to_owned());
   }
   let store = store(ix)?;
   let Reload {
      scope,
      client,
      expanded,
   } = reload(ix, &store)?;
   if !counts_open(ix, &store, expanded)? {
      return Err(format!(
         "nothing counts the open folders at rail+{:#x}",
         expanded + SET_ITEMS
      ));
   }
   let open = asks_open(ix, &store, expanded)?;
   let askers = callers(ix, open)
      .into_iter()
      .map(|func| whole(ix, func))
      .collect::<Found<Vec<_>>>()?;
   let mut shapes = askers
      .iter()
      .flat_map(|insns| folder(insns, open))
      .collect::<Vec<_>>();
   crate::distinct(&mut shapes);
   let shape = one("the folder in the server list", &shapes)?;
   let (position_tag, positions) = position_case(ix, item, shape.stride)?;
   let mut id_seen = false;
   let mut lists = Vec::new();
   for insns in &askers {
      let (seen, found) = guild_list(insns, positions, shape);
      id_seen |= seen;
      lists.extend(found);
   }
   if !id_seen {
      return Err(format!(
         "no second place reads a folder id at +{:#x} from the entries at +{positions:#x}",
         shape.folder_id
      ));
   }
   crate::distinct(&mut lists);
   let guilds = one("the servers in a folder", &lists)?;
   let (tile, shown, selected) = tile(ix, item, open, expanded)?;
   Ok(RailFolders {
      set: store.set,
      reload: store.reload,
      scope,
      client,
      open,
      tile,
      shown,
      expanded,
      selected,
      positions,
      positions_len: positions + 8,
      position_tag,
      stride: shape.stride,
      guilds,
      guilds_len: shape.guilds_len,
      folder_id: shape.folder_id,
   })
}
