use std::{
   fs::{
      self,
      File,
   },
   io::{
      self,
      Write as _,
   },
   path::Path,
   process,
   sync::atomic::{
      AtomicU32,
      Ordering,
   },
};

static DRAFTS: AtomicU32 = AtomicU32::new(0);

pub fn replace(path: &Path, text: &str) -> io::Result<()> {
   if let Some(folder) = path.parent() {
      fs::create_dir_all(folder)?;
   }
   let draft = path.with_file_name(format!(
      ".{}-{}.tmp",
      process::id(),
      DRAFTS.fetch_add(1, Ordering::Relaxed)
   ));
   let written = File::create(&draft).and_then(|mut file| {
      file.write_all(text.as_bytes())?;
      file.sync_all()
   });
   written
      .and_then(|()| fs::rename(&draft, path))
      .inspect_err(|_| fs::remove_file(&draft).unwrap_or_default())
}
