mod handlers;
mod json;
mod names;
mod options;
mod plugin;
mod settings;

use proc_macro::TokenStream;
use syn::{
   DeriveInput,
   parse_macro_input,
};

fn finish(result: syn::Result<proc_macro2::TokenStream>) -> TokenStream {
   result.unwrap_or_else(syn::Error::into_compile_error).into()
}

#[proc_macro_attribute]
pub fn plugin(attr: TokenStream, item: TokenStream) -> TokenStream {
   let about = parse_macro_input!(attr as plugin::About);
   let body = parse_macro_input!(item as syn::ItemImpl);
   finish(plugin::expand(&about, &body))
}

#[proc_macro_derive(Tag)]
pub fn tag(input: TokenStream) -> TokenStream {
   finish(names::tag(&parse_macro_input!(input as DeriveInput)))
}

#[proc_macro_derive(Named, attributes(named))]
pub fn named(input: TokenStream) -> TokenStream {
   finish(names::named(&parse_macro_input!(input as DeriveInput)))
}

#[proc_macro_derive(Settings, attributes(setting))]
pub fn settings(input: TokenStream) -> TokenStream {
   finish(settings::settings(&parse_macro_input!(
      input as DeriveInput
   )))
}

#[proc_macro_derive(Choice, attributes(choice))]
pub fn choice(input: TokenStream) -> TokenStream {
   finish(settings::choice(&parse_macro_input!(input as DeriveInput)))
}

#[proc_macro_derive(FromJson, attributes(json))]
pub fn from_json(input: TokenStream) -> TokenStream {
   finish(json::from_json(&parse_macro_input!(input as DeriveInput)))
}

#[proc_macro_derive(ToJson, attributes(json))]
pub fn to_json(input: TokenStream) -> TokenStream {
   finish(json::to_json(&parse_macro_input!(input as DeriveInput)))
}
