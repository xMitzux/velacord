use proc_macro2::TokenStream;
use quote::{
   ToTokens as _,
   format_ident,
   quote,
};
use syn::{
   Data,
   DeriveInput,
   Error,
   Field,
   Fields,
   Ident,
   LitStr,
   Type,
   Visibility,
   spanned::Spanned as _,
};

use crate::{
   attributes::Given,
   names::{
      pascal,
      plain_variants,
      with_names,
   },
};

const KNOWN: [&str; 9] = [
   "key", "title", "about", "usual", "lines", "secret", "ids", "tweak", "hide",
];
const ID_KINDS: [&str; 4] = ["anything", "channels", "people", "servers"];

fn module() -> TokenStream {
   quote!(::velacord_sdk::options)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
   Button,
   Choice,
   Number,
   Switch,
   Text,
}

fn kind(ty: &Type) -> Kind {
   let name = match ty {
      Type::Tuple(nothing) if nothing.elems.is_empty() => return Kind::Button,
      Type::Path(path) => path.path.segments.last().map(|last| last.ident.to_string()),
      _ => None,
   };
   match name.as_deref() {
      Some("bool") => Kind::Switch,
      Some("f64") => Kind::Number,
      Some("String") => Kind::Text,
      _ => Kind::Choice,
   }
}

struct Row<'a> {
   ident: &'a Ident,
   ty:    &'a Type,
   kind:  Kind,
   given: Given,
   key:   LitStr,
   usual: TokenStream,
}

impl<'a> Row<'a> {
   fn read(ident: &'a Ident, field: &'a Field) -> syn::Result<Self> {
      let given = Given::read("option", &KNOWN, &field.attrs, field.span())?;
      let kind = kind(&field.ty);
      let usual = match given.value("usual") {
         Some(usual) => usual.to_token_stream(),
         None if kind == Kind::Button => quote!(()),
         None => return Err(given.needed("usual")),
      };
      let key = given.needed_text("key")?.clone();
      Ok(Self {
         ident,
         ty: &field.ty,
         kind,
         given,
         key,
         usual,
      })
   }

   fn while_on(&self) -> syn::Result<TokenStream> {
      let options = module();
      let tweak = self
         .given
         .value("tweak")
         .map(|tweak| quote!(Tweak(::velacord_sdk::tweaks::Tweak::#tweak.name().to_owned())));
      let hide = self
         .given
         .text("hide")?
         .map(|id| quote!(Hide(#id.to_owned())));
      if (tweak.is_some() || hide.is_some()) && self.kind != Kind::Switch {
         return Err(Error::new(self.key.span(), "only a bool has tweak or hide"));
      }
      match (tweak, hide) {
         (Some(_), Some(_)) => {
            Err(Error::new(
               self.key.span(),
               "tweak and hide don't go together",
            ))
         },
         (None, None) => Ok(quote!(None)),
         (tweak, hide) => Ok(quote!(Some(#options::WhileOn::#tweak #hide))),
      }
   }

   fn control(&self) -> syn::Result<TokenStream> {
      let (options, ty, usual) = (module(), self.ty, &self.usual);
      let while_on = self.while_on()?;
      let control = match self.kind {
         Kind::Button => quote!(Button(None)),
         Kind::Choice => {
            quote!(Choice(#options::Choice {
               usual: <#ty>::name(#usual).to_owned(),
               offers: <#ty>::offers(),
            }))
         },
         Kind::Number => quote!(Number(#usual)),
         Kind::Switch => {
            quote!(Switch(#options::Switch { on: #usual, holds: #while_on }))
         },
         Kind::Text => {
            let place = match (self.given.has("secret"), self.given.has("lines")) {
               (true, _) => quote!(Secret),
               (false, true) => quote!(Lines),
               (false, false) => quote!(Line),
            };
            quote!(#place(#usual.to_owned()))
         },
      };
      Ok(quote!(#options::Control::#control))
   }

   fn offer(&self) -> syn::Result<TokenStream> {
      let (options, key, control) = (module(), &self.key, self.control()?);
      let title = self.given.needed_text("title")?;
      let about = match self.given.text("about")? {
         None => quote!(None),
         Some(about) => quote!(Some(#about.to_owned())),
      };
      Ok(quote! {
         #options::OptionRow {
            key: #key.to_owned(),
            title: #title.to_owned(),
            about: #about,
            control: #control,
         }
      })
   }

   fn ids(&self) -> syn::Result<Option<TokenStream>> {
      let Some(ids) = self.given.text("ids")? else {
         return Ok(None);
      };
      let one_line =
         self.kind == Kind::Text && !self.given.has("secret") && !self.given.has("lines");
      if !one_line {
         return Err(Error::new(
            ids.span(),
            "only a String without secret and lines has ids",
         ));
      }
      let name = ids.value();
      if !ID_KINDS.contains(&name.as_str()) {
         let known = ID_KINDS.join(", ");
         return Err(Error::new(ids.span(), format!("ids can be {known}")));
      }
      let (options, key) = (module(), &self.key);
      let kind = format_ident!("{}", pascal(&name));
      Ok(Some(quote! {
         #options::IdRow { key: #key.to_owned(), kind: #options::IdKind::#kind }
      }))
   }

   fn load(&self) -> TokenStream {
      let (options, ty, key, usual) = (module(), self.ty, &self.key, &self.usual);
      match self.kind {
         Kind::Button => usual.clone(),
         Kind::Choice => quote!(#options::text(#key, "").parse::<#ty>().unwrap_or(#usual)),
         Kind::Number => quote!(#options::number(#key, #usual)),
         Kind::Switch => quote!(#options::switched_on(#key, #usual)),
         Kind::Text => quote!(#options::text(#key, #usual)),
      }
   }
}

fn rows(derived: &DeriveInput) -> syn::Result<Vec<Row<'_>>> {
   if let Data::Struct(body) = &derived.data
      && let Fields::Named(fields) = &body.fields
   {
      let named = fields.named.iter();
      let named = named.filter_map(|field| Some((field.ident.as_ref()?, field)));
      return named
         .map(|(ident, field)| Row::read(ident, field))
         .collect();
   }
   Err(Error::new(
      derived.ident.span(),
      "Options needs a struct with named fields",
   ))
}

pub fn options(derived: &DeriveInput) -> syn::Result<TokenStream> {
   let (ident, options, rows) = (&derived.ident, module(), rows(derived)?);
   let (mut offers, mut ids) = (Vec::new(), Vec::new());
   for row in &rows {
      offers.push(row.offer()?);
      ids.extend(row.ids()?);
   }
   let offer_ids = (!ids.is_empty()).then(|| quote!(#options::show_ids(&[#(#ids),*]);));
   let loads = rows.iter().map(|row| {
      let (field, load) = (row.ident, row.load());
      quote!(#field: #load)
   });
   let keys: Vec<&LitStr> = rows.iter().map(|row| &row.key).collect();
   let names: Vec<Ident> = rows
      .iter()
      .map(|row| format_ident!("{}", pascal(&row.ident.to_string())))
      .collect();
   let (key, visible) = (format_ident!("{ident}Key"), &derived.vis);
   Ok(quote! {
      impl #ident {
         fn load() -> Self {
            Self { #(#loads),* }
         }
      }

      #[derive(Clone, Copy, PartialEq, Eq)]
      #visible enum #key { #(#names),* }

      impl ::core::str::FromStr for #key {
         type Err = ();

         fn from_str(key: &str) -> Result<Self, ()> {
            match key {
               #(#keys => Ok(Self::#names),)*
               _ => Err(()),
            }
         }
      }

      impl #options::Options for #ident {
         type Key = #key;
         type Now = Self;

         fn show() {
            #options::show(&[#(#offers),*]);
            #offer_ids
         }

         fn changed(key: String, _value: #options::Value) -> Option<(#key, Self)> {
            Some((key.parse().ok()?, Self::load()))
         }
      }
   })
}

pub fn offers(derived: &DeriveInput) -> syn::Result<TokenStream> {
   let (ident, options) = (&derived.ident, module());
   let (mut idents, mut values, mut labels) = (Vec::new(), Vec::new(), Vec::new());
   for variant in plain_variants(derived, "Offers")? {
      let given = Given::read("offer", &["value", "label"], &variant.attrs, variant.span())?;
      idents.push(&variant.ident);
      values.push(given.needed_text("value")?.clone());
      labels.push(given.needed_text("label")?.clone());
   }
   let names = with_names(ident, &Visibility::Inherited, &idents, &values);
   Ok(quote! {
      #names

      impl #ident {
         fn offers() -> Vec<#options::Offer> {
            let offer = |(value, label): (&str, &str)| #options::Offer {
               value: value.to_owned(),
               label: label.to_owned(),
            };
            [#((#values, #labels)),*].into_iter().map(offer).collect()
         }
      }
   })
}
