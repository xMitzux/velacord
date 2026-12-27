use proc_macro2::TokenStream;
use quote::quote;
use serde_json::to_string;
use syn::{
   Attribute,
   Data,
   DeriveInput,
   Error,
   Fields,
   Ident,
   Type,
   ext::IdentExt as _,
};

use crate::{
   names::plain_variants,
   options::Options,
};

struct Part<'a> {
   name:         &'a Ident,
   ty:           Option<&'a Type>,
   key:          String,
   optional:     bool,
   skip_if_none: bool,
}

impl<'a> Part<'a> {
   fn read(name: &'a Ident, ty: Option<&'a Type>, attrs: &[Attribute]) -> syn::Result<Self> {
      let options = Options::read(
         "json",
         &["rename", "default", "skip_if_none"],
         attrs,
         name.span(),
      )?;
      let key = options
         .text("rename")?
         .map_or_else(|| name.unraw().to_string(), syn::LitStr::value);
      Ok(Self {
         name,
         ty,
         key,
         optional: options.has("default"),
         skip_if_none: options.has("skip_if_none"),
      })
   }

   fn quoted(&self) -> syn::Result<String> {
      to_string(&self.key).map_err(|err| Error::new(self.name.span(), err))
   }
}

fn parts(input: &DeriveInput) -> syn::Result<Vec<Part<'_>>> {
   if let Data::Struct(body) = &input.data {
      let Fields::Named(fields) = &body.fields else {
         return Err(Error::new_spanned(
            &input.ident,
            "JSON needs fields with names",
         ));
      };
      let named = fields
         .named
         .iter()
         .filter_map(|field| Some((field.ident.as_ref()?, field)));
      return named
         .map(|(name, field)| Part::read(name, Some(&field.ty), &field.attrs))
         .collect();
   }
   let variants = plain_variants(input, "JSON")?;
   variants
      .into_iter()
      .map(|variant| Part::read(&variant.ident, None, &variant.attrs))
      .collect()
}

fn implement(input: &DeriveInput, name: &TokenStream, body: &TokenStream) -> TokenStream {
   let ty = &input.ident;
   let (generics, arguments, bounds) = input.generics.split_for_impl();
   quote! {
      impl #generics crate::#name for #ty #arguments #bounds {
         #body
      }
   }
}

pub fn from_json(input: &DeriveInput) -> syn::Result<TokenStream> {
   let parts = parts(input)?;
   let keys = parts.iter().map(|part| &part.key);
   let names = parts.iter().map(|part| part.name);
   let body = if matches!(input.data, Data::Struct(_)) {
      let values = parts.iter().map(|Part { name, ty, optional, .. }| {
         let field = quote!(fields.next().flatten());
         if *optional {
            quote!(#name: #field.and_then(<#ty as crate::FromJson>::from_json).unwrap_or_default())
         } else {
            quote!(#name: <#ty as crate::FromJson>::from_field(#field)?)
         }
      });
      quote! {
         let mut fields = value.fields(&[#(#keys.to_owned()),*]).into_iter();
         Some(Self { #(#values),* })
      }
   } else {
      quote! {
         Some(match value.text()?.as_str() {
            #(#keys => Self::#names,)*
            _ => return None,
         })
      }
   };
   Ok(implement(input, &quote!(FromJson), &quote! {
      fn from_json(value: crate::velacord::plugin::json::Value) -> Option<Self> {
         #body
      }
   }))
}

pub fn to_json(input: &DeriveInput) -> syn::Result<TokenStream> {
   let parts = parts(input)?;
   let keys = parts
      .iter()
      .map(Part::quoted)
      .collect::<syn::Result<Vec<String>>>()?;
   let names = parts.iter().map(|part| part.name);
   let body = if matches!(input.data, Data::Struct(_)) {
      let fields = parts.iter().zip(&keys).map(
         |(
            Part {
               name, skip_if_none, ..
            },
            key,
         )| {
            let key = format!("{key}:");
            let write = quote! {
               if out.len() > start {
                  out.push(',');
               }
               out.push_str(#key);
               crate::ToJson::write_json(&self.#name, out);
            };
            if *skip_if_none {
               quote!(if self.#name.is_some() { #write })
            } else {
               write
            }
         },
      );
      quote! {
         out.push('{');
         let start = out.len();
         #(#fields)*
         out.push('}');
      }
   } else {
      quote! {
         out.push_str(match self {
            #(Self::#names => #keys,)*
         });
      }
   };
   Ok(implement(input, &quote!(ToJson), &quote! {
      fn write_json(&self, out: &mut String) {
         #body
      }
   }))
}

pub fn traits() -> TokenStream {
   let value = quote!(velacord::plugin::json::Value);
   let map = quote!(::std::collections::BTreeMap<String, T>);
   let (reading, writing) = (reading(&value, &map), writing(&value, &map));
   quote! {
      #reading
      #writing
   }
}

fn reading(value: &TokenStream, map: &TokenStream) -> TokenStream {
   let simple = [
      (quote!(#value), quote!(Some(value))),
      (quote!(String), quote!(value.text())),
      (quote!(bool), quote!(value.boolean())),
      (quote!(f64), quote!(value.number())),
   ];
   let unsigned = [
      quote!(u8),
      quote!(u16),
      quote!(u32),
      quote!(u64),
      quote!(usize),
   ];
   let signed = [
      quote!(i8),
      quote!(i16),
      quote!(i32),
      quote!(i64),
      quote!(isize),
   ];
   let whole = unsigned
      .map(|ty| (ty, quote!(value.unsigned()?.try_into().ok())))
      .into_iter();
   let whole = whole.chain(signed.map(|ty| (ty, quote!(value.integer()?.try_into().ok()))));
   let (types, reads): (Vec<_>, Vec<_>) = simple.into_iter().chain(whole).unzip();
   quote! {
      trait FromJson: Sized {
         fn from_json(value: #value) -> Option<Self>;

         fn from_field(field: Option<#value>) -> Option<Self> {
            field.and_then(Self::from_json)
         }

         fn parse(text: &str) -> Option<Self> {
            #value::parse(text).and_then(Self::from_json)
         }
      }

      #(
         impl FromJson for #types {
            fn from_json(value: #value) -> Option<Self> {
               #reads
            }
         }
      )*

      impl<T: FromJson> FromJson for Option<T> {
         fn from_json(value: #value) -> Option<Self> {
            Some(match value.kind() {
               velacord::plugin::json::Kind::Null => None,
               _ => T::from_json(value),
            })
         }

         fn from_field(field: Option<#value>) -> Option<Self> {
            match field {
               Some(value) => Self::from_json(value),
               None => Some(None),
            }
         }
      }

      impl<T: FromJson> FromJson for Vec<T> {
         fn from_json(value: #value) -> Option<Self> {
            Some(value.items().into_iter().filter_map(T::from_json).collect())
         }
      }

      impl<T: FromJson> FromJson for #map {
         fn from_json(value: #value) -> Option<Self> {
            let entries = value.entries().into_iter();
            Some(entries.filter_map(|(key, value)| T::from_json(value).map(|value| (key, value))).collect())
         }
      }
   }
}

fn writing(value: &TokenStream, map: &TokenStream) -> TokenStream {
   let unsigned = [
      quote!(u8),
      quote!(u16),
      quote!(u32),
      quote!(u64),
      quote!(usize),
   ];
   let signed = [
      quote!(i8),
      quote!(i16),
      quote!(i32),
      quote!(i64),
      quote!(isize),
   ];
   quote! {
      trait ToJson {
         fn write_json(&self, out: &mut String);

         fn to_json(&self) -> String {
            let mut text = String::new();
            self.write_json(&mut text);
            text
         }
      }

      fn write_whole(number: u64, out: &mut String) {
         if number > 9 {
            write_whole(number / 10, out);
         }
         out.push(char::from(b'0' + (number % 10) as u8));
      }

      fn write_row<T>(
         ends: [char; 2],
         items: impl Iterator<Item = T>,
         out: &mut String,
         write: impl Fn(T, &mut String),
      ) {
         out.push(ends[0]);
         for (at, item) in items.enumerate() {
            if at > 0 {
               out.push(',');
            }
            write(item, out);
         }
         out.push(ends[1]);
      }

      #(
         impl ToJson for #unsigned {
            fn write_json(&self, out: &mut String) {
               write_whole(*self as u64, out);
            }
         }
      )*

      #(
         impl ToJson for #signed {
            fn write_json(&self, out: &mut String) {
               if *self < 0 {
                  out.push('-');
               }
               write_whole(self.unsigned_abs() as u64, out);
            }
         }
      )*

      impl ToJson for bool {
         fn write_json(&self, out: &mut String) {
            out.push_str(if *self { "true" } else { "false" });
         }
      }

      impl ToJson for f64 {
         fn write_json(&self, out: &mut String) {
            let text = if self.is_finite() { self.to_string() } else { "null".to_owned() };
            out.push_str(&text);
         }
      }

      impl ToJson for str {
         fn write_json(&self, out: &mut String) {
            out.push('"');
            let mut rest = self;
            while let Some(at) = rest.find(|letter: char| letter < ' ' || letter == '"' || letter == '\\') {
               let special = rest.as_bytes()[at];
               out.push_str(&rest[..at]);
               out.push('\\');
               match special {
                  b'\n' => out.push('n'),
                  b'\r' => out.push('r'),
                  b'\t' => out.push('t'),
                  b'"' | b'\\' => out.push(char::from(special)),
                  _ => {
                     let low = b"0123456789abcdef"[usize::from(special % 16)];
                     out.push_str(if special < 16 { "u000" } else { "u001" });
                     out.push(char::from(low));
                  },
               }
               rest = &rest[at + 1..];
            }
            out.push_str(rest);
            out.push('"');
         }
      }

      impl ToJson for String {
         fn write_json(&self, out: &mut String) {
            str::write_json(self, out);
         }
      }

      impl ToJson for #value {
         fn write_json(&self, out: &mut String) {
            out.push_str(&self.to_text());
         }
      }

      impl<T: ToJson + ?Sized> ToJson for &T {
         fn write_json(&self, out: &mut String) {
            T::write_json(self, out);
         }
      }

      impl<T: ToJson> ToJson for Option<T> {
         fn write_json(&self, out: &mut String) {
            match self {
               None => out.push_str("null"),
               Some(value) => value.write_json(out),
            }
         }
      }

      impl<T: ToJson> ToJson for [T] {
         fn write_json(&self, out: &mut String) {
            write_row(['[', ']'], self.iter(), out, T::write_json);
         }
      }

      impl<T: ToJson> ToJson for Vec<T> {
         fn write_json(&self, out: &mut String) {
            self.as_slice().write_json(out);
         }
      }

      impl<T: ToJson> ToJson for #map {
         fn write_json(&self, out: &mut String) {
            write_row(['{', '}'], self.iter(), out, |(key, value), out| {
               key.write_json(out);
               out.push(':');
               value.write_json(out);
            });
         }
      }
   }
}
