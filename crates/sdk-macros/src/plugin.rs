use std::collections::BTreeMap;

use proc_macro2::{
   Literal,
   Span,
   TokenStream,
};
use quote::{
   format_ident,
   quote,
};
use serde_json::to_string;
use syn::{
   Error,
   Ident,
   ImplItem,
   ItemImpl,
   LitBool,
   LitStr,
   Path,
   Token,
   Type,
   bracketed,
   parse::{
      Parse,
      ParseStream,
   },
   punctuated::Punctuated,
   token::Bracket,
};

use crate::{
   handlers::{
      Table,
      table,
   },
   json,
};

const GRANTS: [&str; 14] = [
   "gateway",
   "rewrite",
   "discord_read",
   "discord_write",
   "http",
   "messages",
   "native",
   "gateway_send",
   "audio",
   "navigation",
   "presence",
   "voice",
   "recording",
   "sharing",
];

const EVENTS: [&str; 2] = ["gateway", "rewrite"];
const REQUESTS: [&str; 2] = ["discord_read", "discord_write"];

const ERRORS: [(&[&str], &str); 16] = [
   (&[], "ui::UiError"),
   (&[], "storage::StorageError"),
   (&[], "storage::FileError"),
   (&[], "commands::CommandError"),
   (&EVENTS, "gateway::GatewayError"),
   (&REQUESTS, "discord::RequestError"),
   (
      &["gateway", "rewrite", "discord_read", "discord_write"],
      "entities::EditError",
   ),
   (&["gateway_send"], "gateway_send::SendError"),
   (&["audio"], "audio::AudioError"),
   (&["navigation"], "navigation::NavigationError"),
   (&["presence"], "presence::PresenceError"),
   (&["voice"], "voice::VoiceError"),
   (&["recording"], "recording::RecordingError"),
   (&["sharing"], "sharing::SharingError"),
   (&[], "lists::ListError"),
   (&["messages"], "composer::ComposerError"),
];

#[derive(Clone, Copy)]
enum Fact {
   Text,
   Texts,
   Choice,
   Mark,
}

const FACTS: [(&str, Fact); 9] = [
   ("description", Fact::Text),
   ("version", Fact::Text),
   ("author", Fact::Text),
   ("platform", Fact::Texts),
   ("enabled", Fact::Choice),
   ("warning", Fact::Text),
   ("unlisted", Fact::Mark),
   ("min_velacord", Fact::Text),
   ("restart", Fact::Mark),
];

#[derive(Default)]
pub struct About {
   grants:   Vec<String>,
   tags:     Option<Path>,
   settings: Option<Ident>,
   facts:    BTreeMap<usize, String>,
}

impl Fact {
   fn read(self, input: ParseStream<'_>) -> syn::Result<Option<String>> {
      let json = match self {
         Self::Text => to_string(&input.parse::<LitStr>()?.value()),
         Self::Texts if input.peek(Bracket) => {
            let inside;
            bracketed!(inside in input);
            let texts = Punctuated::<LitStr, Token![,]>::parse_terminated(&inside)?;
            to_string(&texts.iter().map(LitStr::value).collect::<Vec<_>>())
         },
         Self::Texts => to_string(&[input.parse::<LitStr>()?.value()]),
         Self::Choice => to_string(&input.parse::<LitBool>()?.value),
         Self::Mark if input.parse::<LitBool>()?.value => to_string(&true),
         Self::Mark => return Ok(None),
      };
      json.map(Some).map_err(|err| input.error(err))
   }
}

impl Parse for About {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let mut about = Self::default();
      while !input.is_empty() {
         let key: Ident = input.parse()?;
         input.parse::<Token![:]>()?;
         if key == "grants" {
            let inside;
            bracketed!(inside in input);
            for grant in Punctuated::<Ident, Token![,]>::parse_terminated(&inside)? {
               if !GRANTS.iter().any(|known| grant == known) {
                  return Err(Error::new(
                     grant.span(),
                     format!("a grant is one of {}", GRANTS.join(", ")),
                  ));
               }
               about.grants.push(grant.to_string());
            }
         } else if key == "tags" {
            about.tags = Some(input.parse()?);
         } else if key == "settings" {
            about.settings = Some(input.parse()?);
         } else if let Some(at) = FACTS.iter().position(|(name, _)| key == name) {
            if let Some(json) = FACTS[at].1.read(input)? {
               about.facts.insert(at, json);
            }
         } else {
            let facts = FACTS.map(|(name, _)| name).join(", ");
            return Err(Error::new(
               key.span(),
               format!("a plugin has grants, tags, settings, {facts}"),
            ));
         }
         if !input.is_empty() {
            input.parse::<Token![,]>()?;
         }
      }
      Ok(about)
   }
}

impl About {
   fn has(&self, grants: &[&str]) -> bool {
      self
         .grants
         .iter()
         .any(|grant| grants.contains(&grant.as_str()))
   }

   fn manifest(&self) -> String {
      let facts = self.facts.iter().map(|(at, json)| {
         let name = FACTS[*at].0.replace('_', "-");
         format!("\"{name}\":{json}")
      });
      format!("{{{}}}", facts.collect::<Vec<_>>().join(","))
   }

   fn world(&self, exports: &[String]) -> String {
      let grants = self.grants.iter().map(|grant| {
         format!(
            "include velacord:plugin/with-{}@0.1.0;",
            grant.replace('_', "-")
         )
      });
      let exports = exports
         .iter()
         .map(|name| format!("export velacord:plugin/{name}@0.1.0;"));
      let lines: Vec<String> = grants.chain(exports).collect();
      format!(
         "package velacord:guest; world plugin {{ include velacord:plugin/base@0.1.0; {} }}",
         lines.join(" ")
      )
   }

   fn errors(&self) -> syn::Result<Vec<Path>> {
      let granted = ERRORS
         .iter()
         .filter(|(grants, _)| grants.is_empty() || self.has(grants));
      granted
         .map(|(_, name)| syn::parse_str(&format!("velacord::plugin::{name}")))
         .collect()
   }

   fn allows(&self, grant: &Ident) -> bool {
      if grant == "gateway" {
         self.has(&EVENTS)
      } else if grant == "discord_read" {
         self.has(&REQUESTS)
      } else {
         self.has(&[&grant.to_string()])
      }
   }
}

fn network(about: &About) -> (Option<TokenStream>, Option<TokenStream>) {
   if !about.has(&["http"]) {
      return (None, None);
   }
   let texts = quote! {
      impl From<velacord::plugin::http::FetchError> for String {
         fn from(err: velacord::plugin::http::FetchError) -> Self {
            use velacord::plugin::http::FetchError;
            match err {
               FetchError::Network(reason) => reason,
               FetchError::BadUrl => "bad-url".to_owned(),
               FetchError::Timeout => "timeout".to_owned(),
               FetchError::TooLarge => "too-large".to_owned(),
            }
         }
      }
   };
   (
      Some(quote!(velacord::plugin::http::require_grant();)),
      Some(texts),
   )
}

fn typed_change(plugin: &Path, settings: &Ident) -> (TokenStream, TokenStream) {
   let key = format_ident!("{settings}Key");
   let default = quote!(async fn setting_changed(_key: #key, _settings: #settings) {});
   let forward = quote! {
      async fn on_change(key: String, _value: velacord::plugin::settings::Value) {
         if let Ok(key) = key.parse::<#key>() {
            <#plugin as Plugin>::setting_changed(key, #settings::load()).await;
         }
      }
   };
   (default, forward)
}

pub fn expand(about: &About, body: &ItemImpl) -> syn::Result<TokenStream> {
   let Type::Path(ty) = &*body.self_ty else {
      return Err(Error::new_spanned(
         &body.self_ty,
         "write impl Plugin for a type of yours",
      ));
   };
   let plugin = &ty.path;
   let written: Vec<&Ident> = body
      .items
      .iter()
      .filter_map(|item| {
         match item {
            ImplItem::Fn(function) => Some(&function.sig.ident),
            _ => None,
         }
      })
      .collect();
   let writes = |method: &Ident| written.contains(&method);

   let Table(handlers) = syn::parse2(table())?;
   for method in &written {
      let known = *method == "init"
         || *method == "deferred"
         || handlers
            .iter()
            .flat_map(|handler| &handler.calls)
            .any(|call| call.method == **method);
      if !known {
         return Err(Error::new(
            method.span(),
            format!("Plugin has no function {method}"),
         ));
      }
   }

   let (mut exports, mut defaults, mut guests) = (Vec::new(), Vec::new(), Vec::new());
   for handler in &handlers {
      let settings = about
         .settings
         .as_ref()
         .filter(|_| handler.module == "settings_handler");
      let Some(first) = handler
         .calls
         .iter()
         .find(|call| settings.is_some() || writes(&call.method))
      else {
         continue;
      };
      if let Some(grant) = handler.grant.as_ref().filter(|grant| !about.allows(grant)) {
         let place = written
            .iter()
            .find(|method| ***method == first.method)
            .map_or_else(Span::call_site, |method| method.span());
         return Err(Error::new(
            place,
            format!("{} needs grants: [{grant}]", first.method),
         ));
      }
      let mut forwards = Vec::new();
      for call in &handler.calls {
         let (default, forward) = match settings {
            Some(settings) if call.method == "setting_changed" => typed_change(plugin, settings),
            _ => (call.default(), call.forward(plugin)),
         };
         defaults.push(default);
         forwards.push(forward);
      }
      let module = &handler.module;
      guests.push(quote! {
         impl exports::velacord::plugin::#module::Guest for VelacordExports {
            #(#forwards)*
         }
      });
      exports.push(handler.export());
   }

   let world = about.world(&exports);
   let wit = concat!(env!("CARGO_MANIFEST_DIR"), "/../../wit");
   let manifest = about.manifest();
   let (length, manifest) = (manifest.len(), Literal::byte_string(manifest.as_bytes()));
   let tags = about
      .tags
      .as_ref()
      .map_or_else(|| quote!(u32), |tags| quote!(#tags));
   let define = about
      .settings
      .as_ref()
      .map(|settings| quote!(#settings::define();));
   let errors = about.errors()?;
   let (ask_for_network, network_error) = network(about);
   let endpoints = about.has(&REQUESTS).then(|| {
      quote! {
         impl From<::velacord_sdk::Api> for velacord::plugin::discord::Endpoint {
            fn from(api: ::velacord_sdk::Api) -> Self {
               Self::Named(api.name().to_owned())
            }
         }
      }
   });
   let json = json::traits();

   Ok(quote! {
      ::velacord_sdk::wit_bindgen::generate!({
         world: "velacord:guest/plugin",
         inline: #world,
         path: #wit,
         runtime_path: "::velacord_sdk::wit_bindgen::rt",
         generate_all,
      });

      #[cfg(target_arch = "wasm32")]
      #[global_allocator]
      static VELACORD_MEMORY: ::velacord_sdk::talc::wasm::WasmDynamicTalc =
         ::velacord_sdk::talc::wasm::new_wasm_dynamic_allocator();

      #[used]
      #[unsafe(link_section = "velacord:manifest")]
      static VELACORD_MANIFEST: [u8; #length] = *#manifest;

      #(
         impl From<#errors> for String {
            fn from(err: #errors) -> Self {
               err.name().to_owned()
            }
         }
      )*
      #network_error
      #json
      #endpoints

      impl Default for velacord::plugin::commands::CommandOption {
         fn default() -> Self {
            Self {
               kind: velacord::plugin::commands::OptionKind::Text,
               name: String::new(),
               description: String::new(),
               required: false,
               autocomplete: false,
               choices: Vec::new(),
               channel_types: Vec::new(),
               min_value: None,
               max_value: None,
               min_length: None,
               max_length: None,
            }
         }
      }

      type Tag = #tags;

      trait Plugin {
         async fn init() -> Result<(), String> {
            Ok(())
         }

         async fn deferred(_tag: Tag, _id: u64) {}

         #(#defaults)*
      }

      struct VelacordExports;

      impl exports::velacord::plugin::lifecycle::Guest for VelacordExports {
         async fn init() -> Result<(), String> {
            #[allow(unexpected_cfgs)]
            {
               #[cfg(velacord_dev)]
               ::std::panic::set_hook(Box::new(|panic| {
                  velacord::plugin::log::write(velacord::plugin::log::Level::Error, &panic.to_string());
               }));
            }
            #ask_for_network
            #define
            <#plugin as Plugin>::init().await
         }

         async fn deferred(tag: u32, id: u64) {
            if let Ok(tag) = Tag::try_from(tag) {
               <#plugin as Plugin>::deferred(tag, id).await;
            }
         }
      }

      #(#guests)*

      export!(VelacordExports);

      #body
   })
}
