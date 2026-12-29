mod attributes;
mod exports;
mod json;
mod names;
mod offers;
mod plugin;

use proc_macro::TokenStream;
use proc_macro2::TokenStream as Tokens;
use syn::{
   DeriveInput,
   Error,
   ItemImpl,
   parse_macro_input,
};

fn written(made: syn::Result<Tokens>) -> TokenStream {
   made.unwrap_or_else(Error::into_compile_error).into()
}

macro_rules! derives {
   ($($name:ident $(($attribute:ident))? $function:ident = $make:path;)*) => {
      $(#[proc_macro_derive($name $(, attributes($attribute))?)]
      pub fn $function(input: TokenStream) -> TokenStream {
         written($make(&parse_macro_input!(input as DeriveInput)))
      })*
   };
}

derives! {
   FromJson(json) from_json = json::read;
   Named(named) named = names::named;
   Offers(offer) offers = offers::offers;
   Options(option) options = offers::options;
   Tag tag = names::tag;
   ToJson(json) to_json = json::write;
}

#[proc_macro_attribute]
pub fn plugin(about: TokenStream, body: TokenStream) -> TokenStream {
   let about = parse_macro_input!(about as plugin::About);
   written(plugin::expand(&about, parse_macro_input!(body as ItemImpl)))
}
