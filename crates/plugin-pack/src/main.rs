mod pack;
mod wit_check;

use std::{
   env,
   path::{
      Path,
      PathBuf,
   },
};

use misstep::{
   OptionExt as _,
   Report,
};

const USAGE: &str = "\
usage: plugin-pack [--dev] <plugin folder>... --out <folder>
       plugin-pack wit-check <released wit folder> <wit folder>";

fn main() -> misstep::Result<()> {
   misstep::install_panic_hook();
   let words: Vec<String> = env::args().skip(1).collect();
   if let Some(("wit-check", folders)) = words
      .split_first()
      .map(|(first, rest)| (first.as_str(), rest))
   {
      let [released, current] = folders else {
         return Err(Report::msg(USAGE));
      };
      return wit_check::run(Path::new(released), Path::new(current));
   }

   let (mut dev, mut out, mut plugins) = (false, None, Vec::new());
   let mut words = words.into_iter();
   while let Some(word) = words.next() {
      match word.as_str() {
         "--dev" => dev = true,
         "--out" => out = Some(words.next().map(PathBuf::from).context(USAGE)?),
         _ => plugins.push(PathBuf::from(word)),
      }
   }
   let out = out.context(USAGE)?;
   let packer = pack::Packer::new(&plugins, out, dev)?;
   packer.build()?;
   for plugin in packer.wrap()? {
      println!("{}", serde_json::to_string(&plugin)?);
   }
   Ok(())
}
