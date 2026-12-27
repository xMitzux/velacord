use wasmtime::{
   Store,
   component::{
      Instance,
      InstancePre,
   },
};

use crate::wasm::{
   Guest,
   bindings::exports::velacord::plugin as handlers,
};

macro_rules! exports {
   ($($field:ident: $interface:ident,)*) => {
      pub struct Exports {
         pub(crate) lifecycle: handlers::lifecycle::Guest,
         $(pub(crate) $field: Option<handlers::$interface::Guest>,)*
      }

      impl Exports {
         pub(super) fn load(
            store: &mut Store<Guest>,
            code: &InstancePre<Guest>,
            instance: &Instance,
         ) -> wasmtime::Result<Self> {
            Ok(Self {
               lifecycle: handlers::lifecycle::GuestIndices::new(code)?.load(&mut *store, instance)?,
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
   account: account_handler,
   arguments: arguments_handler,
   commands: commands_handler,
   composer: composer_handler,
   discord: discord_handler,
   discord_write: discord_write_handler,
   dm_list: dm_list_handler,
   emoji: emoji_handler,
   gateway: gateway_handler,
   gateway_send: gateway_send_handler,
   gif: gif_handler,
   invocations: invocations_handler,
   menu: menu_handler,
   messages: messages_handler,
   option_hints: option_suggestions_handler,
   rewrite: rewrite_handler,
   settings: settings_handler,
   sticker: sticker_handler,
   stopping: stopping_handler,
   suggestions: suggestions_handler,
   ui: ui_handler,
   voice: voice_join_handler,
}

pub(super) fn can_start(code: &InstancePre<Guest>) -> wasmtime::Result<()> {
   handlers::lifecycle::GuestIndices::new(code).map(drop)
}
