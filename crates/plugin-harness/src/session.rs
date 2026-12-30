use std::{
   env,
   fs,
   path::PathBuf,
   process,
   time::Duration,
};

use misstep::{
   OptionExt as _,
   Result,
   ResultExt as _,
   ensure,
   report,
};
use phoenix_runtime::{
   Plugin,
   PluginStatus,
   wasm::session::settle,
};

use crate::{
   client::{
      Client,
      book,
   },
   host::Host,
   stand_in::StandIn,
   world::ME,
};

const PATIENCE: Duration = Duration::from_secs(10);

pub struct Setup {
   pub host:     Host,
   pub stand_in: PathBuf,
   pub events:   PathBuf,
   pub plugins:  PathBuf,
}

impl Setup {
   pub fn from_env() -> Result<Vec<Self>> {
      let folder = |name: &str, what: &str| {
         let set = env::var_os(name).map(PathBuf::from);
         set.with_context(|| format!("{name} is empty, but it has to say {what}"))
      };
      let stand_in = folder(
         "VELACORD_STAND_IN",
         "a release build of the stand_in library",
      )?;
      let plugins = folder("VELACORD_PLUGINS", "where the built .wasm plugins are")?;
      let events = folder(
         "VELACORD_EVENTS",
         "where the <host>.events files are, each written by `sigscan <Discord binary> events`",
      )?;

      let setups = Host::ALL.map(|host| {
         Self {
            host,
            stand_in: stand_in.clone(),
            events: events.join(format!("{host}.events")),
            plugins: plugins.clone(),
         }
      });
      let setups = setups.into_iter().filter(|setup| setup.events.is_file());
      let setups = setups.collect::<Vec<Self>>();
      ensure!(
         !setups.is_empty(),
         "{} holds no <host>.events",
         events.display()
      );
      Ok(setups)
   }
}

#[must_use]
pub fn home() -> PathBuf {
   env::temp_dir().join(format!("velacord-harness-{}", process::id()))
}

pub struct Session {
   plugin:   String,
   events:   Vec<String>,
   stand_in: StandIn,
}

impl Session {
   pub fn start(setup: &Setup, plugin: &str) -> Result<Self> {
      let events = fs::read(&setup.events).with_context(|| setup.events.display().to_string())?;
      let events = String::from_utf8_lossy(&events).into_owned();
      let (stand_in, registry) = StandIn::load(&setup.stand_in, &events)
         .with_context(|| setup.stand_in.display().to_string())?;
      let code = setup.plugins.join(format!("{plugin}.wasm"));
      let code = fs::read(&code).with_context(|| code.display().to_string())?;

      let store = home().join("store").join(ME.to_string());
      fs::create_dir_all(&store).with_context(|| store.display().to_string())?;
      fs::write(store.join("cache.sqlite"), []).with_context(|| store.display().to_string())?;

      let commands = setup.events.with_extension("commands");
      let commands = commands
         .is_file()
         .then(|| fs::read_to_string(&commands))
         .transpose()?;
      let acting = book().act_as(setup.host, commands.as_deref());
      acting.map_err(|err| report!("{err}"))?;

      let image = phoenix_runtime::target()?;
      phoenix_runtime::hook_found(&image, registry)?;
      let bundled = vec![Plugin {
         name: plugin.to_owned(),
         code,
      }];
      phoenix_runtime::start_with_hooks(image, home().join("velacord"), &Client, bundled)?;

      let session = Self {
         plugin: plugin.to_owned(),
         events: events.lines().map(str::to_owned).collect(),
         stand_in,
      };
      session.wait()?;
      session.turn(true)?;
      Ok(session)
   }

   #[must_use]
   pub fn plugin(&self) -> &str {
      &self.plugin
   }

   pub fn wait(&self) -> Result<()> {
      ensure!(
         settle(PATIENCE),
         "{} still ran after {PATIENCE:?}",
         self.plugin
      );
      Ok(())
   }

   pub fn turn(&self, on: bool) -> Result<()> {
      phoenix_runtime::set_enabled(&self.plugin, on);
      self.wait()
   }

   pub fn state(&self) -> Result<PluginStatus> {
      let plugins = phoenix_runtime::plugins();
      let this = plugins
         .into_iter()
         .find(|plugin| plugin.name == self.plugin);
      let this = this.with_context(|| format!("the runtime does not list {}", self.plugin))?;
      Ok(this.state)
   }

   #[must_use]
   pub fn has_event(&self, name: &str) -> bool {
      self.events.iter().any(|event| event == name)
   }

   pub fn receive(&self, frame: &str) -> Result<bool> {
      let accepted = self.stand_in.receive(frame);
      self.wait()?;
      Ok(accepted)
   }

   #[must_use]
   pub fn taken(&self) -> Option<String> {
      self.stand_in.take()
   }
}

impl Drop for Session {
   fn drop(&mut self) {
      if let Err(err) = fs::remove_dir_all(home()) {
         eprintln!("{} stays: {err}", home().display());
      }
   }
}
