use std::sync::{
   Mutex,
   Weak,
};

use wasmtime::component::Resource;

use crate::{
   UiRefusal,
   wasm::{
      Guest,
      bindings::{
         exports::velacord::plugin::composer_handler::{
            KeyVerdict,
            PasteVerdict,
         },
         velacord::plugin::composer::{
            ComposerError,
            Host,
            HostKeyHook,
            HostPasteHook,
            Keystroke,
         },
      },
      imports::{
         next_id,
         place_here,
      },
      lock,
      session::Session,
   },
};

pub const MOST_PASTE_BYTES: usize = 1 << 20;

#[derive(Clone)]
struct Hook {
   id:      u64,
   session: Weak<Session>,
   tag:     u32,
}

static KEYS: Mutex<Vec<Hook>> = Mutex::new(Vec::new());
static PASTES: Mutex<Vec<Hook>> = Mutex::new(Vec::new());

pub struct KeyHook(u64);

pub struct PasteHook(u64);

impl Drop for KeyHook {
   fn drop(&mut self) {
      remove(&KEYS, self.0, |platform, on| platform.composer_keys(on));
   }
}

impl Drop for PasteHook {
   fn drop(&mut self) {
      remove(&PASTES, self.0, |platform, on| platform.composer_pastes(on));
   }
}

type Switch = fn(&dyn crate::Platform, bool) -> Result<(), UiRefusal>;

fn remove(hooks: &Mutex<Vec<Hook>>, id: u64, switch: Switch) {
   let mut hooks = lock(hooks);
   let before = hooks.len();
   hooks.retain(|hook| hook.id != id);
   if before > 0
      && hooks.is_empty()
      && let Some(platform) = crate::platform()
   {
      let _ = switch(platform, false);
   }
}

const fn composer_error(refused: UiRefusal) -> ComposerError {
   match refused {
      UiRefusal::NotOnThisPlatform => ComposerError::NotOnThisPlatform,
      UiRefusal::NotFoundInThisBuild => ComposerError::NotInThisBuild,
      UiRefusal::Failed => ComposerError::Failed,
   }
}

impl Guest {
   fn add_hook(
      &self,
      hooks: &Mutex<Vec<Hook>>,
      tag: u32,
      switch: Switch,
   ) -> Result<u64, ComposerError> {
      let platform = crate::platform().ok_or(ComposerError::NotOnThisPlatform)?;
      let mut hooks = lock(hooks);
      if hooks.is_empty() {
         switch(platform, true).map_err(composer_error)?;
      }
      let id = next_id();
      hooks.push(Hook {
         id,
         session: self.session.clone(),
         tag,
      });
      Ok(id)
   }
}

impl Host for Guest {
   fn hook_keys(&mut self, tag: u32) -> Result<Resource<KeyHook>, ComposerError> {
      let id = self.add_hook(&KEYS, tag, |platform, on| platform.composer_keys(on))?;
      self
         .table
         .push(KeyHook(id))
         .map_err(|_| ComposerError::Failed)
   }

   fn hook_paste(&mut self, tag: u32) -> Result<Resource<PasteHook>, ComposerError> {
      let id = self.add_hook(&PASTES, tag, |platform, on| platform.composer_pastes(on))?;
      self
         .table
         .push(PasteHook(id))
         .map_err(|_| ComposerError::Failed)
   }

   fn insert(&mut self, text: String) -> Result<(), ComposerError> {
      if text.len() > MOST_PASTE_BYTES {
         return Err(ComposerError::Failed);
      }
      crate::platform()
         .ok_or(ComposerError::NotOnThisPlatform)?
         .insert_composer(&text)
         .map_err(composer_error)
   }
}

impl HostKeyHook for Guest {
   fn drop(&mut self, hook: Resource<KeyHook>) -> wasmtime::Result<()> {
      self.table.delete(hook)?;
      Ok(())
   }
}

impl HostPasteHook for Guest {
   fn drop(&mut self, hook: Resource<PasteHook>) -> wasmtime::Result<()> {
      self.table.delete(hook)?;
      Ok(())
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
   pub key:   String,
   pub text:  Option<String>,
   pub ctrl:  bool,
   pub shift: bool,
   pub alt:   bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Paste {
   Keep,
   Drop,
   Replace(String),
}

#[must_use]
pub fn keys_hooked() -> bool {
   !lock(&KEYS).is_empty()
}

#[must_use]
pub fn pastes_hooked() -> bool {
   !lock(&PASTES).is_empty()
}

#[must_use]
pub fn key(pressed: &Key) -> bool {
   let hooks = lock(&KEYS).clone();
   if hooks.is_empty() {
      return true;
   }
   let place = place_here();
   for hook in hooks {
      let Some(session) = hook.session.upgrade() else {
         continue;
      };
      let stroke = Keystroke {
         key:   pressed.key.clone(),
         text:  pressed.text.clone(),
         ctrl:  pressed.ctrl,
         shift: pressed.shift,
         alt:   pressed.alt,
      };
      let keep = session
         .blocking(async |accessor, exports| {
            let Some(handler) = exports.composer.as_ref() else {
               return Ok(true);
            };
            let verdict = handler
               .call_on_key(accessor, hook.tag, stroke, place)
               .await?;
            Ok(verdict == KeyVerdict::Keep)
         })
         .unwrap_or(true);
      if !keep {
         return false;
      }
   }
   true
}

#[must_use]
pub fn paste(text: &str) -> Paste {
   let hooks = lock(&PASTES).clone();
   if hooks.is_empty() || text.len() > MOST_PASTE_BYTES {
      return Paste::Keep;
   }
   let place = place_here();
   let mut current = text.to_owned();
   let mut changed = false;
   for hook in hooks {
      let Some(session) = hook.session.upgrade() else {
         continue;
      };
      let offered = current.clone();
      let verdict = session
         .blocking(async |accessor, exports| {
            let Some(handler) = exports.composer.as_ref() else {
               return Ok(PasteVerdict::Keep);
            };
            handler
               .call_on_paste(accessor, hook.tag, offered, place)
               .await
         })
         .unwrap_or(PasteVerdict::Keep);
      match verdict {
         PasteVerdict::Keep => {},
         PasteVerdict::Drop => return Paste::Drop,
         PasteVerdict::Replace(text) if text.len() <= MOST_PASTE_BYTES => {
            changed = true;
            current = text;
         },
         PasteVerdict::Replace(_) => {},
      }
   }
   if changed {
      Paste::Replace(current)
   } else {
      Paste::Keep
   }
}
