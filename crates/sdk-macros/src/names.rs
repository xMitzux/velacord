use proc_macro2::TokenStream;
use quote::quote;
use syn::{
   Data,
   DeriveInput,
   Error,
   Fields,
   Ident,
   Variant,
};

use crate::options::Options;

pub fn plain_variants<'a>(input: &'a DeriveInput, what: &str) -> syn::Result<Vec<&'a Variant>> {
   let Data::Enum(choices) = &input.data else {
      return Err(Error::new_spanned(
         &input.ident,
         format!("{what} is for enums"),
      ));
   };
   match choices
      .variants
      .iter()
      .find(|variant| !matches!(variant.fields, Fields::Unit))
   {
      Some(full) => {
         Err(Error::new_spanned(
            full,
            format!("{what} takes variants without fields"),
         ))
      },
      None => Ok(choices.variants.iter().collect()),
   }
}

pub fn pascal(snake: &str) -> String {
   let mut start = true;
   let mut name = String::new();
   for letter in snake.chars() {
      if letter == '_' {
         start = true;
      } else {
         name.push(if start {
            letter.to_ascii_uppercase()
         } else {
            letter
         });
         start = false;
      }
   }
   name
}

fn spaced(pascal: &str, gap: char) -> String {
   let mut name = String::new();
   for letter in pascal.chars() {
      if letter.is_ascii_uppercase() && !name.is_empty() {
         name.push(gap);
      }
      name.push(letter);
   }
   name
}

pub fn tag(input: &DeriveInput) -> syn::Result<TokenStream> {
   let ty = &input.ident;
   let variants: Vec<&Ident> = plain_variants(input, "Tag")?
      .iter()
      .map(|variant| &variant.ident)
      .collect();
   let numbers: Vec<u32> = (0..).take(variants.len()).collect();
   Ok(quote! {
      impl From<#ty> for u32 {
         fn from(tag: #ty) -> Self {
            match tag {
               #(#ty::#variants => #numbers,)*
            }
         }
      }

      impl TryFrom<u32> for #ty {
         type Error = u32;

         fn try_from(number: u32) -> Result<Self, u32> {
            Ok(match number {
               #(#numbers => Self::#variants,)*
               unknown => return Err(unknown),
            })
         }
      }
   })
}

pub fn named(input: &DeriveInput) -> syn::Result<TokenStream> {
   let ty = &input.ident;
   let upper = Options::read("named", &["upper"], &input.attrs, ty.span())?.has("upper");
   let variants: Vec<&Ident> = plain_variants(input, "Named")?
      .iter()
      .map(|variant| &variant.ident)
      .collect();
   let texts = variants.iter().map(|variant| {
      let name = variant.to_string();
      if upper {
         spaced(&name, '_').to_ascii_uppercase()
      } else {
         spaced(&name, '-').to_ascii_lowercase()
      }
   });
   Ok(texts_and_back(
      ty,
      &quote!(pub),
      &quote!(name),
      &variants,
      &texts.collect::<Vec<_>>(),
   ))
}

pub fn texts_and_back(
   ty: &Ident,
   visible: &TokenStream,
   getter: &TokenStream,
   variants: &[&Ident],
   texts: &[impl quote::ToTokens],
) -> TokenStream {
   quote! {
      impl #ty {
         #[must_use]
         #visible const fn #getter(self) -> &'static str {
            match self {
               #(Self::#variants => #texts,)*
            }
         }
      }

      impl ::core::str::FromStr for #ty {
         type Err = ();

         fn from_str(text: &str) -> Result<Self, ()> {
            Ok(match text {
               #(#texts => Self::#variants,)*
               _ => return Err(()),
            })
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names_are_split_at_capital_letters() {
      assert_eq!(spaced("PassiveUpdateV2", '_'), "Passive_Update_V2");
      assert_eq!(spaced("NoF1", '-'), "No-F1");
      assert_eq!(spaced("Ready", '-'), "Ready");
   }

   #[test]
   fn snake_case_becomes_a_type_name() {
      assert_eq!(pascal("keep_across_restarts"), "KeepAcrossRestarts");
      assert_eq!(pascal("_x9__y"), "X9Y");
      assert_eq!(pascal("on"), "On");
   }
}
