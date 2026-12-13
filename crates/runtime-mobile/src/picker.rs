use std::time::Duration;

use phoenix_wire::Value;

use crate::host::{
   self,
   Event,
   Field,
   Method,
};

const PICK_TIMEOUT: Duration = Duration::from_mins(10);
const READ_TIMEOUT: Duration = Duration::from_secs(30);

pub type Picked = Result<Option<(String, Vec<u8>)>, String>;

#[cfg(target_os = "android")]
pub fn toast(text: &str) -> Result<(), String> {
   host::send(
      Method::SystemOverlayToast,
      &[(Field::Text, Value::Str(text.to_owned()))],
      Vec::new(),
   )
   .map_err(|err| err.to_string())
}

#[cfg(target_os = "ios")]
#[expect(
   clippy::unnecessary_wraps,
   reason = "the same signature as Android's, which can fail"
)]
pub fn toast(text: &str) -> Result<(), String> {
   crate::patches::banners::show_banner(
      text.to_owned(),
      None,
      None,
      None,
      TOAST_MS,
      crate::patches::banners::BannerAction::None,
   );
   Ok(())
}

#[cfg(target_os = "ios")]
const TOAST_MS: u64 = 2500;

pub fn copy(text: &str) -> Result<(), String> {
   host::send(Method::ClipboardSetString, &[], text.as_bytes().to_vec())
      .map_err(|err| err.to_string())
}

pub fn pick(then: fn(Picked)) {
   std::thread::spawn(move || then(pick_file()));
}

pub fn pick_file() -> Picked {
   let failed = |err: host::CallError| err.to_string();
   let picked = host::ask(
      Method::MediaPickerPick,
      &[
         (Field::Kind, Value::Str("files".to_owned())),
         (Field::Max, Value::I32(1)),
      ],
      Event::Picked,
      PICK_TIMEOUT,
   )
   .map_err(failed)?;
   if let Some(error) = host::field(&picked.args, Field::Error).and_then(Value::as_str) {
      return Err(error.to_owned());
   }
   let Some(Value::Arr(files)) = host::field(&picked.args, Field::Files) else {
      return Ok(None);
   };
   let Some(file) = files.first() else {
      return Ok(None);
   };
   let handle = host::field(file, Field::Handle)
      .and_then(Value::as_str)
      .ok_or("the picked file has no handle")?
      .to_owned();
   let name = host::field(file, Field::Name)
      .and_then(Value::as_str)
      .unwrap_or_default()
      .to_owned();

   let read = host::ask(
      Method::MediaPickerRead,
      &[(Field::Handle, Value::Str(handle.clone()))],
      Event::Read,
      READ_TIMEOUT,
   );
   let _ = host::send(
      Method::MediaPickerRelease,
      &[(Field::Handles, Value::Arr(vec![Value::Str(handle)]))],
      Vec::new(),
   );
   let read = read.map_err(failed)?;
   if let Some(error) = host::field(&read.args, Field::Error).and_then(Value::as_str) {
      return Err(error.to_owned());
   }
   Ok(Some((name, read.body)))
}

pub fn open(url: &str) -> Result<(), String> {
   host::send(
      Method::LinkingOpenUrl,
      &[(Field::Url, Value::Str(url.to_owned()))],
      Vec::new(),
   )
   .map_err(|err| err.to_string())
}
