use std::{
   collections::BTreeMap,
   fs,
   io::ErrorKind,
   path::Path,
};

use base64::{
   Engine as _,
   prelude::BASE64_STANDARD,
};
use misstep::ResultExt as _;
use phoenix_runtime::Plugin;
use phoenix_sigs::{
   PLUGIN_KIND,
   WASM_ENDING,
};

pub fn plugins() -> Vec<Plugin> {
   let Some(library) = crate::attach::library() else {
      return Vec::new();
   };
   match read(&library.with_file_name(PLUGIN_KIND)) {
      Ok(plugins) => plugins,
      Err(err) => {
         log::error!("trouble with the plugin bundle: {err}");
         Vec::new()
      },
   }
}

fn read(file: &Path) -> misstep::Result<Vec<Plugin>> {
   let packed = match fs::read(file) {
      Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
      packed => packed?,
   };
   let mut plugins = Vec::new();
   for (file, content) in serde_json::from_slice::<BTreeMap<String, String>>(&packed)? {
      let Some(name) = file.strip_suffix(WASM_ENDING) else {
         log::warn!("plugin bundle: {file} is not a plugin");
         continue;
      };
      let code = BASE64_STANDARD.decode(content).context(name.to_owned())?;
      plugins.push(Plugin {
         name: name.to_owned(),
         code,
      });
   }
   Ok(plugins)
}
