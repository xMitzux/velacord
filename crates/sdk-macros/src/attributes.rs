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

pub struct Given {
   attribute: &'static str,
   place:     Span,
   entries:   Vec<(Ident, Option<Expr>)>,
}

impl Given {
   pub fn read(
      attribute: &'static str,
      known: &[&str],
      attributes: &[Attribute],
      place: Span,
   ) -> syn::Result<Self> {
      let mut given = Self {
         attribute,
         place,
         entries: Vec::new(),
      };
      for written in attributes {
         if !written.path().is_ident(attribute) {
            continue;
         }
         written.parse_nested_meta(|entry| {
            let key = entry.path.require_ident()?;
            if known.iter().all(|name| key != name) {
               let known = known.join(", ");
               return Err(entry.error(format!("{attribute} knows {known}")));
            }
            if given.has(&key.to_string()) {
               return Err(entry.error(format!("{key} stands here twice")));
            }
            let value = match entry.input.peek(Token![=]) {
               true => Some(entry.value()?.parse()?),
               false => None,
            };
            given.entries.push((key.clone(), value));
            Ok(())
         })?;
      }
      Ok(given)
   }

   fn entry(&self, key: &str) -> Option<&(Ident, Option<Expr>)> {
      self.entries.iter().find(|(name, _)| name == key)
   }

   pub fn has(&self, key: &str) -> bool {
      self.entry(key).is_some()
   }

   pub fn value(&self, key: &str) -> Option<&Expr> {
      self.entry(key)?.1.as_ref()
   }

   pub fn text(&self, key: &str) -> syn::Result<Option<&LitStr>> {
      let Some(value) = self.value(key) else {
         return Ok(None);
      };
      if let Expr::Lit(ExprLit {
         lit: Lit::Str(text),
         ..
      }) = value
      {
         return Ok(Some(text));
      }
      Err(Error::new_spanned(
         value,
         format!("{key} needs a text in quotes"),
      ))
   }

   pub fn needed(&self, key: &str) -> Error {
      let attribute = self.attribute;
      Error::new(
         self.place,
         format!("#[{attribute}({key} = ...)] is missing"),
      )
   }

   pub fn needed_text(&self, key: &str) -> syn::Result<&LitStr> {
      self.text(key)?.ok_or_else(|| self.needed(key))
   }
}
