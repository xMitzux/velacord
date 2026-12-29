use proc_macro2::TokenStream;
use quote::{
   ToTokens,
   quote,
};
use syn::{
   Data,
   DeriveInput,
   Error,
   Fields,
   Ident,
   Variant,
   Visibility,
};

use crate::attributes::Given;

pub fn plain_variants<'a>(derived: &'a DeriveInput, what: &str) -> syn::Result<Vec<&'a Variant>> {
   let wrong = |place: &dyn ToTokens| {
      let text = format!("{what} needs an enum of plain names");
      Error::new_spanned(place.to_token_stream(), text)
   };
   let Data::Enum(body) = &derived.data else {
      return Err(wrong(&derived.ident));
   };
   let check = |variant: &'a Variant| {
      matches!(variant.fields, Fields::Unit)
         .then_some(variant)
         .ok_or_else(|| wrong(variant))
   };
   body.variants.iter().map(check).collect()
}

fn idents<'a>(derived: &'a DeriveInput, what: &str) -> syn::Result<Vec<&'a Ident>> {
   let variants = plain_variants(derived, what)?.into_iter();
   Ok(variants.map(|variant| &variant.ident).collect())
}

pub fn pascal(snake: &str) -> String {
   let word = |word: &str| {
      let mut letters = word.chars();
      let first = letters.next().map(|first| first.to_ascii_uppercase());
      first.into_iter().chain(letters).collect::<String>()
   };
   snake.split('_').map(word).collect()
}

fn apart(pascal: &str, gap: char) -> String {
   let mut name = String::new();
   for letter in pascal.chars() {
      if letter.is_ascii_uppercase() && !name.is_empty() {
         name.push(gap);
      }
      name.push(letter);
   }
   name
}

pub fn tag(derived: &DeriveInput) -> syn::Result<TokenStream> {
   let (ident, variants) = (&derived.ident, idents(derived, "Tag")?);
   let numbers = 0..variants.len() as u32;
   let again = numbers.clone();
   Ok(quote! {
      impl From<#ident> for u32 {
         fn from(tag: #ident) -> Self {
            match tag { #(#ident::#variants => #numbers,)* }
         }
      }

      impl TryFrom<u32> for #ident {
         type Error = u32;

         fn try_from(number: u32) -> Result<Self, u32> {
            match number {
               #(#again => Ok(Self::#variants),)*
               _ => Err(number),
            }
         }
      }
   })
}

pub fn named(derived: &DeriveInput) -> syn::Result<TokenStream> {
   let ident = &derived.ident;
   let upper = Given::read("named", &["upper"], &derived.attrs, ident.span())?.has("upper");
   let variants = idents(derived, "Named")?;
   let names = variants.iter().map(|variant| {
      let name = variant.to_string();
      match upper {
         true => apart(&name, '_').to_ascii_uppercase(),
         false => apart(&name, '-').to_ascii_lowercase(),
      }
   });
   let names: Vec<String> = names.collect();
   Ok(with_names(ident, &derived.vis, &variants, &names))
}

pub fn with_names(
   ident: &Ident,
   visible: &Visibility,
   variants: &[&Ident],
   names: &[impl ToTokens],
) -> TokenStream {
   quote! {
      impl #ident {
         #[must_use]
         #visible const fn name(self) -> &'static str {
            match self { #(Self::#variants => #names,)* }
         }
      }

      impl AsRef<str> for #ident {
         fn as_ref(&self) -> &str {
            self.name()
         }
      }

      impl ::core::str::FromStr for #ident {
         type Err = ();

         fn from_str(name: &str) -> Result<Self, ()> {
            match name {
               #(#names => Ok(Self::#variants),)*
               _ => Err(()),
            }
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn names_come_apart_at_capital_letters() {
      let cases = [
         ("PassiveUpdateV2", '_', "Passive_Update_V2"),
         ("NoF1", '-', "No-F1"),
         ("Ready", '-', "Ready"),
      ];
      for (pascal, gap, expected) in cases {
         assert_eq!(apart(pascal, gap), expected);
      }
   }

   #[test]
   fn a_field_becomes_a_variant() {
      let cases = [
         ("keep_across_restarts", "KeepAcrossRestarts"),
         ("_x9__y", "X9Y"),
         ("on", "On"),
      ];
      for (snake, expected) in cases {
         assert_eq!(pascal(snake), expected);
      }
   }
}
