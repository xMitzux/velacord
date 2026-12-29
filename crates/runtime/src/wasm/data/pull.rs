use serde_json::Value as Json;

use super::{
   doc::Entity,
   path::Ways,
   shape::{
      Field,
      Form,
   },
   snowflake,
   way::Spot,
   whole,
};

const USUAL_SIZE: usize = 256;

#[derive(Default)]
struct Writer {
   bytes: Vec<u8>,
   trees: Ways,
}

fn count(number: usize) -> Option<[u8; 4]> {
   u32::try_from(number).ok().map(u32::to_le_bytes)
}

impl Writer {
   fn text(&mut self, text: &str) -> Option<()> {
      self.bytes.extend_from_slice(&count(text.len())?);
      self.bytes.extend_from_slice(text.as_bytes());
      Some(())
   }

   fn attempt(&mut self, write: impl FnOnce(&mut Self) -> Option<()>) -> bool {
      let (bytes, trees) = (self.bytes.len(), self.trees.len());
      let fits = write(self).is_some();
      if !fits {
         self.bytes.truncate(bytes);
         self.trees.truncate(trees);
      }
      fits
   }

   fn maybe(&mut self, form: &Form, json: Option<&Json>, spot: &Spot<'_>) {
      let there = json.is_some_and(|json| {
         self.attempt(|writer| {
            writer.bytes.push(1);
            writer.write(form, json, spot)
         })
      });
      if !there {
         self.bytes.push(0);
      }
   }

   fn counted(&mut self, write: impl FnOnce(&mut Self) -> usize) -> Option<()> {
      let start = self.bytes.len();
      self.bytes.extend_from_slice(&[0; 4]);
      let written = count(write(self))?;
      self.bytes[start..start + 4].copy_from_slice(&written);
      Some(())
   }

   fn field(&mut self, field: &Field, json: Option<&Json>, spot: &Spot<'_>) -> Option<()> {
      match (&field.form, json) {
         (form, json) if !field.needed => self.maybe(form, json, spot),
         (Form::Maybe(form), json) => self.maybe(form, json.filter(|json| !json.is_null()), spot),
         (form, json) => self.write(form, json?, spot)?,
      }
      Some(())
   }

   fn write(&mut self, form: &Form, json: &Json, spot: &Spot<'_>) -> Option<()> {
      match form {
         Form::Text => self.text(json.as_str()?)?,
         Form::Truth => self.bytes.push(json.as_bool()?.into()),
         Form::Number => self.bytes.extend_from_slice(&json.as_f64()?.to_le_bytes()),
         &Form::Unsigned(size) => {
            let bytes = snowflake(json)?.to_le_bytes();
            let (kept, rest) = bytes.split_at(size);
            rest.iter().all(|byte| *byte == 0).then_some(())?;
            self.bytes.extend_from_slice(kept);
         },
         &Form::Signed(size) => {
            let number = whole(json)?;
            let unused = 64 - 8 * size;
            (number << unused >> unused == number).then_some(())?;
            self.bytes.extend_from_slice(&number.to_le_bytes()[..size]);
         },
         Form::Tree => {
            self.bytes.extend_from_slice(&count(self.trees.len())?);
            self.trees.push(spot.way());
         },
         Form::Maybe(form) => self.maybe(form, Some(json).filter(|json| !json.is_null()), spot),
         Form::List(form) => {
            let items = json.as_array().into_iter().flatten().enumerate();
            self.counted(|writer| {
               items
                  .filter(|(at, item)| {
                     writer.attempt(|writer| writer.write(form, item, &spot.item(*at)))
                  })
                  .count()
            })?;
         },
         Form::Named(form) => {
            let fields = json.as_object().into_iter().flatten();
            self.counted(|writer| {
               fields
                  .filter(|(name, value)| {
                     writer.attempt(|writer| {
                        writer.text(name)?;
                        writer.write(form, value, &spot.field(name))
                     })
                  })
                  .count()
            })?;
         },
         Form::Word(words) => {
            let word = json.as_str()?;
            let at = words.iter().position(|known| known == word)?;
            let at = u16::try_from(at).ok()?;
            self.bytes.extend_from_slice(&at.to_le_bytes());
         },
         Form::Object(fields) => {
            let object = json.as_object()?;
            for field in fields {
               let name = &*field.name;
               self.field(field, object.get(name), &spot.field(name))?;
            }
         },
      }
      Some(())
   }
}

impl Entity {
   pub(super) fn pull(&self, form: &Form) -> Option<(Vec<u8>, Vec<Self>)> {
      let Writer { bytes, trees } = self.read(|json| {
         let mut writer = Writer {
            bytes: Vec::with_capacity(USUAL_SIZE),
            ..Writer::default()
         };
         writer.write(form, json, &Spot::start(self.way().cloned()))?;
         Some(writer)
      })?;
      Some((bytes, trees.into_iter().map(|way| self.with(way)).collect()))
   }
}

#[cfg(test)]
mod tests {
   use serde_json::json;

   use super::*;

   fn pulled(shape: &str, json: Json) -> Option<(Vec<u8>, Vec<String>)> {
      let form = Form::read(shape).expect("a readable shape");
      let (bytes, trees) = Entity::owned(json).pull(&form)?;
      let trees = trees.iter().map(|tree| tree.text().unwrap());
      Some((bytes, trees.collect()))
   }

   fn bytes(shape: &str, json: Json) -> Option<Vec<u8>> {
      let (bytes, trees) = pulled(shape, json)?;
      assert!(trees.is_empty());
      Some(bytes)
   }

   fn is(shape: &str, json: Json, parts: &[&[u8]]) {
      let shown = json.to_string();
      assert_eq!(
         bytes(shape, json),
         Some(parts.concat()),
         "{shape} on {shown}"
      );
   }

   fn does_not_fit(shape: &str, values: impl IntoIterator<Item = Json>) {
      for json in values {
         let shown = json.to_string();
         assert_eq!(bytes(shape, json), None, "{shape} on {shown}");
      }
   }

   #[test]
   fn text_truth_and_numbers() {
      is("s", json!("h\u{e4}"), &[
         &[3, 0, 0, 0],
         "h\u{e4}".as_bytes(),
      ]);
      is("s", json!(""), &[&[0; 4]]);
      does_not_fit("s", [json!(1), json!(null), json!(["a"])]);
      is("b", json!(true), &[&[1]]);
      is("b", json!(false), &[&[0]]);
      does_not_fit("b", [json!(1), json!("true"), json!(null)]);
      is("f", json!(1.5), &[&1.5_f64.to_le_bytes()]);
      is("f", json!(-2), &[&(-2.0_f64).to_le_bytes()]);
      does_not_fit("f", [json!("1.5"), json!(null)]);
   }

   #[test]
   fn whole_numbers_come_as_numbers_and_as_text_and_have_to_fit() {
      is("B", json!(255), &[&[255]]);
      is("H", json!("258"), &[&[2, 1]]);
      is("I", json!(u32::MAX), &[&[255; 4]]);
      is("Q", json!("18446744073709551615"), &[&[255; 8]]);
      does_not_fit("B", [
         json!(256),
         json!("256"),
         json!(-1),
         json!(1.0),
         json!("x"),
      ]);
      does_not_fit("H", [json!(65_536)]);
      does_not_fit("I", [json!(1_u64 << 32)]);
      does_not_fit("Q", [json!(-1), json!(true), json!(null)]);

      is("c", json!(-128), &[&[128]]);
      is("c", json!("127"), &[&[127]]);
      is("h", json!(-2), &[&[254, 255]]);
      is("i", json!(i32::MIN), &[&i32::MIN.to_le_bytes()]);
      is("q", json!("-5"), &[&(-5_i64).to_le_bytes()]);
      is("q", json!(i64::MIN), &[&i64::MIN.to_le_bytes()]);
      does_not_fit("c", [json!(128), json!(-129), json!("1.5")]);
      does_not_fit("h", [json!(32_768)]);
      does_not_fit("i", [json!(1_i64 << 31)]);
      does_not_fit("q", [json!(u64::MAX), json!(null)]);
   }

   #[test]
   fn what_may_be_missing_never_spoils_the_rest() {
      is("?B", json!(5), &[&[1, 5]]);
      for json in [json!(null), json!("x"), json!(256), json!([])] {
         is("?B", json, &[&[0]]);
      }
      is("??B", json!(null), &[&[0]]);
      is("?[B", json!("no list"), &[&[1], &[0; 4]]);
      is("?o1;!1:aB", json!({ "a": 300 }), &[&[0]]);
   }

   #[test]
   fn a_list_leaves_out_what_does_not_fit() {
      is("[B", json!([1, 300, "2", null, 3]), &[&[3, 0, 0, 0], &[
         1, 2, 3,
      ]]);
      is("[?B", json!([1, null]), &[&[2, 0, 0, 0], &[1, 1, 0]]);
      for json in [json!([]), json!({}), json!(null), json!("text")] {
         is("[s", json, &[&[0; 4]]);
      }
      is("[[B", json!([[1], 5, [2, 3]]), &[
         &[3, 0, 0, 0],
         &[1, 0, 0, 0, 1],
         &[0, 0, 0, 0],
         &[2, 0, 0, 0, 2, 3],
      ]);
   }

   #[test]
   fn an_item_that_breaks_late_leaves_no_bytes_and_no_trees() {
      let list = json!([
         { "a": "first", "t": 1, "n": 1 },
         { "a": "broken", "t": 2, "n": "x" },
         { "a": "last", "t": 3, "n": 3 },
      ]);
      let (bytes, trees) = pulled("[o3;!1:as!1:tj!1:nB", list).unwrap();
      let expected: [&[u8]; 9] = [
         &[2, 0, 0, 0],
         &[5, 0, 0, 0],
         b"first",
         &[0, 0, 0, 0],
         &[1],
         &[4, 0, 0, 0],
         b"last",
         &[1, 0, 0, 0],
         &[3],
      ];
      assert_eq!(bytes, expected.concat());
      assert_eq!(trees, ["1", "3"]);
   }

   #[test]
   fn an_object_with_free_names_keeps_what_fits() {
      let json = json!({ "a": 1, "bad": "x", "c": 3 });
      is("{B", json, &[
         &[2, 0, 0, 0],
         &[1, 0, 0, 0],
         b"a",
         &[1],
         &[1, 0, 0, 0],
         b"c",
         &[3],
      ]);
      is("{B", json!([1]), &[&[0; 4]]);
      is("{B", json!(null), &[&[0; 4]]);
   }

   #[test]
   fn a_word_becomes_its_number() {
      let shape = "e3;4:idle3:dnd0:";
      is(shape, json!("idle"), &[&[0, 0]]);
      is(shape, json!("dnd"), &[&[1, 0]]);
      is(shape, json!(""), &[&[2, 0]]);
      does_not_fit(shape, [json!("Idle"), json!(0), json!(null)]);
   }

   #[test]
   fn an_object_needs_what_is_marked_and_forgives_the_rest() {
      let shape = "o4;!2:idQ!4:names~3:botb!6:avatar?s";
      let id = 7_u64.to_le_bytes();
      let name: &[u8] = &[2, 0, 0, 0, b'm', b'i'];
      is(shape, json!({ "id": "7", "name": "mi" }), &[
         &id,
         name,
         &[0],
         &[0],
      ]);
      is(
         shape,
         json!({ "id": 7, "name": "mi", "bot": true, "avatar": "a", "more": 1 }),
         &[&id, name, &[1, 1], &[1, 1, 0, 0, 0, b'a']],
      );
      is(
         shape,
         json!({ "id": 7, "name": "mi", "bot": "yes", "avatar": 5 }),
         &[&id, name, &[0], &[0]],
      );
      does_not_fit(shape, [
         json!({ "name": "mi" }),
         json!({ "id": 7, "name": null }),
         json!([]),
         json!(null),
      ]);
      is("o1;~1:a?B", json!({ "a": null }), &[&[1, 0]]);
      is("o1;~1:a?B", json!({}), &[&[0]]);
      is("o1;!1:a[B", json!({ "a": null }), &[&[0; 4]]);
      does_not_fit("o1;!1:a[B", [json!({})]);
      is("o0;", json!({ "a": 1 }), &[]);
   }

   #[test]
   fn trees_point_into_the_same_data() {
      let root = Entity::owned(json!({ "list": [{ "x": 1 }, { "x": null }], "n": null }));
      let form = Form::read("o3;!4:list[o1;!1:xj!1:nj~1:gj").unwrap();
      let (bytes, trees) = root.pull(&form).unwrap();
      let numbers: [&[u8]; 5] = [&[2, 0, 0, 0], &[0; 4], &[1, 0, 0, 0], &[2, 0, 0, 0], &[0]];
      assert_eq!(bytes, numbers.concat());
      trees[1].put("", json!("new")).unwrap();
      assert_eq!(
         root.at("list/1/x").unwrap().text().as_deref(),
         Some("\"new\"")
      );

      let inner = root.at("list/0").unwrap();
      let (_, below) = inner.pull(&Form::read("o1;!1:xj").unwrap()).unwrap();
      assert_eq!(
         below[0].text().as_deref(),
         Some("1"),
         "the way starts at the handle"
      );
      assert_eq!(pulled("?j", json!(null)), Some((vec![0], Vec::new())));
      assert_eq!(
         pulled("j", json!(null)),
         Some((vec![0; 4], vec!["null".to_owned()]))
      );
   }

   #[test]
   fn a_handle_whose_data_is_gone_gives_nothing() {
      let root = Entity::owned(json!({ "a": 1 }));
      let inner = root.at("a").unwrap();
      root.cut("a").unwrap();
      assert!(inner.pull(&Form::Tree).is_none());
   }
}
