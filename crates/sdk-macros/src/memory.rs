use proc_macro2::TokenStream;
use quote::quote;
use syn::{
   Attribute,
   Error,
   Expr,
   GenericArgument,
   Ident,
   PathArguments,
   PathSegment,
   Token,
   Type,
   Visibility,
   parse::{
      Parse,
      ParseStream,
   },
};

pub struct Memory(Vec<Place>);

struct Place {
   notes: Vec<Attribute>,
   seen:  Visibility,
   bare:  bool,
   ident: Ident,
   kind:  Type,
   first: Option<Expr>,
}

impl Parse for Memory {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let mut places = Vec::new();
      while !input.is_empty() {
         places.push(input.parse()?);
      }
      Ok(Self(places))
   }
}

impl Parse for Place {
   fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
      let notes = input.call(Attribute::parse_outer)?;
      let seen = input.parse()?;
      let bare = input.parse::<Option<Token![static]>>()?.is_some();
      let ident = input.parse::<Ident>()?;
      input.parse::<Token![:]>()?;
      let kind = input.parse()?;
      let given = input.parse::<Option<Token![=]>>()?;
      let first = given.map(|_| input.parse()).transpose()?;
      if bare && first.is_none() {
         return Err(Error::new(
            ident.span(),
            "a static place needs its first value",
         ));
      }
      input.parse::<Token![;]>()?;
      Ok(Self {
         notes,
         seen,
         bare,
         ident,
         kind,
         first,
      })
   }
}

fn last(kind: &Type) -> Option<&PathSegment> {
   match kind {
      Type::Path(path) => path.path.segments.last(),
      _ => None,
   }
}

fn in_a_cell(kind: &Type) -> Option<&Type> {
   let cell = last(kind).filter(|name| name.ident == "Cell")?;
   let PathArguments::AngleBracketed(inside) = &cell.arguments else {
      return None;
   };
   inside.args.iter().find_map(|inside| {
      match inside {
         GenericArgument::Type(kind) => Some(kind),
         _ => None,
      }
   })
}

fn fixed_start(kind: &Type) -> Option<TokenStream> {
   let name = last(kind)?.ident.to_string();
   Some(match name.as_str() {
      "Option" => quote!(::core::option::Option::None),
      "bool" => quote!(false),
      "f32" | "f64" => quote!(0.0),
      "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize" => quote!(0),
      "BTreeMap" | "BTreeSet" | "String" | "Vec" | "VecDeque" => quote!(<#kind>::new()),
      _ => return None,
   })
}

impl Place {
   fn written(&self) -> TokenStream {
      let Self {
         notes,
         seen,
         ident,
         kind,
         first,
         ..
      } = self;
      let cell = in_a_cell(kind);
      let (holder, inside) = cell.map_or_else(
         || (quote!(::std::cell::RefCell), kind),
         |inside| (quote!(::std::cell::Cell), inside),
      );
      let fixed = match first {
         Some(Expr::Const(block)) => {
            let block = &block.block;
            Some(quote!(#block))
         },
         Some(first) => cell.map(|_| quote!(#first)),
         None => fixed_start(inside),
      };
      let start = match (&fixed, first) {
         _ if self.bare => return quote!(#(#notes)* #seen static #ident: #kind = const { #first };),
         (Some(fixed), _) => quote!(const { #holder::new(#fixed) }),
         (None, Some(first)) => quote!(#holder::new(#first)),
         (None, None) => quote!(::core::default::Default::default()),
      };
      quote!(#(#notes)* #seen static #ident: #holder<#inside> = #start;)
   }
}

pub fn expand(memory: &Memory) -> TokenStream {
   let places = memory.0.iter().map(Place::written);
   quote!(::std::thread_local! { #(#places)* })
}
