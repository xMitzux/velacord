pub use crate::raw::velacord::api::store::{
   delete_file,
   files,
   forget,
   keys,
   open_file,
   read,
   save_file,
   write,
};
use crate::{
   FromJson,
   ToJson,
   Trouble,
   raw::velacord::api::store,
};

#[must_use]
pub fn load<T: FromJson>(key: &str) -> Option<T> {
   T::from_packed(store::pull(key, &T::SHAPE.text()))
}

pub fn save(key: &str, value: &(impl ToJson + ?Sized)) -> Result<(), Trouble> {
   store::write(key, &value.to_json())
}
