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
   spanned::Spanned as _,
};

use crate::{
   names::{
      pascal,
      plain_variants,
      texts_and_back,
   },
   options::Options,
};

const ID_KINDS: [&str; 4] = ["users", "channels", "servers", "any"];
const OPTIONS: [&str; 9] = [
   "key",
   "title",
   "description",
   "default",
   "multiline",
   "secret",
   "ids",
   "tweak",
   "hide",
];

fn module() -> TokenStream {
   quote!(crate::velacord::plugin::settings)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
   Switch,
   Text,
   Number,
   Choice,
   Button,
}

impl Control {
   fn of(ty: &Type) -> Self {
      match ty {
         Type::Tuple(tuple) if tuple.elems.is_empty() => Self::Button,
         Type::Path(path)
            if path
               .path
               .segments
               .last()
               .is_some_and(|last| last.ident == "bool") =>
         {
            Self::Switch
         },
         Type::Path(path)
            if path
               .path
               .segments
               .last()
               .is_some_and(|last| last.ident == "String") =>
         {
            Self::Text
         },
         Type::Path(path)
            if path
               .path
               .segments
               .last()
               .is_some_and(|last| last.ident == "f64") =>
         {
            Self::Number
         },
         _ => Self::Choice,
      }
   }
}

struct Setting<'a> {
   ty:      &'a Type,
   control: Control,
   options: Options,
   key:     LitStr,
   default: TokenStream,
}

impl<'a> Setting<'a> {
   fn read(field: &'a Field) -> syn::Result<Self> {
      let options = Options::read("setting", &OPTIONS, &field.attrs, field.span())?;
      let control = Control::of(&field.ty);
      let default = match options.value("default") {
         Some(default) => default.to_token_stream(),
         None if control == Control::Button => quote!(()),
         None => return Err(options.missing("default")),
      };
      let key = options.needed_text("key")?.clone();
      Ok(Self {
         ty: &field.ty,
         control,
         options,
         key,
         default,
      })
   }

   fn spec(&self) -> syn::Result<TokenStream> {
      let (settings, key, kind) = (module(), &self.key, self.kind()?);
      let title = self.options.needed_text("title")?;
      let description = match self.options.text("description")? {
         Some(text) => quote!(Some(#text.to_owned())),
         None => quote!(None),
      };
      Ok(quote!(#settings::Spec {
         key: #key.to_owned(),
         title: #title.to_owned(),
         description: #description,
         kind: #settings::Kind::#kind,
      }))
   }

   fn kind(&self) -> syn::Result<TokenStream> {
      let (settings, ty, default) = (module(), self.ty, &self.default);
      let holds = self.holds()?;
      Ok(match self.control {
         Control::Switch => {
            quote!(Switch(#settings::SwitchSpec { default: #default, holds: #holds }))
         },
         Control::Number => quote!(Number(#default)),
         Control::Button => quote!(Button(None)),
         Control::Text if self.options.has("secret") => quote!(Secret(#default.to_owned())),
         Control::Text if self.options.has("multiline") => quote!(Multiline(#default.to_owned())),
         Control::Text => quote!(Text(#default.to_owned())),
         Control::Choice => {
            quote!(Select(#settings::Select {
               options: <#ty>::choices(),
               default: <#ty>::as_str(#default).to_owned(),
            }))
         },
      })
   }

   fn holds(&self) -> syn::Result<TokenStream> {
      let settings = module();
      let hold = match (self.options.value("tweak"), self.options.text("hide")?) {
         (None, None) => return Ok(quote!(None)),
         (Some(tweak), None) => quote!(Tweak(::velacord_sdk::Tweak::#tweak.name().to_owned())),
         (None, Some(id)) => quote!(Hide(#id.to_owned())),
         (Some(tweak), Some(_)) => {
            return Err(Error::new_spanned(tweak, "a switch holds one thing"));
         },
      };
      if self.control == Control::Switch {
         Ok(quote!(Some(#settings::Hold::#hold)))
      } else {
         Err(Error::new_spanned(
            &self.key,
            "tweak and hide belong to a bool",
         ))
      }
   }

   fn ids(&self) -> syn::Result<Option<TokenStream>> {
      let Some(ids) = self.options.text("ids")? else {
         return Ok(None);
      };
      if self.control != Control::Text
         || self.options.has("secret")
         || self.options.has("multiline")
      {
         return Err(Error::new_spanned(
            ids,
            "ids belongs to a String of one line that is no secret",
         ));
      }
      if !ID_KINDS.contains(&ids.value().as_str()) {
         return Err(Error::new_spanned(
            ids,
            format!("ids is one of {}", ID_KINDS.join(", ")),
         ));
      }
      let (settings, key) = (module(), &self.key);
      let kind = format_ident!("{}", pascal(&ids.value()));
      Ok(Some(
         quote!(#settings::IdList { key: #key.to_owned(), kind: #settings::IdKind::#kind }),
      ))
   }

   fn load(&self) -> TokenStream {
      let (settings, ty, key, default) = (module(), self.ty, &self.key, &self.default);
      let (stored, read, fallback) = match self.control {
         Control::Button => return default.clone(),
         Control::Switch => (quote!(Switch), quote!(stored), default.clone()),
         Control::Number => (quote!(Number), quote!(stored), default.clone()),
         Control::Text => (quote!(Text), quote!(stored), quote!(#default.to_owned())),
         Control::Choice => {
            (
               quote!(Text),
               quote!(stored.parse::<#ty>().unwrap_or(#default)),
               default.clone(),
            )
         },
      };
      quote!(match #settings::get(#key) {
         #settings::Value::#stored(stored) => #read,
         _ => #fallback,
      })
   }
}

pub fn settings(input: &DeriveInput) -> syn::Result<TokenStream> {
   let ty = &input.ident;
   let fields = match &input.data {
      Data::Struct(body) => {
         match &body.fields {
            Fields::Named(fields) => &fields.named,
            _ => return Err(Error::new_spanned(ty, "Settings needs fields with names")),
         }
      },
      _ => return Err(Error::new_spanned(ty, "Settings is for structs")),
   };
   let all = fields
      .iter()
      .map(Setting::read)
      .collect::<syn::Result<Vec<_>>>()?;
   let names: Vec<&Ident> = fields
      .iter()
      .filter_map(|field| field.ident.as_ref())
      .collect();
   let variants: Vec<Ident> = names
      .iter()
      .map(|name| format_ident!("{}", pascal(&name.to_string())))
      .collect();
   let specs = all
      .iter()
      .map(Setting::spec)
      .collect::<syn::Result<Vec<_>>>()?;
   let ids = all
      .iter()
      .filter_map(|setting| setting.ids().transpose())
      .collect::<syn::Result<Vec<_>>>()?;
   let (keys, loads) = (
      all.iter().map(|setting| &setting.key),
      all.iter().map(Setting::load),
   );
   let (settings, key_ty) = (module(), format_ident!("{ty}Key"));
   let define_ids = (!ids.is_empty()).then(|| quote!(#settings::define_id_lists(&[#(#ids),*]);));
   Ok(quote! {
      impl #ty {
         fn define() {
            #settings::define(&[#(#specs),*]);
            #define_ids
         }

         fn load() -> Self {
            Self { #(#names: #loads),* }
         }
      }

      #[derive(Clone, Copy, PartialEq, Eq)]
      enum #key_ty {
         #(#variants,)*
      }

      impl ::core::str::FromStr for #key_ty {
         type Err = ();

         fn from_str(key: &str) -> Result<Self, ()> {
            Ok(match key {
               #(#keys => Self::#variants,)*
               _ => return Err(()),
            })
         }
      }
   })
}

pub fn choice(input: &DeriveInput) -> syn::Result<TokenStream> {
   let (ty, settings) = (&input.ident, module());
   let variants = plain_variants(input, "Choice")?;
   let (mut values, mut labels) = (Vec::new(), Vec::new());
   for variant in &variants {
      let options = Options::read(
         "choice",
         &["value", "label"],
         &variant.attrs,
         variant.span(),
      )?;
      values.push(options.needed_text("value")?.clone());
      labels.push(options.needed_text("label")?.clone());
   }
   let variants: Vec<&Ident> = variants.iter().map(|variant| &variant.ident).collect();
   let texts = texts_and_back(ty, &quote!(), &quote!(as_str), &variants, &values);
   Ok(quote! {
      impl #ty {
         fn choices() -> Vec<#settings::Choice> {
            vec![#(#settings::Choice { value: #values.to_owned(), label: #labels.to_owned() }),*]
         }
      }

      #texts
   })
}
