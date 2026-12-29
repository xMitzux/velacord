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
   attributes::Given,
   names::plain_variants,
};

const KNOWN: [&str; 3] = ["name", "usual", "leave_out"];

struct Entry<'a> {
   ident:     &'a Ident,
   name:      String,
   usual:     bool,
   leave_out: bool,
}

struct Object<'a> {
   entries: Vec<Entry<'a>>,
   types:   Vec<&'a Type>,
}

enum Input<'a> {
   Object(Object<'a>),
   Words(Vec<Entry<'a>>),
}

fn entry<'a>(ident: &'a Ident, attributes: &[Attribute]) -> syn::Result<Entry<'a>> {
   let given = Given::read("json", &KNOWN, attributes, ident.span())?;
   let name = given.text("name")?;
   Ok(Entry {
      ident,
      name: name.map_or_else(|| ident.unraw().to_string(), |name| name.value()),
      usual: given.has("usual"),
      leave_out: given.has("leave_out"),
   })
}

fn input(derived: &DeriveInput) -> syn::Result<Input<'_>> {
   let Data::Struct(object) = &derived.data else {
      let variants = plain_variants(derived, "JSON")?.into_iter();
      let words = variants.map(|variant| entry(&variant.ident, &variant.attrs));
      return words.collect::<Result<_, _>>().map(Input::Words);
   };
   let Fields::Named(fields) = &object.fields else {
      return Err(Error::new_spanned(
         &derived.ident,
         "JSON objects have named fields",
      ));
   };
   let (mut entries, mut types) = (Vec::new(), Vec::new());
   for field in &fields.named {
      if let Some(ident) = &field.ident {
         entries.push(entry(ident, &field.attrs)?);
         types.push(&field.ty);
      }
   }
   Ok(Input::Object(Object { entries, types }))
}

pub fn read(derived: &DeriveInput) -> syn::Result<TokenStream> {
   let json = quote!(::velacord_sdk::json);
   let (shape, unpack) = match input(derived)? {
      Input::Object(Object { entries, types }) => {
         let fields = entries.iter().zip(&types).map(|(entry, ty)| {
            let (needed, name) = (!entry.usual, &entry.name);
            quote!((#needed, #name, <#ty as #json::FromJson>::SHAPE))
         });
         let reads = entries.iter().zip(&types).map(|(entry, ty)| {
            let ident = entry.ident;
            match entry.usual {
               true => quote!(#ident: from.or_usual()),
               false => quote!(#ident: <#ty as #json::FromJson>::unpack(from)),
            }
         });
         (
            quote!(Fields(&[#(#fields),*])),
            quote!(Self { #(#reads),* }),
         )
      },
      Input::Words(words) => {
         let Some((last, first)) = words.split_last() else {
            return Err(Error::new_spanned(&derived.ident, "no word to choose from"));
         };
         let names = words.iter().map(|word| &word.name);
         let (idents, last) = (first.iter().map(|word| word.ident), last.ident);
         let numbers = 0..first.len();
         (
            quote!(Words(&[#(#names),*])),
            quote!(match from.word() {
               #(#numbers => Self::#idents,)*
               _ => Self::#last,
            }),
         )
      },
   };
   let ident = &derived.ident;
   let (generics, given, bounds) = derived.generics.split_for_impl();
   Ok(quote! {
      impl #generics #json::FromJson for #ident #given #bounds {
         const SHAPE: &'static #json::Shape = &#json::Shape::#shape;

         fn unpack(from: &mut #json::Reader) -> Self {
            #unpack
         }
      }
   })
}

fn quoted(entry: &Entry<'_>) -> syn::Result<String> {
   to_string(&entry.name).map_err(|err| Error::new(entry.ident.span(), err))
}

pub fn write(derived: &DeriveInput) -> syn::Result<TokenStream> {
   let json = quote!(::velacord_sdk::json);
   let put = match input(derived)? {
      Input::Object(Object { entries, .. }) => {
         let mut puts = Vec::new();
         for entry in &entries {
            let (ident, name) = (entry.ident, format!("{}:", quoted(entry)?));
            let put = quote!(object.put(#name, &self.#ident););
            puts.push(match entry.leave_out {
               true => quote!(if self.#ident.is_some() { #put }),
               false => put,
            });
         }
         quote! {
            let mut object = #json::Object::open(out);
            #(#puts)*
            object.close();
         }
      },
      Input::Words(words) => {
         let texts = words.iter().map(quoted).collect::<Result<Vec<_>, _>>()?;
         let idents = words.iter().map(|word| word.ident);
         quote!(out.push_str(match self { #(Self::#idents => #texts,)* });)
      },
   };
   let ident = &derived.ident;
   let (generics, given, bounds) = derived.generics.split_for_impl();
   Ok(quote! {
      impl #generics #json::ToJson for #ident #given #bounds {
         fn put_json(&self, out: &mut String) {
            #put
         }
      }
   })
}
