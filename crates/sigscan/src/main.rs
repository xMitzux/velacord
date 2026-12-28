mod check;
mod look;

use std::{
   collections::HashMap,
   env,
   fs,
};

use misstep::{
   OptionExt as _,
   Report,
   ResultExt as _,
};
use phoenix_hook::image::Image;
use phoenix_sigs::{
   file::{
      BinaryFile,
      Machine,
   },
   index::{
      Index,
      Isa,
   },
   locate,
   registry::GatewayRegistry,
};

const USAGE: &str = "\
usage: sigscan <Discord's program file> [what to do]

  (nothing)               the events and their handlers
  events | commands       only the names, one per line
  check                   runs every locator, fails when one misses
  only <part of a name>   runs the locators with that name

  strings <text>          where a text is and which code loads it
  scan <byte pattern>     where a pattern like \"48 8B ? 05\" matches
  refs <addr> [end]       code and pointers that lead to an address
  dis <addr> [count]      instructions
  ops <addr> [count]      instructions as the locators see them
  flat <addr> [end]       the same with inlined calls, ARM only
  explain <addr>          callers, calls and loaded data of a function
  source <path ending>    functions compiled from a source file

Addresses are hexadecimal and may leave out the image base.";

const fn isa(image: &Image<'_>, machine: Machine) -> Isa {
   match machine {
      Machine::X86_64 => {
         Isa::X86_64 {
            win64: image.has_pdata(),
         }
      },
      Machine::Aarch64 => Isa::Aarch64,
      Machine::Arm => Isa::Thumb2,
   }
}

fn main() -> misstep::Result<()> {
   misstep::install_panic_hook();
   let mut words = env::args().skip(1);
   let path = words.next().context(USAGE)?;
   let task = words.next().unwrap_or_default();
   let words: Vec<String> = words.collect();

   let bytes = fs::read(&path).with_context(|| format!("reading {path}"))?;
   let file = BinaryFile::parse(&path, &bytes)?;
   let (image, machine) = (file.image(), file.machine());
   let index = || Index::new(image, isa(image, machine));
   let look = look::Look {
      image,
      arm64: machine == Machine::Aarch64,
   };

   let word = |at: usize| words.get(at).context(USAGE);
   let address = |at: usize| -> misstep::Result<usize> {
      let digits = word(at)?.trim_start_matches("0x");
      let addr = usize::from_str_radix(digits, 16)
         .with_context(|| format!("{digits} is not hexadecimal"))?;
      Ok(if addr < image.base() {
         image.base() + addr
      } else {
         addr
      })
   };
   let end = |at: usize| words.get(at).map(|_| address(at)).transpose();
   let count = |at: usize, usual: usize| {
      words
         .get(at)
         .map_or(Ok(usual), |count| count.parse::<usize>().context(USAGE))
   };

   match task.as_str() {
      "" => overview(image, &index())?,
      "events" => {
         GatewayRegistry::locate(image)?
            .iter()
            .for_each(|(_, entry)| println!("{}", entry.name))
      },
      "commands" => {
         let names = locate::commands::names(&index()).map_err(Report::msg)?;
         names.iter().for_each(|name| println!("{name}"));
      },
      "check" => check::everything(&index(), machine, matches!(file, BinaryFile::MachO(_)))?,
      "only" => check::named(&index(), &words.join(" ")),
      "strings" => look.strings(&words.join(" "))?,
      "scan" => look.scan(&words.join(" "))?,
      "refs" => look.refs(address(0)?, end(1)?),
      "dis" => look.dis(address(0)?, count(1, 40)?),
      "ops" => look::ops(&index(), address(0)?, count(1, 24)?),
      "flat" => look::flat(&index(), address(0)?, end(1)?)?,
      "explain" => look::explain(&index(), address(0)?)?,
      "source" => look::source(&index(), word(0)?),
      _ => return Err(Report::msg(USAGE)),
   }
   Ok(())
}

fn overview(image: &Image<'_>, index: &Index<'_>) -> misstep::Result<()> {
   let build = image.build_id.map_or_else(
      || "without a build ID".to_owned(),
      |id| format!("build {id}"),
   );
   println!("{} {build}", image.file_name());

   let registry = GatewayRegistry::locate(image)?;
   let mut names: HashMap<usize, Vec<&str>> = HashMap::new();
   for (_, entry) in registry.iter() {
      names.entry(entry.handler).or_default().push(&entry.name);
   }
   println!(
      "registry: {} events, {} handlers",
      registry.iter().count(),
      names.len()
   );
   for (_, entry) in registry.iter() {
      let others: Vec<&str> = names[&entry.handler]
         .iter()
         .copied()
         .filter(|name| *name != entry.name)
         .collect();
      let note = if others.is_empty() {
         String::new()
      } else {
         format!(" shared with {others:?}")
      };
      println!("   {:<40} {:#010x}{note}", entry.name, entry.handler);
   }

   if let Ok(http) = locate::http::http_transport(index) {
      let [alloc, dealloc] = [http.heap.alloc, http.heap.free]
         .map(|addr| addr.map_or_else(|| "none".to_owned(), |addr| format!("{addr:#010x}")));
      let (send, sends) = (http.send.func, http.send.slots.len());
      let (poll, polls) = (http.poll.func, http.poll.slots.len());
      println!(
         "http:     send={send:#010x} ({sends} slots), poll={poll:#010x} ({polls} slots), \
          alloc={alloc}, dealloc={dealloc}"
      );
   }
   Ok(())
}
