use crate::{
   Found,
   index::{
      CodeMap,
      Isa,
      Op,
      Reg,
      Step,
      flow::{
         Val,
         follow,
         walk,
      },
   },
   locate::argument_on_stack,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SessionInFront {
   pub accessor: usize,
   pub window:   usize,
   pub app:      usize,
   pub field:    isize,
   pub reads:    Vec<isize>,
}

const HEAD: usize = 16;
const AFTER: usize = 48;
const MIN_FIELD: isize = 0x1000;
const MAX_READ: isize = 0x100;

pub fn session_in_front(ix: &CodeMap<'_>, render: usize, args: usize) -> Found<SessionInFront> {
   let pair = match ix.isa {
      Isa::X86_64 { win64: true } if args < 6 => {
         return Err(format!(
            "the render takes {args} arguments, the window and app are not on the stack"
         ));
      },
      Isa::X86_64 { win64: true } => Some((args - 2, args - 1)),
      Isa::X86_64 { win64: false } => None,
      _ => return Err("only x86-64 builds are supported".to_owned()),
   };
   let (Some(arg0), Some(arg1)) = (ix.isa.arg(0), ix.isa.arg(1)) else {
      return Err("arguments aren't in registers".to_owned());
   };
   let func = ix.func(render)?;
   let steps = func.plain_steps();
   let held = passed_args(ix, &steps, [arg0, arg1]);
   let sites = steps
      .iter()
      .zip(&held)
      .enumerate()
      .filter_map(|(index, (step, &passed))| {
         let Op::Call(target) = step.op else {
            return None;
         };
         let [Some(window), Some(app)] = passed else {
            return None;
         };
         pair
            .map_or(app == window + 1, |pair| pair == (window, app))
            .then_some((index, target, window, app))
      })
      .collect::<Vec<_>>();
   let mut found = Vec::<SessionInFront>::new();
   for &(index, target, window, app) in &sites {
      let Some(field) = window_field(ix, target, arg0) else {
         continue;
      };
      let reads = result_reads(ix, &steps[index + 1..steps.len().min(index + 1 + AFTER)]);
      if reads.is_empty() {
         continue;
      }
      match found
         .iter_mut()
         .find(|known| known.accessor == target && (known.window, known.app) == (window, app))
      {
         Some(known) => {
            known.reads.extend(reads);
            known.reads.sort_unstable();
            known.reads.dedup();
         },
         None => {
            found.push(SessionInFront {
               accessor: target,
               window,
               app,
               field,
               reads,
            });
         },
      }
   }
   match &found[..] {
      [one] => Ok(one.clone()),
      [] => {
         Err(format!(
            "none of the {} window and app calls in the user panel render reads a window field \
             and hands back a session",
            sites.len()
         ))
      },
      _ => Err(format!("{} window accessors fit, not 1", found.len())),
   }
}

fn passed_args(ix: &CodeMap<'_>, steps: &[Step], regs: [Reg; 2]) -> Vec<[Option<usize>; 2]> {
   let mut held = vec![[None; 2]; steps.len()];
   walk(ix.isa, steps, |index, step, vals| {
      if matches!(step.op, Op::Call(_)) {
         held[index] = regs.map(|reg| {
            match vals[usize::from(reg)] {
               Val::Parked { slot, shift_by: 0 } => argument_on_stack(ix, slot),
               _ => None,
            }
         });
      }
   });
   for (n, entry) in (0..).map_while(|n| ix.isa.arg(n).map(|reg| (n, reg))) {
      let mut index = 0;
      follow(ix.isa, steps, entry, |step, holds| {
         if matches!(step.op, Op::Call(_)) {
            for (slot, &reg) in held[index].iter_mut().zip(&regs) {
               if holds(reg) {
                  slot.get_or_insert(n);
               }
            }
         }
         index += 1;
      });
   }
   held
}

fn window_field(ix: &CodeMap<'_>, accessor: usize, arg0: u8) -> Option<isize> {
   let steps = ix.func(accessor).ok()?.steps();
   steps.iter().take(HEAD).find_map(|step| {
      match step.op {
         Op::Load {
            base,
            disp,
            size: 4,
            ..
         } if base == arg0 && disp >= MIN_FIELD => Some(disp),
         _ => None,
      }
   })
}

fn result_reads(ix: &CodeMap<'_>, after: &[Step]) -> Vec<isize> {
   let mut reads = Vec::new();
   follow(ix.isa, after, ix.isa.ret(), |step, holds| {
      if let Op::Load {
         base,
         disp,
         size: 8,
         ..
      } = step.op
         && holds(base)
         && (0..MAX_READ).contains(&disp)
         && disp % 8 == 0
      {
         reads.push(disp);
      }
   });
   crate::distinct(&mut reads);
   reads
}
