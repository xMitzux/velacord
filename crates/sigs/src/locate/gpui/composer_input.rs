use super::{
   Expr,
   Trace,
   current_view,
   render_window,
   trace,
   unique,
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
      Value,
   },
};

const RICH: &[u8] = b"mana_gpui::components::rich_text::state::RichTextState";

fn steps(ix: &Index<'_>, f: &Func<'_>) -> Vec<Step> {
   if ix.isa == Isa::Aarch64 {
      f.flat_steps()
   } else {
      f.steps()
   }
}

fn callback_steps(ix: &Index<'_>, f: &Func<'_>) -> Vec<Step> {
   let mut result = Vec::new();
   for step in steps(ix, f) {
      if ix.isa == Isa::Aarch64
         && let Op::Call(target) = step.op
         && let Ok(stub) = ix.func(target)
         && stub.size() <= 48
      {
         let body = stub.steps();
         if let Some((last, setup)) = body.split_last()
            && let Native::Arm64(phoenix_hook::arm64::Insn::Br { rn }) = last.native
            && setup
               .iter()
               .any(|s| matches!(s.op, Op::Load { reg, base: 2, offset: 24, size: 8 } if reg == rn))
         {
            result.extend_from_slice(setup);
         }
      }
      result.push(step);
   }
   result
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub struct ComposerInput {
   pub editor: usize,
   pub active: usize,
   pub insert: Insertion,
   pub field:  Option<usize>,
}

fn active_window(ix: &Index<'_>) -> Found<usize> {
   let log = b"caret focus state changed";
   let f = ix.literal(log).one("rich-text caret focus change")?;
   let steps = steps(ix, &f);
   let before = steps
      .iter()
      .position(|step| {
         matches!(step.op, Op::Addr { target, .. }
      if ix.image.read(target, log.len()) == Some(log))
      })
      .ok_or("caret focus log")?;
   let windows = [parameter(ix, 0).field(0, 8).field(0, 8), parameter(ix, 1)];
   let apps = [parameter(ix, 3), parameter(ix, 2).field(0, 8)];
   let mut offsets = Vec::new();
   let mut checks = Vec::new();
   let cell = |step: &crate::index::Step, regs: &Trace, window: &Expr| {
      let Op::Load {
         base,
         offset: 16,
         size: 1,
         ..
      } = step.op
      else {
         return None;
      };
      let Expr::Field(owner, field, 8) = regs.get(base) else {
         return None;
      };
      (*owner == *window)
         .then(|| usize::try_from(field).ok())
         .flatten()
   };
   trace(ix, &steps[..before], |step, regs| {
      for window in &windows {
         offsets.extend(cell(step, regs, window));
      }
      if let Op::Call(target) = step.op
         && windows.contains(&argument(ix, regs, 0))
         && apps.contains(&argument(ix, regs, 1))
      {
         checks.push(target);
      }
   });
   for check in checks {
      let f = ix.func(check)?;
      let Some(getter) = f.calls().first().and_then(|&g| ix.func(g).ok()) else {
         continue;
      };
      trace(ix, &getter.steps(), |step, regs| {
         offsets.extend(cell(step, regs, &parameter(ix, 0)));
      });
   }
   unique(offsets, "rich-text window activation cell")
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub struct RichTextFocus {
   pub observer: usize,
   pub args:     ObserverArgs,
   pub entity:   usize,
   pub handle:   usize,
   pub focused:  usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub enum ObserverArgs {
   Captures,
   Context,
}

pub fn focus(ix: &Index<'_>) -> Found<RichTextFocus> {
   let observer = ix
      .literal(b"caret focus state changed")
      .one("rich-text caret focus change")?;
   let forms = [
      (
         ObserverArgs::Captures,
         parameter(ix, 1),
         parameter(ix, 0).field(0, 8).field(0, 8),
      ),
      (ObserverArgs::Context, parameter(ix, 0), parameter(ix, 1)),
   ];
   let mut clones = Vec::new();
   let mut tests = Vec::new();
   trace(ix, &steps(ix, &observer), |step, regs| {
      let Op::Call(target) = step.op else { return };
      let test = forms.iter().find_map(|(args, state, window)| {
         let Expr::Offset(base, handle) = argument(ix, regs, 0) else {
            return None;
         };
         (argument(ix, regs, 1) == *window && *base == *state)
            .then(|| Some((*args, usize::try_from(handle).ok()?, target)))
            .flatten()
      });
      if let Some(test) = test {
         tests.push(test);
      } else {
         clones.extend(captured_clone(ix, regs, target));
      }
   });
   let (args, handle, test) = unique(tests, "rich-text focus test")?;
   let (entity, clone, source) = match args {
      ObserverArgs::Captures => {
         clones
            .first()
            .copied()
            .ok_or("rich-text weak entity clone")?
      },
      ObserverArgs::Context => context_entity(ix, &observer)?,
   };
   if !loads(ix, clone, source, 8) {
      return Err("the weak entity's id no longer opens it".into());
   }
   let window = parameter(ix, 1);
   let mut focused = None;
   trace(ix, &steps(ix, &ix.func(test)?), |step, regs| {
      if focused.is_none()
         && let Op::Load {
            base,
            offset,
            size: 4,
            ..
         } = step.op
      {
         let bias = match regs.get(base) {
            read if read == window => Some(0),
            Expr::Offset(read, bias) if *read == window => Some(bias),
            _ => None,
         };
         focused = bias.and_then(|bias| usize::try_from(bias.checked_add(offset)?).ok());
      }
   });
   Ok(RichTextFocus {
      observer: observer.start,
      args,
      entity,
      handle,
      focused: focused.ok_or("window focus read")?,
   })
}

fn captured_clone(ix: &Index<'_>, regs: &Trace, target: usize) -> Option<(usize, usize, usize)> {
   [0, 1].into_iter().find_map(|source| {
      let Expr::Field(captures, entity, 8) = argument(ix, regs, source) else {
         return None;
      };
      (*captures == parameter(ix, 0) && entity > 0)
         .then(|| Some((usize::try_from(entity).ok()?, target, usize::from(source))))
         .flatten()
   })
}

fn context_entity(ix: &Index<'_>, body: &Func<'_>) -> Found<(usize, usize, usize)> {
   let mut found = Vec::new();
   for callback in body.callers().iter() {
      let mut clones = Vec::new();
      trace(ix, &steps(ix, callback), |step, regs| {
         let Op::Call(target) = step.op else { return };
         if target != body.start {
            if let Some((_, clone, source)) = captured_clone(ix, regs, target) {
               clones.push((regs.get(ix.isa.sret()), clone, source));
            }
            return;
         }
         let Expr::Stack(cx) = argument(ix, regs, 2) else {
            return;
         };
         found.extend(clones.iter().filter_map(|(into, clone, source)| {
            let Expr::Stack(into) = *into else {
               return None;
            };
            Some((usize::try_from(into - cx).ok()?, *clone, *source))
         }));
      });
   }
   unique(found, "rich-text context entity")
}

fn loads(ix: &Index<'_>, func: usize, source: usize, offset: isize) -> bool {
   let Ok(func) = ix.func(func) else {
      return false;
   };
   let mut found = false;
   trace(ix, &steps(ix, &func), |step, regs| {
      found |= matches!(step.op, Op::Load { base, offset: at, size: 8, .. }
         if at == offset && regs.get(base) == parameter(ix, source));
   });
   found
}

fn parameter(ix: &Index<'_>, n: usize) -> Expr {
   ix.isa.arg(n).map_or(Expr::Unknown, Expr::Arg)
}

fn argument(ix: &Index<'_>, regs: &Trace, n: u8) -> Expr {
   ix.isa.arg(usize::from(n)).map_or_else(
      || regs.load(regs.get(ix.isa.sp()), isize::from(n) * 8, 8),
      |arg| regs.get(arg),
   )
}

struct Update {
   editor:   Expr,
   app:      Expr,
   capture:  Expr,
   callback: usize,
   table:    usize,
   target:   usize,
}

fn updates(ix: &Index<'_>, f: &Func<'_>, mut visit: impl FnMut(Update)) {
   trace(ix, &steps(ix, f), |step, regs| {
      let Op::Call(target) = step.op else { return };
      let Expr::Imm(name) = argument(ix, regs, 2) else {
         return;
      };
      let Expr::Imm(vtable) = argument(ix, regs, 5) else {
         return;
      };
      let (Ok(name), Ok(vtable)) = (usize::try_from(name), usize::try_from(vtable)) else {
         return;
      };
      let Some(table) = ix.image.read(vtable, 40) else {
         return;
      };
      if ix.image.read(name, RICH.len()) != Some(RICH)
         || argument(ix, regs, 3) != Expr::Imm(RICH.len() as u64)
         || table[8..16] != 24_u64.to_le_bytes()
         || table[16..24] != 8_u64.to_le_bytes()
      {
         return;
      }
      let Some(callback) = ix.image.read_usize(vtable + 32) else {
         return;
      };
      let closure = argument(ix, regs, 4);
      let editor = argument(ix, regs, 1);
      if regs.load(closure.clone(), 8, 8) != editor {
         return;
      }
      visit(Update {
         editor,
         app: argument(ix, regs, 0),
         capture: regs.load(regs.load(closure, 0, 8), 0, 8),
         callback,
         table: vtable,
         target,
      });
   });
}

fn mention(ix: &Index<'_>) -> Found<(usize, usize, usize)> {
   let f = ix.source("chat/author_mention.rs").one("mention author")?;
   let mut found = Vec::new();
   updates(ix, &f, |update| {
      let Expr::Offset(pane, offset) = update.editor else {
         return;
      };
      if *pane != parameter(ix, 0) || update.app != parameter(ix, 3).field(0, 8) {
         return;
      }
      let Ok(offset) = usize::try_from(offset) else {
         return;
      };
      let Ok(callback) = ix.func(update.callback) else {
         return;
      };
      trace(ix, &callback_steps(ix, &callback), |step, regs| {
         if let Op::Call(insert) = step.op
            && argument(ix, regs, 0) == parameter(ix, 1)
            && let cx @ Expr::Stack(_) = argument(ix, regs, 3)
            && regs.load(cx, 0, 8) == parameter(ix, 3)
         {
            found.push((offset, update.target, insert));
         }
      });
   });
   unique(found, "author mention editor update")
}

fn draws_editor(ix: &Index<'_>, render: &Func<'_>, editor: usize, map: Option<usize>) -> bool {
   let (Some(pane), Some(slot)) = (ix.isa.slot_arg(0), ix.isa.slot()) else {
      return false;
   };
   let Ok(offset) = isize::try_from(editor) else {
      return false;
   };
   let body = steps(ix, render);
   let frame = |base: Reg| {
      base == ix.isa.sp()
         || match ix.isa {
            Isa::Aarch64 => base == 29,
            Isa::Thumb2 => false,
            #[cfg(desktop_locators)]
            Isa::X86_64 { .. } => base == 5,
         }
   };
   let mut saved = Vec::new();
   let mut homes = Vec::new();
   let mut direct_slots = Vec::new();
   trace(ix, &body[..body.len().min(95)], |step, regs| {
      if let Op::Store {
         base,
         offset,
         size: 8,
         value: Value::Reg(reg),
      } = step.op
         && reg == pane
         && regs.get(reg) == Expr::Arg(pane)
         && frame(base)
      {
         direct_slots.push((base, offset));
      }
      if let Op::Move { dst, src } = step.op
         && regs.get(src) == Expr::Arg(pane)
         && ix.isa.caller_saved() & (1 << dst) == 0
      {
         saved.push(Expr::Arg(dst).offset(offset));
         homes.push(dst);
      }
   });
   let slots = body
      .iter()
      .filter_map(|step| {
         match step.op {
            Op::Store {
               base,
               offset,
               size: 8,
               value: Value::Reg(reg),
            } if homes.contains(&reg) && frame(base) => Some((base, offset)),
            _ => None,
         }
      })
      .collect::<Vec<_>>();
   let still_pane = |slot: (Reg, isize), at: usize| {
      direct_slots.contains(&slot)
         && body[..at]
            .iter()
            .filter(
               |step| matches!(step.op, Op::Store { base, offset, .. } if (base, offset) == slot),
            )
            .count()
            == 1
   };
   body.iter().enumerate().any(|(at, step)| {
      if !matches!(step.op, Op::Offset { offset: n, .. } if n == offset)
         && !matches!(step.op, Op::Imm { value, .. } if value == editor as u64)
      {
         return false;
      }
      let pane_load = |s: &Step| match s.op {
         Op::Load {
            reg,
            base,
            offset: slot,
            size: 8,
         } if slots.contains(&(base, slot)) || still_pane((base, slot), at) => Some(reg),
         _ => None,
      };
      let reloaded = match step.op {
         Op::Offset { base: pane, .. } => body[at.saturating_sub(3)..at]
            .iter()
            .rev()
            .find(|s| s.writes & (1 << pane) != 0)
            .and_then(pane_load)
            .filter(|&reg| reg == pane)
            .map(|reg| Expr::Arg(reg).offset(offset))
            .into_iter()
            .collect::<Vec<_>>(),
         Op::Imm { .. } => {
            let mut written = 0_u32;
            let mut found = Vec::new();
            for s in body[..at].iter().rev() {
               if let Some(reg) = pane_load(s)
                  && written & (1 << reg) == 0
                  && ix.isa.caller_saved() & (1 << reg) == 0
               {
                  found.push(Expr::Arg(reg).offset(offset));
               }
               written |= s.writes;
            }
            found
         },
         _ => Vec::new(),
      };
      let mut clone = None;
      let mut read = None;
      let mut direct = false;
      trace(ix, &body[at..body.len().min(at + 20)], |s, regs| {
         if let Op::Call(target) = s.op {
            direct |= map == Some(target)
               && clone.as_ref().is_some_and(|out: &Expr| {
                  [0, 4].into_iter().zip(1..).all(|(field, index)| {
                     let read = argument(ix, regs, index);
                     read != Expr::Unknown && read == regs.load(out.clone(), field, 4)
                  })
               });
            if let Some(out) = clone.take()
               && argument(ix, regs, 0) == out
            {
               read = Some(target);
            } else if saved.contains(&regs.get(pane)) || reloaded.contains(&regs.get(pane))
            {
               clone = Some(regs.get(slot));
            }
         }
      });
      direct
         || read
            .and_then(|target| ix.func(target).ok())
            .is_some_and(|get| {
               steps(ix, &get).iter().any(|s| {
                  matches!(s.op, Op::Addr { target, .. }
            if ix.image.read(target, RICH.len()) == Some(RICH))
               })
            })
   })
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub enum Insertion {
   Call(usize),
   Update(InsertUpdate),
}

pub fn locate(ix: &Index<'_>) -> Found<ComposerInput> {
   let (editor, update_entity, insert_text) = mention(ix)?;
   let view = current_view(ix)?;
   let map = crate::locate::fields::entity_map(ix)
      .ok()
      .map(|(_, get)| get);
   let draws = |render: &Func<'_>| {
      render_window(ix, render.start, view).is_ok_and(|slot| slot == 3)
         && draws_editor(ix, render, editor, map)
   };
   let bar = ix.func(crate::locate::composer::composer_buttons(ix)?)?;
   let field = if draws(&bar) {
      None
   } else {
      Some(
         ix.literal(b"composer-field")
            .filter(draws)
            .one("message box render")?
            .start,
      )
   };
   let mut wrappers = Vec::new();
   for site in ix.func(update_entity)?.flat_call_sites() {
      let Some(f) = ix.function(site) else { continue };
      if f.size() > 192 {
         continue;
      }
      let calls = steps(ix, &f)
         .into_iter()
         .take_while(|s| s.op != Op::Ret)
         .filter_map(|s| {
            if let Op::Call(t) = s.op {
               Some(t)
            } else {
               None
            }
         })
         .collect::<Vec<_>>();
      if calls != [update_entity] {
         continue;
      }
      updates(ix, &f, |update| {
         if update.editor != parameter(ix, 0)
            || update.app != parameter(ix, 1)
            || update.capture != parameter(ix, 2)
            || update.target != update_entity
         {
            return;
         }
         if inserts_string(ix, update.callback, insert_text) {
            wrappers.push(f.start);
         }
      });
   }
   let insert = if wrappers.is_empty() {
      Insertion::Update(insert_update(ix)?)
   } else {
      Insertion::Call(unique(wrappers, "borrowed composer insert")?)
   };
   Ok(ComposerInput {
      editor,
      active: active_window(ix)?,
      insert,
      field,
   })
}

fn inserts_string(ix: &Index<'_>, callback: usize, insert_text: usize) -> bool {
   let Ok(callback) = ix.func(callback) else {
      return false;
   };
   let string = parameter(ix, 0).field(0, 8).field(0, 8);
   let (mut inserted, mut calls) = (false, 0);
   trace(ix, &callback_steps(ix, &callback), |step, regs| {
      if step.op == Op::Call(insert_text) {
         calls += 1;
         inserted |= argument(ix, regs, 0) == parameter(ix, 1)
            && argument(ix, regs, 1) == string.clone().field(8, 8)
            && argument(ix, regs, 2) == string.clone().field(16, 8);
      }
   });
   inserted && calls == 1
}

fn reports_done(ix: &Index<'_>, callback: usize) -> bool {
   let Ok(callback) = ix.func(callback) else {
      return false;
   };
   let done = parameter(ix, 0).field(16, 8);
   let mut reported = false;
   trace(ix, &callback_steps(ix, &callback), |step, regs| {
      reported |= matches!(step.op, Op::Store { base, offset: 0, size: 1, .. }
         if regs.get(base) == done);
   });
   reported
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct InsertUpdate {
   pub update:    usize,
   pub table:     usize,
   pub name:      usize,
   pub name_size: usize,
}

pub fn insert_update(ix: &Index<'_>) -> Found<InsertUpdate> {
   let (_, update, insert_text) = mention(ix)?;
   let mut found = Vec::new();
   for name in ix.text(RICH) {
      for f in ix.loaders(name..name + 1).iter() {
         if !f.calls().contains(&update) {
            continue;
         }
         updates(ix, f, |held| {
            if held.target == update
               && inserts_string(ix, held.callback, insert_text)
               && reports_done(ix, held.callback)
            {
               found.push((held.callback, InsertUpdate {
                  update,
                  table: held.table,
                  name,
                  name_size: RICH.len(),
               }));
            }
         });
      }
   }
   let bodies = found
      .iter()
      .filter_map(|&(callback, _)| ix.func(callback).ok())
      .map(|callback| callback.calls());
   unique(bodies, "borrowed composer insert callback")?;
   found
      .into_iter()
      .min_by_key(|&(callback, update)| (callback, update.table, update.name))
      .map(|(_, update)| update)
      .ok_or_else(|| "no borrowed composer insert update".to_owned())
}
