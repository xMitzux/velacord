use std::{
   collections::BTreeMap,
   env,
   fs,
   io::{
      self,
      Read as _,
   },
   mem,
   num::NonZero,
   path::{
      Path,
      PathBuf,
   },
   process::{
      Command,
      ExitCode,
      Output,
   },
   sync::{
      Mutex,
      MutexGuard,
      PoisonError,
   },
   thread,
};

use misstep::{
   Result,
   ResultExt as _,
   bail,
   report,
};
use phoenix_runtime::PluginStatus;
use plugin_harness::{
   Host,
   Live,
   Report,
   Session,
   Setup,
   Shell,
   book,
};

const USAGE: &str = "usage:
   plugin-harness <stand_in library> <events> <plugins folder> <host> [plugin]
   plugin-harness contract <command>
   plugin-harness probe <host:port> [canary <canary.wasm> | buttons]
   plugin-harness serve <host:port>
   plugin-harness live <host:port> <data folder> <fake host:port> <client> <canary.wasm>
   plugin-harness sign-in <data folder>";

fn main() -> Result<ExitCode> {
   misstep::install_panic_hook();
   let args = env::args().skip(1).collect::<Vec<String>>();
   let args = args.iter().map(String::as_str).collect::<Vec<&str>>();
   match args[..] {
      ["contract", command] => contract(command),
      ["probe", address] => probe(address, plugin_harness::health),
      ["probe", address, "buttons"] => probe(address, plugin_harness::buttons),
      ["probe", address, "canary", wasm] => {
         let wasm = read(wasm)?;
         probe(address, |shell| plugin_harness::canary(shell, &wasm))
      },
      ["serve", address] => {
         plugin_harness::serve(address).with_context(|| address.to_owned())?;
         Ok(ExitCode::SUCCESS)
      },
      ["live", address, data, server, program, canary] => {
         let seed = seed()?;
         println!("seed  {seed}");
         let live = Live {
            address,
            data: Path::new(data),
            server,
            program,
            canary: &read(canary)?,
            seed,
         };
         Ok(tell(&live.run()?))
      },
      ["sign-in", data] => {
         plugin_harness::log_on(Path::new(data)).with_context(|| data.to_owned())?;
         Ok(ExitCode::SUCCESS)
      },
      [stand_in, events, plugins, host] => run_all(&setup(stand_in, events, plugins, host)?),
      [stand_in, events, plugins, host, plugin] => {
         run_one(&setup(stand_in, events, plugins, host)?, plugin)
      },
      _ => bail!("{USAGE}"),
   }
}

fn read(file: &str) -> Result<Vec<u8>> {
   Ok(fs::read(file).with_context(|| file.to_owned())?)
}

fn seed() -> Result<u64> {
   let Ok(seed) = env::var("VELACORD_LIVE_SEED") else {
      return Ok(1);
   };
   Ok(seed
      .parse::<u64>()
      .context("VELACORD_LIVE_SEED has to be a number")?)
}

fn setup(stand_in: &str, events: &str, plugins: &str, host: &str) -> Result<Setup> {
   Ok(Setup {
      host:     host
         .parse::<Host>()
         .map_err(|err| report!("{err}\n{USAGE}"))?,
      stand_in: PathBuf::from(stand_in),
      events:   PathBuf::from(events),
      plugins:  PathBuf::from(plugins),
   })
}

const fn code(good: bool) -> ExitCode {
   if good {
      ExitCode::SUCCESS
   } else {
      ExitCode::FAILURE
   }
}

fn contract(command: &str) -> Result<ExitCode> {
   let mut reply = String::new();
   io::stdin().read_to_string(&mut reply)?;
   let checked = plugin_harness::check(command, &reply);
   match &checked {
      Ok(more) => {
         for field in more {
            println!("{command} also sends {field}");
         }
      },
      Err(wrong) => println!("{command} changed: {wrong}"),
   }
   Ok(code(checked.is_ok()))
}

fn probe(address: &str, check: impl FnOnce(Shell<'_>) -> Result<Report>) -> Result<ExitCode> {
   let token = env::var("VELACORD_DEBUG_TOKEN").context("nobody set VELACORD_DEBUG_TOKEN")?;
   let shell = Shell {
      address,
      token: token.trim(),
   };
   Ok(tell(&check(shell)?))
}

fn tell(Report { failures, notes }: &Report) -> ExitCode {
   let notes = notes.iter().map(|note| ("note", note));
   let lines = notes.chain(failures.iter().map(|failure| ("FAIL", failure)));
   lines.for_each(|(kind, line)| println!("{kind}  {line}"));
   println!("{} failed", failures.len());
   code(failures.is_empty())
}

fn plugins_in(folder: &Path) -> Result<Vec<String>> {
   let mut names = Vec::new();
   for file in fs::read_dir(folder).with_context(|| folder.display().to_string())? {
      let file = file?.path();
      if file.extension().is_some_and(|kind| kind == "wasm")
         && let Some(name) = file.file_stem().and_then(|name| name.to_str())
      {
         names.push(name.to_owned());
      }
   }
   names.sort_unstable();
   Ok(names)
}

fn locked<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
   shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run_all(setup: &Setup) -> Result<ExitCode> {
   let names = plugins_in(&setup.plugins)?;
   let this = env::current_exe()?;
   let waiting = Mutex::new(names.iter());
   let ran = Mutex::new(BTreeMap::new());
   let work = || {
      loop {
         let next = locked(&waiting).next();
         let Some(name) = next else {
            break;
         };
         let run = Command::new(&this)
            .args([&setup.stand_in, &setup.events, &setup.plugins])
            .args([setup.host.os(), name])
            .output();
         locked(&ran).insert(name, run);
      }
   };
   thread::scope(|scope| {
      for _ in 0..thread::available_parallelism().map_or(1, NonZero::get) {
         scope.spawn(work);
      }
   });

   let (mut on, mut unsupported, mut failed) = (0, 0, 0);
   for (name, run) in mem::take(&mut *locked(&ran)) {
      let run = run.with_context(|| name.to_owned())?;
      match ending(&run).as_deref() {
         Some("on") => on += 1,
         Some("unsupported") => unsupported += 1,
         _ => {
            failed += 1;
            println!("{name} as {}:", setup.host);
            let said = [run.stdout, run.stderr].concat();
            for line in String::from_utf8_lossy(&said).lines() {
               println!("   {line}");
            }
         },
      }
   }
   println!(
      "{}: {on} run, {unsupported} can't run here, {failed} broke",
      setup.host
   );
   Ok(code(failed == 0))
}

fn ending(run: &Output) -> Option<String> {
   let said = String::from_utf8_lossy(&run.stdout);
   let last = said.lines().last().filter(|_| run.status.success());
   last.map(str::to_owned)
}

fn run_one(setup: &Setup, plugin: &str) -> Result<ExitCode> {
   let session = Session::start(setup, plugin)?;
   let ending = on_off_on(&session)?;
   for line in &book().lines {
      println!("{line}");
   }
   match &ending {
      Ok(ending) => println!("{ending}"),
      Err(reason) => println!("failed: {reason}"),
   }
   Ok(code(ending.is_ok()))
}

fn calls() -> Vec<&'static str> {
   book().lines.iter().map(|line| line.call).collect()
}

type Ending = std::result::Result<&'static str, String>;

fn on_off_on(session: &Session) -> Result<Ending> {
   Ok(match session.state()? {
      PluginStatus::On => return off_and_on(session),
      PluginStatus::Unsupported { .. } => Ok("unsupported"),
      PluginStatus::Off => Err("it didn't come on".to_owned()),
      PluginStatus::Failed(reason) => Err(reason),
   })
}

fn off_and_on(session: &Session) -> Result<Ending> {
   let first = calls();
   session.turn(false)?;
   let kept = format!("{:?}", book().names_held());
   if kept != "[]" {
      return Ok(Err(format!("after turning off it kept {kept}")));
   }
   let before = calls().len();

   session.turn(true)?;
   let state = session.state()?;
   let again = calls().split_off(before);
   Ok(match state {
      PluginStatus::Failed(reason) => Err(format!("the second start says {reason}")),
      _ if again == first => Ok("on"),
      _ => {
         Err(format!(
            "the second start called {again:?}, the first one {first:?}"
         ))
      },
   })
}
