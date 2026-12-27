use wasmtime::component::{
   Accessor,
   HasSelf,
};

use super::{
   Guest,
   bindings::velacord::plugin::native,
   calls::owner,
   session::off_thread,
};

impl native::Host for Guest {
   fn call(&mut self, library: u32, name: String, arg: Vec<u8>) -> Result<Option<Vec<u8>>, String> {
      crate::native::call(&self.plugin.name, library, &name, &arg)
   }
}

impl<T: Send> native::HostWithStore<T> for HasSelf<Guest> {
   async fn load(accessor: &Accessor<T, Self>, url: String, sha256: String) -> Result<u32, String> {
      let plugin = owner(accessor);
      let name = plugin.name.clone();
      if !crate::native::allowed(&name) {
         return Err("waiting for the user to allow native code".to_owned());
      }
      let loaded = off_thread(&plugin, move || crate::native::load(&name, &url, &sha256));
      let id = loaded.await.ok_or("no thread for the download")??;
      id.try_into()
         .map_err(|err: std::num::TryFromIntError| err.to_string())
   }
}
