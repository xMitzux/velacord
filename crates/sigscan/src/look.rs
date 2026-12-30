use std::{
   collections::HashMap,
   ops::Range,
   slice,
};

use misstep::{
   OptionExt as _,
   Report,
};
use phoenix_hook::{
   arm64,
   image::Image,
   pattern::Pattern,
   x86,
};
use phoenix_sigs::index::{
   CodeMap,
   Isa,
   Native,
   Op,
   op,
};

const PLACES: usize = 16;
const LINES: usize = 64;

pub struct Look<'a> {
   pub image: &'a Image<'a>,
   pub arm64: bool,
}

impl Look<'_> {
   fn place(&self, addr: usize) -> String {
      format!(
         "{addr:#x} (rva {:#x})",
         addr.wrapping_sub(self.image.base())
      )
   }

   fn function(&self, addr: usize) -> String {
      self
         .image
         .ends_of_function(addr)
         .map_or_else(String::new, |(start, _)| {
            format!("   {} at +{:#x}", self.place(start), addr - start)
         })
   }

   fn loads(&self, targets: Range<usize>) {
      let lines: Vec<String> = if self.arm64 {
         arm64::references_in_code(self.image, slice::from_ref(&targets))
            .into_iter()
            .map(|(at, to)| {
               format!(
                  "{} -> {}{}",
                  self.place(at),
                  self.place(to),
                  self.function(at)
               )
            })
            .collect()
      } else {
         x86::references_in_code(self.image, targets)
            .iter()
            .map(|load| self.load(load))
            .collect()
      };
      println!("   {} code refs", lines.len());
      lines
         .iter()
         .take(LINES)
         .for_each(|line| println!("   {line}"));
   }

   fn load(&self, load: &x86::ReferenceInCode) -> String {
      format!(
         "{}  {}{}",
         self.place(load.line.addr),
         load.line.text,
         self.function(load.line.addr)
      )
   }

   pub fn strings(&self, text: &str) -> misstep::Result<()> {
      let found = self.image.find_bytes(text.as_bytes());
      if found.is_empty() {
         return Err(Report::msg(format!("the file never says {text:?}")));
      }
      for at in found.into_iter().take(PLACES) {
         println!("{text:?} at {}", self.place(at));
         if self.arm64 {
            self.loads(at.saturating_sub(LINES)..at + 1);
            continue;
         }
         let loads = x86::loads_of_literals(self.image, at);
         match loads.first().and_then(|load| load.line.target) {
            None => println!("   nothing reads it"),
            Some(start) if start < at => {
               println!("   {} bytes of its literal come first", at - start)
            },
            Some(_) => {},
         }
         loads
            .iter()
            .take(LINES)
            .for_each(|load| println!("   {}", self.load(load)));
      }
      Ok(())
   }

   pub fn scan(&self, pattern: &str) -> misstep::Result<()> {
      let pattern =
         Pattern::leak(pattern.to_owned()).context("a pattern is bytes and ?, like 48 8B ? 05")?;
      let found = self.image.scan(pattern);
      println!("{} matches", found.len());
      found
         .into_iter()
         .take(LINES)
         .for_each(|at| println!("   {}{}", self.place(at), self.function(at)));
      Ok(())
   }

   pub fn refs(&self, target: usize, end: Option<usize>) {
      println!("{}:", self.place(target));
      self.loads(target..end.unwrap_or(target + 1));
      let pointers = self.image.words_leading_to(target);
      println!("   {} pointers", pointers.len());
      pointers
         .into_iter()
         .take(LINES)
         .for_each(|at| println!("   {}", self.place(at)));
   }

   pub fn dis(&self, addr: usize, count: usize) {
      const LONGEST: usize = 16;
      let Some(code) = (1..=LONGEST * count)
         .rev()
         .step_by(LONGEST)
         .find_map(|len| self.image.read(addr, len))
      else {
         println!("{} is outside the file", self.place(addr));
         return;
      };
      let end = self
         .image
         .ends_of_function(addr)
         .map_or(usize::MAX, |(start, end)| {
            println!("{} to {end:#x}, {} bytes", self.place(start), end - start);
            end
         });
      let lines: Vec<(usize, String)> = if self.arm64 {
         arm64::disasm(code, addr, count)
      } else {
         x86::disasm(code, addr, count)
            .into_iter()
            .map(|line| (line.addr, self.through(line, code, addr)))
            .collect()
      };
      for (at, text) in &lines {
         if *at >= end {
            println!("   -- the function ends here --");
            break;
         }
         println!("   {}  {text}", self.place(*at));
      }
   }

   fn through(&self, line: x86::Line, code: &[u8], start: usize) -> String {
      let code = &code[line.addr - start..];
      let points_somewhere = code.starts_with(&[0xFF]);
      let call = || x86::where_call_leads(self.image, code, line.addr).map(|(_, to)| to);
      let jump = || x86::jump_target(self.image, code, line.addr);
      match points_somewhere.then(|| call().or_else(jump)).flatten() {
         Some(to) => format!("{}   -> {to:#x}", line.text),
         None => line.text,
      }
   }
}

pub fn ops(ix: &CodeMap<'_>, at: usize, count: usize) {
   let end = ix.function(at).map_or(at + 4 * count, |func| func.end);
   for step in op::decode(ix.image, ix.isa, at, end).iter().take(count) {
      println!("{:#x}  {:?}", step.at, step.op);
   }
}

fn words_at(image: &Image<'_>, at: usize) -> String {
   const SHOWN: usize = 48;
   let bytes = image.read(at, SHOWN).unwrap_or_default();
   bytes
      .iter()
      .map(|byte| char::from(*byte))
      .take_while(|c| matches!(c, ' '..='~'))
      .collect()
}

pub fn flat(ix: &CodeMap<'_>, from: usize, end: Option<usize>) -> misstep::Result<()> {
   const USUAL: usize = 0x400;
   if ix.isa != Isa::Aarch64 {
      return Err(Report::msg("flat only reads ARM code"));
   }
   let shown = from..end.unwrap_or(from + USUAL);
   let start = ix
      .image
      .function_around(from)
      .context("no function is there")?;
   let func = ix.func(start).map_err(Report::msg)?;
   let mut site = func.start;
   for step in func.plain_steps() {
      let own = (func.start..func.end).contains(&step.at);
      if own {
         site = step.at;
      }
      let text = match (step.op, step.native) {
         (_, Native::Arm64(arm64::Insn::Adrp { .. })) => continue,
         (Op::Call(target), _) => format!("call {target:#x}"),
         (Op::Addr { reg, target }, _) => {
            format!("x{reg} = {target:#x} {:?}", words_at(ix.image, target))
         },
         (_, Native::Arm64(insn)) => format!("{insn:x?}"),
         (op, _) => format!("{op:x?}"),
      };
      if shown.contains(&site) {
         println!("{site:#x} {} {text}", if own { ' ' } else { '|' });
      }
   }
   Ok(())
}

pub fn explain(ix: &CodeMap<'_>, addr: usize) -> misstep::Result<()> {
   const CALLERS: usize = 8;
   const SHORTEST: usize = 4;
   let func = ix.function(addr).context("no function is there")?;
   let sources: HashMap<usize, String> = ix
      .locations()
      .map(|place| {
         (
            place.file.slot,
            format!("source {}:{}", ix.words_behind(place.file), place.line),
         )
      })
      .collect();
   let (callers, calls) = (func.callers(), func.calls());
   println!(
      "{:#x} (+{:#x}): {} bytes, {} places call it, it calls {}",
      func.start,
      func.start - ix.image.base(),
      func.size(),
      callers.len(),
      calls.len(),
   );
   for caller in callers.iter().take(CALLERS) {
      println!("  called from {:#x}, {} bytes", caller.start, caller.size());
   }
   for target in func.loads() {
      let text = words_at(ix.image, target);
      let what = sources.get(&target).cloned().unwrap_or_else(|| {
         if text.len() >= SHORTEST {
            format!("text {text:?}")
         } else {
            if ix.image.is_made_of_code(target) {
               "code"
            } else {
               "data"
            }
            .to_owned()
         }
      });
      println!("  loads {target:#x} {what}");
   }
   for callee in calls {
      println!(
         "  goes to {callee:#x}, {} bytes",
         ix.function(callee).map_or(0, |callee| callee.size())
      );
   }
   Ok(())
}

pub fn source(ix: &CodeMap<'_>, ending: &str) {
   for func in ix.source(ending) {
      let calls: Vec<String> = func
         .calls()
         .iter()
         .map(|callee| format!("{callee:#x}"))
         .collect();
      println!(
         "{func:?}: {} bytes, {} places call it, it calls {}",
         func.size(),
         func.callers().len(),
         calls.join(" ")
      );
   }
}
