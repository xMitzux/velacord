use std::collections::BTreeMap;

use proc_macro2::{
   Literal,
   TokenStream,
};
use quote::quote;
use serde_json::{
   Value,
   json,
};
use syn::{
   Error,
   ExprArray,
   Ident,
   ImplItem,
   ItemImpl,
   Lit,
   LitBool,
   LitStr,
   Path,
   Token,
   Type,
   parse::{
      Parse,
      ParseStream,
   },
   parse_quote,
   token::Bracket,
};

use crate::exports::exports;

const TEXTS: [&str; 6] = [
   "author",
   "description",
   "min_velacord",
   "risk",
   "version",
   "warning",
];
const OLDEST_VELACORD: &str = "2026.12.29";
const SWITCHES: [&str; 3] = ["enabled", "restart", "unlisted"];

#[derive(Default)]
pub struct About {
   tags:    Option<Path>,
   options: Option<Path>,
   web:     bool,
   facts:   BTreeMap<String, Value>,
}

fn platforms(input: ParseStream<'_>) -> syn::Result<Value> {
   if !input.peek(Bracket) {
      return Ok(json!([input.parse::<LitStr>()?.value()]));
   }
   let list: ExprArray = input.parse()?;
   let names = list.elems.iter().map(|name| {
      match name {
         syn::Expr::Lit(syn::ExprLit {
            lit: Lit::Str(name),
            ..
         }) => Ok(name.value()),
         _ => Err(Error::new_spanned(name, "a platform is a text in quotes")),
      }
   });
   Ok(json!(names.collect::<syn::Result<Vec<_>>>()?))
}

impl Parse for About {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let mut about = Self::default();
      let oldest = ("min_velacord".to_owned(), json!(OLDEST_VELACORD));
      about.facts.extend([oldest]);
      while !input.is_empty() {
         let key: Ident = input.parse()?;
         let name = key.to_string();
         input.parse::<Token![:]>()?;
         let known = name.as_str();
         if known == "tags" {
            about.tags = Some(input.parse()?);
         } else if known == "options" {
            about.options = Some(input.parse()?);
         } else if known == "web" {
            about.web = input.parse::<LitBool>()?.value;
         } else if known == "platform" {
            about.facts.insert(name, platforms(input)?);
         } else if TEXTS.contains(&known) {
            let text = input.parse::<LitStr>()?.value();
            about.facts.insert(name, json!(text));
         } else if SWITCHES.contains(&known) {
            let on = input.parse::<LitBool>()?.value;
            if on || known == "enabled" {
               about.facts.insert(name.replace('_', "-"), json!(on));
            }
         } else {
            let texts = TEXTS.join(", ");
            let switches = SWITCHES.join(", ");
            return Err(Error::new(
               key.span(),
               format!("a plugin knows tags, options, web, platform, {texts}, {switches}"),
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
   fn manifest(&self) -> String {
      let facts = self.facts.iter();
      let facts = facts.map(|(name, fact)| (name.replace('_', "-"), fact.clone()));
      Value::Object(facts.collect()).to_string()
   }
}

fn own_type(body: &ItemImpl) -> syn::Result<&Ident> {
   if let Type::Path(path) = &*body.self_ty
      && let Some(ident) = path.path.get_ident()
   {
      return Ok(ident);
   }
   Err(Error::new_spanned(
      &body.self_ty,
      "Plugin belongs to a struct of this module",
   ))
}

pub fn expand(about: &About, mut body: ItemImpl) -> syn::Result<TokenStream> {
   let own = own_type(&body)?.clone();
   let written: Vec<String> = body
      .items
      .iter()
      .filter_map(|item| {
         match item {
            ImplItem::Fn(method) => Some(method.sig.ident.to_string()),
            _ => None,
         }
      })
      .collect();
   let mut chosen = exports();
   chosen.retain(|export| {
      export.interface == "plugin"
         || (export.interface == "on-options" && about.options.is_some())
         || export
            .methods
            .iter()
            .any(|method| written.iter().any(|name| name == method))
   });

   let (tags, options) = (&about.tags, &about.options);
   let tags = tags
      .as_ref()
      .map_or_else(|| quote!(u32), |tags| quote!(#tags));
   let options = options
      .as_ref()
      .map_or_else(|| quote!(()), |options| quote!(#options));
   body.trait_ = Some((parse_quote!(::velacord_sdk::Plugin), parse_quote!(for)));
   body.items.insert(0, parse_quote!(type Tag = #tags;));
   body.items.insert(1, parse_quote!(type Options = #options;));

   let mut world = "package velacord:guest;\nworld plugin {\n".to_owned();
   let mut used: Vec<&str> = Vec::new();
   for export in &chosen {
      world += &format!("export velacord:api/{}@1.0.0;\n", export.interface);
      used.extend(export.uses);
   }
   world.push('}');
   used.sort_unstable();
   used.dedup();
   let names = used.iter().map(|name| format!("velacord:api/{name}@1.0.0"));
   let modules = used
      .iter()
      .map(|name| syn::parse_str::<Ident>(name))
      .collect::<syn::Result<Vec<_>>>()?;
   let guests = chosen.iter().map(|export| {
      let module = quote::format_ident!("{}", export.interface.replace('-', "_"));
      let guest = &export.guest;
      quote!(impl exports::velacord::api::#module::Guest for Exports { #guest })
   });

   let ask_for_web = about.web.then(|| quote!(::velacord_sdk::web::needed();));
   let manifest = about.manifest();
   let length = manifest.len();
   let manifest = Literal::byte_string(manifest.as_bytes());
   let api = concat!(env!("CARGO_MANIFEST_DIR"), "/../../api");
   Ok(quote! {
      use ::velacord_sdk::Plugin as _;

      #body

      mod velacord_exports {
         use ::velacord_sdk::{
            Plugin as _,
            guest,
            raw::velacord::api,
         };

         use super::#own as Own;

         ::velacord_sdk::wit_bindgen::generate!({
            inline: #world,
            path: #api,
            world: "velacord:guest/plugin",
            runtime_path: "::velacord_sdk::wit_bindgen::rt",
            with: { #(#names: ::velacord_sdk::raw::velacord::api::#modules),* },
         });

         #[used]
         #[unsafe(link_section = "velacord:manifest")]
         static MANIFEST: [u8; #length] = *#manifest;

         fn before_start() {
            #ask_for_web
         }

         struct Exports;

         #(#guests)*

         export!(Exports);
      }
   })
}
