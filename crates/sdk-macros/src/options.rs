use proc_macro2::Span;
use syn::{
   Attribute,
   Error,
   Expr,
   ExprLit,
   Ident,
   Lit,
   LitStr,
   Token,
};

pub struct Options {
   attribute: &'static str,
   place:     Span,
   given:     Vec<(Ident, Option<Expr>)>,
}

impl Options {
   pub fn read(
      attribute: &'static str,
      known: &[&str],
      attrs: &[Attribute],
      place: Span,
   ) -> syn::Result<Self> {
      let mut given: Vec<(Ident, Option<Expr>)> = Vec::new();
      for attr in attrs.iter().filter(|attr| attr.path().is_ident(attribute)) {
         attr.parse_nested_meta(|meta| {
            let key = meta.path.require_ident()?.clone();
            if !known.iter().any(|name| key == name) {
               return Err(meta.error(format!("{attribute} takes {}", known.join(", "))));
            }
            if given.iter().any(|(earlier, _)| *earlier == key) {
               return Err(meta.error(format!("{key} is there twice")));
            }
            let value = if meta.input.peek(Token![=]) {
               Some(meta.value()?.parse()?)
            } else {
               None
            };
            given.push((key, value));
            Ok(())
         })?;
      }
      Ok(Self {
         attribute,
         place,
         given,
      })
   }

   pub fn has(&self, key: &str) -> bool {
      self.given.iter().any(|(given, _)| given == key)
   }

   pub fn value(&self, key: &str) -> Option<&Expr> {
      self
         .given
         .iter()
         .find(|(given, _)| given == key)?
         .1
         .as_ref()
   }

   pub fn text(&self, key: &str) -> syn::Result<Option<&LitStr>> {
      match self.value(key) {
         None => Ok(None),
         Some(Expr::Lit(ExprLit {
            lit: Lit::Str(text),
            ..
         })) => Ok(Some(text)),
         Some(other) => {
            Err(Error::new_spanned(
               other,
               format!("{key} is a text in quotes"),
            ))
         },
      }
   }

   pub fn needed_text(&self, key: &str) -> syn::Result<&LitStr> {
      self.text(key)?.ok_or_else(|| self.missing(key))
   }

   pub fn missing(&self, key: &str) -> Error {
      Error::new(
         self.place,
         format!("add #[{}({key} = ...)]", self.attribute),
      )
   }
}
