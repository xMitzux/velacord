use proc_macro2::TokenStream;
use quote::{
   format_ident,
   quote,
};
use syn::{
   Error,
   Ident,
   LitFloat,
   LitStr,
   Path,
   Token,
   braced,
   ext::IdentExt as _,
   parenthesized,
   parse::{
      Parse,
      ParseStream,
   },
   punctuated::Punctuated,
   token::Paren,
};

use crate::names::{
   apart,
   pascal,
   with_names,
};

const WORDS: &str =
   "button, switch, number, line, lines, secret, people, channels, servers, anything, one_of";

struct Offer {
   ident: Ident,
   value: String,
   label: LitStr,
   usual: bool,
}

enum Control {
   Button,
   Number(TokenStream),
   Pick {
      ty:    Path,
      usual: TokenStream,
   },
   Switch {
      on:   bool,
      held: Option<(Ident, TokenStream)>,
   },
   Text {
      way:   Ident,
      usual: LitStr,
      ids:   Option<Ident>,
   },
}

struct Entry {
   ident:   Ident,
   key:     String,
   control: Control,
   title:   LitStr,
   about:   Option<LitStr>,
}

struct Offers {
   ident: Ident,
   list:  Vec<Offer>,
}

pub struct List {
   entries: Vec<Entry>,
   offers:  Vec<Offers>,
}

fn name_as_given(input: ParseStream<'_>, usual: impl FnOnce() -> String) -> syn::Result<String> {
   if !input.peek(Token![as]) {
      return Ok(usual());
   }
   input.parse::<Token![as]>()?;
   Ok(input.parse::<LitStr>()?.value())
}

impl Parse for Offer {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let usual = input.parse::<Option<Token![*]>>()?.is_some();
      let ident = input.call(Ident::parse_any)?;
      let value = name_as_given(input, || apart(&ident.to_string(), '-').to_lowercase())?;
      Ok(Self {
         ident,
         value,
         label: input.parse()?,
         usual,
      })
   }
}

fn between<T>(
   input: ParseStream<'_>,
   read: impl FnOnce(ParseStream<'_>) -> syn::Result<T>,
) -> syn::Result<Option<T>> {
   if !input.peek(Paren) {
      return Ok(None);
   }
   let inside;
   parenthesized!(inside in input);
   let found = read(&inside)?;
   match inside.is_empty() {
      true => Ok(Some(found)),
      false => Err(inside.error("this is too much here")),
   }
}

fn switch(input: ParseStream<'_>) -> syn::Result<Control> {
   let word: Ident = input.parse()?;
   let on = match word.to_string().as_str() {
      "on" => true,
      "off" => false,
      _ => return Err(Error::new(word.span(), "a switch is on or off")),
   };
   if input.is_empty() {
      return Ok(Control::Switch { on, held: None });
   }
   input.parse::<Token![,]>()?;
   let what: Ident = input.parse()?;
   let held = match what.to_string().as_str() {
      "tweak" => {
         let tweak: Ident = input.parse()?;
         quote!(::velacord_sdk::tweaks::Tweak::#tweak)
      },
      "hide" => {
         let id: LitStr = input.parse()?;
         quote!(#id)
      },
      _ => return Err(Error::new(what.span(), "a switch can tweak or hide")),
   };
   Ok(Control::Switch {
      on,
      held: Some((what, held)),
   })
}

fn one_of(input: ParseStream<'_>, offers: &mut Vec<Offers>) -> syn::Result<Control> {
   if let Some(path) = between(input, Path::parse_mod_style)? {
      let mut ty = path.clone();
      ty.segments.pop();
      ty.segments.pop_punct();
      return Ok(Control::Pick {
         ty,
         usual: quote!(#path),
      });
   }
   let ident: Ident = input.parse()?;
   let inside;
   braced!(inside in input);
   let list = Punctuated::<Offer, Token![,]>::parse_terminated(&inside)?;
   let list: Vec<Offer> = list.into_iter().collect();
   let mut usual = list.iter().filter(|offer| offer.usual);
   let (Some(first), None) = (usual.next(), usual.next()) else {
      return Err(Error::new(
         ident.span(),
         "exactly one choice needs a * in front",
      ));
   };
   let first = &first.ident;
   let control = Control::Pick {
      ty:    ident.clone().into(),
      usual: quote!(#ident::#first),
   };
   offers.push(Offers { ident, list });
   Ok(control)
}

fn control(input: ParseStream<'_>, offers: &mut Vec<Offers>) -> syn::Result<Control> {
   let word: Ident = input.parse()?;
   let name = word.to_string();
   let ids = match name.as_str() {
      "button" => return Ok(Control::Button),
      "one_of" => return one_of(input, offers),
      "switch" | "number" => {
         let read = |inside: ParseStream<'_>| {
            if name == "switch" {
               return switch(inside);
            }
            let minus = inside.parse::<Option<Token![-]>>()?;
            let number: LitFloat = inside.parse()?;
            Ok(Control::Number(quote!(#minus #number)))
         };
         let missing = || Error::new(word.span(), format!("{name} needs its usual value"));
         return between(input, read)?.ok_or_else(missing);
      },
      "line" | "lines" | "secret" => None,
      "people" | "channels" | "servers" | "anything" => Some(format_ident!("{}", pascal(&name))),
      _ => return Err(Error::new(word.span(), format!("options can be {WORDS}"))),
   };
   let usual = between(input, |inside| inside.parse())?;
   Ok(Control::Text {
      usual: usual.unwrap_or_else(|| LitStr::new("", word.span())),
      way: word,
      ids,
   })
}

impl Parse for List {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let (mut entries, mut offers) = (Vec::new(), Vec::new());
      while !input.is_empty() {
         let ident: Ident = input.parse()?;
         let camel = || {
            let mut name = pascal(&ident.to_string());
            name[..1].make_ascii_lowercase();
            name
         };
         let key = name_as_given(input, camel)?;
         input.parse::<Token![=]>()?;
         let control = control(input, &mut offers)?;
         input.parse::<Token![,]>()?;
         let title = input.parse()?;
         let about = match input.parse::<Option<Token![,]>>()? {
            Some(_) => Some(input.parse()?),
            None => None,
         };
         input.parse::<Token![;]>()?;
         entries.push(Entry {
            ident,
            key,
            control,
            title,
            about,
         });
      }
      Ok(Self { entries, offers })
   }
}

impl Entry {
   fn row(&self) -> TokenStream {
      let (key, title) = (&self.key, &self.title);
      let about = self.about.as_ref().map(LitStr::value).unwrap_or_default();
      let texts = quote!([#key, #title, #about]);
      match &self.control {
         Control::Button => quote!(list.button(#texts)),
         Control::Number(usual) => quote!(list.number(#texts, #usual)),
         Control::Pick { ty, usual } => quote!(list.one_of(#texts, #usual.name(), #ty::OFFERS)),
         Control::Switch { on, held: None } => quote!(list.switch(#texts, #on)),
         Control::Switch {
            on,
            held: Some((way, what)),
         } => quote!(list.#way(#texts, #on, #what)),
         Control::Text {
            usual,
            ids: Some(ids),
            ..
         } => quote!(list.ids(#texts, #usual, ::velacord_sdk::options::IdKind::#ids)),
         Control::Text { way, usual, .. } => quote!(list.#way(#texts, #usual)),
      }
   }

   fn field(&self) -> Option<(TokenStream, TokenStream)> {
      let key = &self.key;
      let options = quote!(::velacord_sdk::options);
      Some(match &self.control {
         Control::Button | Control::Switch { held: Some(_), .. } => return None,
         Control::Number(usual) => (quote!(f64), quote!(#options::number(#key, #usual))),
         Control::Pick { ty, usual } => {
            let read = quote!(#options::text(#key, "").parse().unwrap_or(#usual));
            (quote!(#ty), read)
         },
         Control::Switch { on, .. } => (quote!(bool), quote!(#options::switched_on(#key, #on))),
         Control::Text { usual, .. } => (quote!(String), quote!(#options::text(#key, #usual))),
      })
   }
}

fn offered(offers: &Offers) -> TokenStream {
   let Offers { ident, list } = offers;
   let idents: Vec<&Ident> = list.iter().map(|offer| &offer.ident).collect();
   let values: Vec<&String> = list.iter().map(|offer| &offer.value).collect();
   let labels = list.iter().map(|offer| &offer.label);
   let usual = list
      .iter()
      .filter(|offer| offer.usual)
      .map(|offer| &offer.ident);
   let names = with_names(ident, &syn::Visibility::Inherited, &idents, &values);
   quote! {
      #[derive(Clone, Copy, Debug, PartialEq, Eq)]
      enum #ident { #(#idents),* }

      #names

      impl #ident {
         const OFFERS: &'static [[&'static str; 2]] = &[#([#values, #labels]),*];
      }

      #(impl Default for #ident {
         fn default() -> Self {
            Self::#usual
         }
      })*
   }
}

pub fn expand(list: &List) -> TokenStream {
   let offers = list.offers.iter().map(offered);
   let rows = list.entries.iter().map(Entry::row);
   let with_ids = |entry: &Entry| matches!(entry.control, Control::Text { ids: Some(_), .. });
   let show = match list.entries.iter().any(with_ids) {
      true => format_ident!("show_with_ids"),
      false => format_ident!("show"),
   };
   let mut parts = Vec::new();
   for entry in &list.entries {
      if let Some((ty, read)) = entry.field() {
         let tag = format_ident!("{}", pascal(&entry.ident.to_string()));
         parts.push((&entry.ident, ty, read, &entry.key, tag));
      }
   }
   let fields = parts.iter().map(|(ident, ty, ..)| quote!(#ident: #ty));
   let reads = parts
      .iter()
      .map(|(ident, _, read, ..)| quote!(#ident: #read));
   let tags = parts.iter().map(|(.., tag)| tag);
   let known = parts
      .iter()
      .map(|(.., key, tag)| quote!(#key => OptionsKey::#tag));
   let changed = match parts.is_empty() {
      true => {
         quote! {
            drop(key);
            None
         }
      },
      false => {
         quote! {
            let key = match key.as_str() {
               #(#known,)*
               _ => return None,
            };
            Some((key, Self::load()))
         }
      },
   };
   quote! {
      #(#offers)*

      #[derive(Clone)]
      struct Options { #(#fields),* }

      #[derive(Clone, Copy, PartialEq, Eq)]
      enum OptionsKey { #(#tags),* }

      impl Options {
         fn load() -> Self {
            Self { #(#reads),* }
         }
      }

      impl ::velacord_sdk::options::Options for Options {
         type Key = OptionsKey;
         type Now = Self;

         fn show() {
            let mut list = ::velacord_sdk::options::List::default();
            #(#rows;)*
            list.#show();
         }

         fn changed(key: String, _value: ::velacord_sdk::options::Value) -> Option<(OptionsKey, Self)> {
            #changed
         }
      }
   }
}
