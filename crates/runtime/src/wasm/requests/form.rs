use crate::wasm::bindings::velacord::plugin::discord_write::UploadRequest;

pub(super) struct Form {
   pub(super) kind: String,
   pub(super) body: Vec<u8>,
}

struct Part<'request> {
   about: String,
   value: &'request [u8],
}

fn quotable(text: &str) -> Option<&str> {
   (!text.contains(['"', '\r', '\n'])).then_some(text)
}

fn parts(request: &UploadRequest) -> Option<Vec<Part<'_>>> {
   let mut parts = Vec::with_capacity(request.fields.len() + 1);
   for (name, value) in &request.fields {
      parts.push(Part {
         about: format!("name=\"{}\"", quotable(name)?),
         value: value.as_bytes(),
      });
   }
   let field = quotable(&request.file_field)?;
   let name = quotable(&request.file_name)?;
   let kind = quotable(&request.file_type)?;
   parts.push(Part {
      about: format!("name=\"{field}\"; filename=\"{name}\"\r\nContent-Type: {kind}"),
      value: &request.file,
   });
   Some(parts)
}

fn boundary(parts: &[Part<'_>]) -> Option<String> {
   let free = |boundary: &String| {
      let mark = boundary.as_bytes();
      !parts
         .iter()
         .any(|part| part.value.windows(mark.len()).any(|window| window == mark))
   };
   (0..=u16::MAX)
      .map(|number| format!("velacord-upload-{number:08x}"))
      .find(free)
}

impl Form {
   pub(super) fn of(request: &UploadRequest) -> Option<Self> {
      let parts = parts(request)?;
      let boundary = boundary(&parts)?;
      let mut body = Vec::with_capacity(request.file.len() + 512);
      for part in &parts {
         let head = format!(
            "--{boundary}\r\nContent-Disposition: form-data; {}\r\n\r\n",
            part.about
         );
         body.extend_from_slice(head.as_bytes());
         body.extend_from_slice(part.value);
         body.extend_from_slice(b"\r\n");
      }
      body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
      Some(Self {
         kind: format!("multipart/form-data; boundary={boundary}"),
         body,
      })
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn request(file: &[u8]) -> UploadRequest {
      UploadRequest {
         path:       "/upload".to_owned(),
         fields:     vec![("title".to_owned(), "Hello".to_owned())],
         file_field: "file".to_owned(),
         file_name:  "a.png".to_owned(),
         file_type:  "image/png".to_owned(),
         file:       file.to_vec(),
      }
   }

   #[test]
   fn fields_come_before_the_file() {
      let form = Form::of(&request(b"DATA")).unwrap();
      assert_eq!(
         form.kind,
         "multipart/form-data; boundary=velacord-upload-00000000"
      );
      let expected = [
         "--velacord-upload-00000000",
         "Content-Disposition: form-data; name=\"title\"",
         "",
         "Hello",
         "--velacord-upload-00000000",
         "Content-Disposition: form-data; name=\"file\"; filename=\"a.png\"",
         "Content-Type: image/png",
         "",
         "DATA",
         "--velacord-upload-00000000--",
         "",
      ];
      assert_eq!(String::from_utf8(form.body).unwrap(), expected.join("\r\n"));
   }

   #[test]
   fn a_mark_that_is_part_of_the_file_is_not_used() {
      let form = Form::of(&request(b"x velacord-upload-00000000 y")).unwrap();
      assert!(form.kind.ends_with("velacord-upload-00000001"));
   }

   #[test]
   fn names_cannot_add_lines_of_their_own() {
      for bad in ["a\"b", "a\r\nX: y"] {
         let mut named = request(b"");
         named.file_name = bad.to_owned();
         assert!(Form::of(&named).is_none());
         let mut field = request(b"");
         field.fields[0].0 = bad.to_owned();
         assert!(Form::of(&field).is_none());
      }
   }
}
