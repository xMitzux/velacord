use wasmtime::{
   Store,
   component::{
      Instance,
      InstancePre,
   },
};

use crate::wasm::{
   Guest,
   bindings::exports::velacord::api as handlers,
};

macro_rules! exports {
   ($($field:ident: $interface:ident,)*) => {
      pub struct Exports {
         pub(crate) plugin: handlers::plugin::Guest,
         $(pub(crate) $field: Option<handlers::$interface::Guest>,)*
      }

      impl Exports {
         pub(super) fn load(
            store: &mut Store<Guest>,
            code: &InstancePre<Guest>,
            instance: &Instance,
         ) -> wasmtime::Result<Self> {
            Ok(Self {
               plugin: handlers::plugin::GuestIndices::new(code)?.load(&mut *store, instance)?,
               $($field: match handlers::$interface::GuestIndices::new(code) {
                  Ok(found) => Some(found.load(&mut *store, instance)?),
                  Err(_) => None,
               },)*
            })
         }
      }
   };
}

exports! {
   account: on_account,
   answer: on_answer,
   command: on_command,
   draw: on_draw,
   event: on_event,
   event_first: on_event_first,
   groups: on_groups,
   held_answer: on_held_answer,
   hints: on_hints,
   join: on_join,
   menu: on_menu,
   menu_open: on_menu_open,
   options: on_options,
   request: on_request,
   stop: on_stop,
   tap: on_tap,
   theme: on_theme,
   touch: on_touch,
   typing: on_typing,
   wire: on_wire,
}

pub(super) fn can_start(code: &InstancePre<Guest>) -> wasmtime::Result<()> {
   handlers::plugin::GuestIndices::new(code).map(drop)
}
