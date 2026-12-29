use std::{
   collections::HashMap,
   sync::Arc,
};

const DEEPEST: usize = 32;
const MOST_KEPT: usize = 64;
const MOST_WORDS: usize = 1 << 16;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Field {
   pub(super) name:   String,
   pub(super) needed: bool,
   pub(super) form:   Form,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Form {
   Text,
   Truth,
   Number,
   Unsigned(usize),
   Signed(usize),
   Tree,
   Maybe(Box<Self>),
   List(Box<Self>),
   Named(Box<Self>),
   Word(Vec<String>),
   Object(Vec<Field>),
}

struct Reader<'t>(&'t str);

impl Reader<'_> {
   fn sign(&mut self) -> Option<char> {
      let mut signs = self.0.chars();
      let sign = signs.next()?;
      self.0 = signs.as_str();
      Some(sign)
   }

   fn number(&mut self, end: char) -> Option<usize> {
      let (digits, rest) = self.0.split_once(end)?;
      self.0 = rest;
      let plain = digits.bytes().all(|byte| byte.is_ascii_digit());
      digits.parse().ok().filter(|_| plain)
   }

   fn word(&mut self) -> Option<String> {
      let length = self.number(':')?;
      let (word, rest) = self.0.split_at_checked(length)?;
      self.0 = rest;
      Some(word.to_owned())
   }

   fn field(&mut self, levels: usize) -> Option<Field> {
      let needed = match self.sign()? {
         '!' => true,
         '~' => false,
         _ => return None,
      };
      Some(Field {
         name: self.word()?,
         needed,
         form: self.form(levels)?,
      })
   }

   fn form(&mut self, levels: usize) -> Option<Form> {
      let levels = levels.checked_sub(1)?;
      Some(match self.sign()? {
         's' => Form::Text,
         'b' => Form::Truth,
         'f' => Form::Number,
         'B' => Form::Unsigned(1),
         'H' => Form::Unsigned(2),
         'I' => Form::Unsigned(4),
         'Q' => Form::Unsigned(8),
         'c' => Form::Signed(1),
         'h' => Form::Signed(2),
         'i' => Form::Signed(4),
         'q' => Form::Signed(8),
         'j' => Form::Tree,
         '?' => Form::Maybe(self.form(levels)?.into()),
         '[' => Form::List(self.form(levels)?.into()),
         '{' => Form::Named(self.form(levels)?.into()),
         'e' => {
            let count = self.number(';').filter(|&count| count <= MOST_WORDS)?;
            Form::Word((0..count).map(|_| self.word()).collect::<Option<_>>()?)
         },
         'o' => {
            let count = self.number(';')?;
            let fields = (0..count).map(|_| self.field(levels));
            Form::Object(fields.collect::<Option<_>>()?)
         },
         _ => return None,
      })
   }
}

impl Form {
   pub(super) fn read(shape: &str) -> Option<Self> {
      let mut reader = Reader(shape);
      let form = reader.form(DEEPEST)?;
      reader.0.is_empty().then_some(form)
   }
}

#[derive(Default)]
pub(crate) struct Shapes(HashMap<String, Option<Arc<Form>>>);

impl Shapes {
   pub(super) fn form(&mut self, shape: &str, broken: impl FnOnce()) -> Option<Arc<Form>> {
      if let Some(known) = self.0.get(shape) {
         return known.clone();
      }
      let form = Form::read(shape).map(Arc::new);
      if form.is_none() {
         broken();
      }
      if self.0.len() == MOST_KEPT {
         self.0.clear();
      }
      self.0.insert(shape.to_owned(), form.clone());
      form
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn field(name: &str, needed: bool, form: Form) -> Field {
      Field {
         name: name.to_owned(),
         needed,
         form,
      }
   }

   #[test]
   fn every_sign_has_its_form() {
      for (shape, form) in [
         ("s", Form::Text),
         ("b", Form::Truth),
         ("f", Form::Number),
         ("B", Form::Unsigned(1)),
         ("H", Form::Unsigned(2)),
         ("I", Form::Unsigned(4)),
         ("Q", Form::Unsigned(8)),
         ("c", Form::Signed(1)),
         ("h", Form::Signed(2)),
         ("i", Form::Signed(4)),
         ("q", Form::Signed(8)),
         ("j", Form::Tree),
         ("?s", Form::Maybe(Form::Text.into())),
         ("[s", Form::List(Form::Text.into())),
         ("{s", Form::Named(Form::Text.into())),
         (
            "e2;1:a3:\u{e4}b",
            Form::Word(vec!["a".to_owned(), "\u{e4}b".to_owned()]),
         ),
         ("o0;", Form::Object(Vec::new())),
      ] {
         assert_eq!(Form::read(shape), Some(form), "{shape}");
      }
   }

   #[test]
   fn an_object_names_its_fields() {
      let person = Form::read("o4;!2:idQ!4:names~3:botb!6:avatar?s");
      assert_eq!(
         person,
         Some(Form::Object(vec![
            field("id", true, Form::Unsigned(8)),
            field("name", true, Form::Text),
            field("bot", false, Form::Truth),
            field("avatar", true, Form::Maybe(Form::Text.into())),
         ]))
      );
      let odd = Form::read("o1;!4:!2:;s");
      assert_eq!(
         odd,
         Some(Form::Object(vec![field("!2:;", true, Form::Text)]))
      );
   }

   #[test]
   fn broken_shapes_are_no_shapes() {
      for shape in [
         "",
         "x",
         "ss",
         "?",
         "[",
         "{",
         " s",
         "s ",
         "e",
         "e;",
         "e1;",
         "e1;1a",
         "e1;2:a",
         "e-1;",
         "e+1;1:a",
         "e1;1:\u{e4}",
         "e65537;",
         "o",
         "o1;",
         "o1;2:ids",
         "o1;!2:id",
         "o1;!3:id",
         "o1;?2:ids",
         "o2;!2:ids",
         "o1;!2:idss",
         "o99999999999999999999;",
      ] {
         assert_eq!(Form::read(shape), None, "{shape:?}");
      }
   }

   #[test]
   fn a_shape_only_goes_so_deep() {
      let nested = |levels: usize| format!("{}s", "[".repeat(levels - 1));
      assert!(Form::read(&nested(32)).is_some());
      assert!(Form::read(&nested(33)).is_none());
      assert!(Form::read(&"[".repeat(1 << 20)).is_none());
   }

   #[test]
   fn a_shape_is_read_once_and_only_a_few_are_kept() {
      let mut shapes = Shapes::default();
      let first = shapes.form("[s", || panic!("not broken")).unwrap();
      let again = shapes.form("[s", || panic!("not broken")).unwrap();
      assert!(Arc::ptr_eq(&first, &again));

      let mut told = 0;
      for _ in 0..3 {
         assert!(shapes.form("nothing", || told += 1).is_none());
      }
      assert_eq!(told, 1, "a broken shape is only told once");

      for number in 0..200 {
         shapes.form(&format!("e1;3:{number:03}"), || ());
         assert!(shapes.0.len() <= MOST_KEPT);
      }
   }
}
