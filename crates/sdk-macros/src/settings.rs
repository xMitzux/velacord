use proc_macro2::TokenStream;
use quote::{
   format_ident,
   quote,
};
use syn::{
   Data,
   DeriveInput,
   Expr,
   Fields,
   LitStr,
   Type,
   spanned::Spanned,
};

enum Shape {
   Switch,
   Text,
   Number,
   Select,
   Button,
}

impl Shape {
   fn of(ty: &Type) -> Self {
      if matches!(ty, Type::Tuple(tuple) if tuple.elems.is_empty()) {
         return Self::Button;
      }
      let Type::Path(path) = ty else {
         return Self::Select;
      };
      match path
         .path
         .segments
         .last()
         .map(|segment| segment.ident.to_string())
         .as_deref()
      {
         Some("bool") => Self::Switch,
         Some("String") => Self::Text,
         Some("f64") => Self::Number,
         _ => Self::Select,
      }
   }
}

#[derive(Default)]
struct Setting {
   key:         Option<LitStr>,
   title:       Option<LitStr>,
   description: Option<LitStr>,
   default:     Option<Expr>,
   multiline:   bool,
   secret:      bool,
   ids:         Option<LitStr>,
   holds:       Option<TokenStream>,
}

impl Setting {
   fn parse(field: &syn::Field) -> syn::Result<Self> {
      let mut setting = Self::default();
      for attr in field
         .attrs
         .iter()
         .filter(|attr| attr.path().is_ident("setting"))
      {
         attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("key") {
               setting.key = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("title") {
               setting.title = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("description") {
               setting.description = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("default") {
               setting.default = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("multiline") {
               setting.multiline = true;
            } else if meta.path.is_ident("secret") {
               setting.secret = true;
            } else if meta.path.is_ident("ids") {
               setting.ids = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("tweak") {
               let tweak: syn::Ident = meta.value()?.parse()?;
               setting.holds =
                  Some(quote!(Tweak(::velacord_sdk::Tweak::#tweak.name().to_owned())));
            } else if meta.path.is_ident("hide") {
               let id: LitStr = meta.value()?.parse()?;
               setting.holds = Some(quote!(Hide(#id.to_owned())));
            } else {
               return Err(meta.error(
                  "expected key, title, description, default, multiline, secret, ids, tweak or hide",
               ));
            }
            Ok(())
         })?;
      }
      Ok(setting)
   }

   fn tokens(
      self,
      field: &syn::Field,
      settings: &TokenStream,
   ) -> syn::Result<(LitStr, TokenStream, TokenStream, Option<TokenStream>)> {
      let missing = |what: &str| syn::Error::new(field.span(), format!("#[setting({what} = ..)]"));
      let key = self.key.ok_or_else(|| missing("key"))?;
      let title = self.title.ok_or_else(|| missing("title"))?;
      let description = self
         .description
         .map_or_else(|| quote!(None), |text| quote!(Some(#text.to_owned())));
      let field_ty = &field.ty;
      let shape = Shape::of(field_ty);
      let default = match (self.default, &shape) {
         (Some(default), _) => quote!(#default),
         (None, Shape::Button) => quote!(()),
         (None, _) => return Err(missing("default")),
      };
      let ids = match (&self.ids, &shape) {
         (None, _) => None,
         (Some(kind), Shape::Text) if !self.secret && !self.multiline => {
            let variant = match kind.value().as_str() {
               "users" => quote!(Users),
               "channels" => quote!(Channels),
               "servers" => quote!(Servers),
               "any" => quote!(Any),
               _ => {
                  return Err(syn::Error::new(
                     kind.span(),
                     "ids is one of \"users\", \"channels\", \"servers\" or \"any\"",
                  ));
               },
            };
            Some(quote!(#settings::IdList {
               key:  #key.to_owned(),
               kind: #settings::IdKind::#variant,
            }))
         },
         (Some(kind), _) => {
            return Err(syn::Error::new(
               kind.span(),
               "only a plain String setting is an ID list",
            ));
         },
      };
      if self.holds.is_some() && !matches!(shape, Shape::Switch) {
         return Err(syn::Error::new(
            field.span(),
            "only a bool setting holds a tweak",
         ));
      }
      let (kind, load) = match shape {
         Shape::Switch => {
            let holds = self
               .holds
               .map_or_else(|| quote!(None), |hold| quote!(Some(#settings::Hold::#hold)));
            (
               quote!(#settings::Kind::Switch(#settings::SwitchSpec {
                  default: #default,
                  holds:   #holds,
               })),
               quote!(match #settings::get(#key) {
                  #settings::Value::Switch(on) => on,
                  _ => #default,
               }),
            )
         },
         Shape::Number => {
            (
               quote!(#settings::Kind::Number(#default)),
               quote!(match #settings::get(#key) {
                  #settings::Value::Number(number) => number,
                  _ => #default,
               }),
            )
         },
         Shape::Text => {
            let kind = if self.secret {
               quote!(Secret)
            } else if self.multiline {
               quote!(Multiline)
            } else {
               quote!(Text)
            };
            (
               quote!(#settings::Kind::#kind(#default.to_owned())),
               quote!(match #settings::get(#key) {
                  #settings::Value::Text(text) => text,
                  _ => #default.to_owned(),
               }),
            )
         },
         Shape::Button => (quote!(#settings::Kind::Button(None)), quote!(#default)),
         Shape::Select => {
            (
               quote!(#settings::Kind::Select(#settings::Select {
                  options: <#field_ty>::choices(),
                  default: <#field_ty>::as_str(#default).to_owned(),
               })),
               quote!(match #settings::get(#key) {
                  #settings::Value::Text(text) => text.parse::<#field_ty>().unwrap_or(#default),
                  _ => #default,
               }),
            )
         },
      };
      let spec = quote!(#settings::Spec {
         key:         #key.to_owned(),
         title:       #title.to_owned(),
         description: #description,
         kind:        #kind,
      });
      Ok((key, spec, load, ids))
   }
}

pub fn derive_settings(input: &DeriveInput) -> syn::Result<TokenStream> {
   let ty = &input.ident;
   let Data::Struct(data) = &input.data else {
      return Err(syn::Error::new_spanned(
         ty,
         "Settings derives only for structs",
      ));
   };
   let Fields::Named(fields) = &data.fields else {
      return Err(syn::Error::new_spanned(ty, "Settings needs named fields"));
   };
   let settings = quote!(crate::velacord::plugin::settings);
   let key_ty = format_ident!("{ty}Key");
   let (mut specs, mut loads, mut variants, mut keys) = (vec![], vec![], vec![], vec![]);
   let mut id_lists = Vec::new();
   for field in &fields.named {
      let name = field
         .ident
         .as_ref()
         .ok_or_else(|| syn::Error::new(field.span(), "unnamed"))?;
      let (key, spec, load, ids) = Setting::parse(field)?.tokens(field, &settings)?;
      specs.push(spec);
      id_lists.extend(ids);
      loads.push(quote!(#name: #load));
      let variant = format_ident!("{}", pascal(&name.to_string()));
      keys.push(quote!(#key => Ok(Self::#variant)));
      variants.push(variant);
   }
   let define_ids = if id_lists.is_empty() {
      quote!()
   } else {
      quote!(#settings::define_id_lists(&[#(#id_lists),*]);)
   };
   Ok(quote! {
      impl #ty {
         fn define() {
            #settings::define(&[#(#specs),*]);
            #define_ids
         }

         fn load() -> Self {
            Self {
               #(#loads),*
            }
         }
      }

      #[derive(Clone, Copy, PartialEq, Eq)]
      enum #key_ty {
         #(#variants),*
      }

      impl ::core::str::FromStr for #key_ty {
         type Err = ();

         fn from_str(key: &str) -> Result<Self, ()> {
            match key {
               #(#keys,)*
               _ => Err(()),
            }
         }
      }
   })
}

pub fn derive_choice(input: &DeriveInput) -> syn::Result<TokenStream> {
   let ty = &input.ident;
   let Data::Enum(data) = &input.data else {
      return Err(syn::Error::new_spanned(ty, "Choice derives only for enums"));
   };
   let settings = quote!(crate::velacord::plugin::settings);
   let (mut variants, mut values, mut labels) = (vec![], vec![], vec![]);
   for variant in &data.variants {
      if !variant.fields.is_empty() {
         return Err(syn::Error::new_spanned(
            variant,
            "a choice carries no fields",
         ));
      }
      let (mut value, mut label) = (None::<LitStr>, None::<LitStr>);
      for attr in variant
         .attrs
         .iter()
         .filter(|attr| attr.path().is_ident("choice"))
      {
         attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("value") {
               value = Some(meta.value()?.parse()?);
            } else if meta.path.is_ident("label") {
               label = Some(meta.value()?.parse()?);
            } else {
               return Err(meta.error("expected value or label"));
            }
            Ok(())
         })?;
      }
      let missing = |what: &str| syn::Error::new(variant.span(), format!("#[choice({what} = ..)]"));
      values.push(value.ok_or_else(|| missing("value"))?);
      labels.push(label.ok_or_else(|| missing("label"))?);
      variants.push(&variant.ident);
   }
   Ok(quote! {
      impl #ty {
         fn choices() -> Vec<#settings::Choice> {
            vec![#(#settings::Choice {
               value: #values.to_owned(),
               label: #labels.to_owned(),
            }),*]
         }

         const fn as_str(self) -> &'static str {
            match self {
               #(Self::#variants => #values,)*
            }
         }
      }

      impl ::core::str::FromStr for #ty {
         type Err = ();

         fn from_str(value: &str) -> Result<Self, ()> {
            match value {
               #(#values => Ok(Self::#variants),)*
               _ => Err(()),
            }
         }
      }
   })
}

fn pascal(snake: &str) -> String {
   snake
      .split('_')
      .map(|word| {
         let mut chars = word.chars();
         chars.next().map_or_else(String::new, |first| {
            first.to_ascii_uppercase().to_string() + chars.as_str()
         })
      })
      .collect()
}
