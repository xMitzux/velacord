use std::{
   io::{
      self,
      BufRead,
      Write,
   },
   iter,
};

use super::Reply;

const MOST_OF_A_BODY: usize = 4 << 20;

#[derive(Default)]
pub struct Request {
   headers:    Vec<(String, String)>,
   pub body:   Vec<u8>,
   pub accept: String,
   pub query:  String,
   pub path:   String,
   pub method: String,
}

impl Request {
   pub(super) fn read(from: &mut impl BufRead) -> io::Result<Self> {
      let Some(first) = line(from)? else {
         return Err(io::ErrorKind::UnexpectedEof.into());
      };
      let mut words = first.split_whitespace();
      let method = words.next().unwrap_or_default();
      let address = words.next().unwrap_or("/");
      let (path, query) = address.split_once('?').unwrap_or((address, ""));
      let mut request = Self {
         method: method.to_owned(),
         path: path.to_owned(),
         query: query.to_owned(),
         ..Self::default()
      };
      while let Some(line) = line(from)?.filter(|line| !line.is_empty()) {
         if let Some((name, value)) = line.split_once(':') {
            let (name, value) = (name.trim(), value.trim());
            request.headers.push((name.to_owned(), value.to_owned()));
         }
      }
      let size = request.header("content-length");
      let size = size.and_then(|size| size.parse().ok());
      request.body = vec![0; size.unwrap_or(0).min(MOST_OF_A_BODY)];
      from.read_exact(&mut request.body)?;
      let accept = request.header("accept").unwrap_or_default();
      request.accept = accept.to_owned();
      Ok(request)
   }

   pub(super) fn header(&self, name: &str) -> Option<&str> {
      let mut newest_first = self.headers.iter().rev();
      let (_, value) = newest_first.find(|(given, _)| given.eq_ignore_ascii_case(name))?;
      Some(value)
   }

   #[cfg(test)]
   pub(super) fn with(query: &str, headers: &[(&str, &str)]) -> Self {
      let headers = headers.iter();
      let headers = headers.map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
      Self {
         query: query.to_owned(),
         headers: headers.collect(),
         ..Self::default()
      }
   }
}

fn line(from: &mut impl BufRead) -> io::Result<Option<String>> {
   let mut line = String::new();
   if from.read_line(&mut line)? == 0 {
      return Ok(None);
   }
   line.truncate(line.trim_end_matches(['\r', '\n']).len());
   Ok(Some(line))
}

pub(super) fn answer(
   to: &mut impl Write,
   (status, kind, body): &Reply,
   cookie: Option<&str>,
) -> io::Result<()> {
   write!(
      to,
      "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nCache-Control: no-store\r\n"
   )?;
   if let Some(cookie) = cookie {
      write!(to, "Set-Cookie: {cookie}\r\n")?;
   }
   write!(
      to,
      "Content-Length: {}\r\nConnection: close\r\n\r\n",
      body.len()
   )?;
   to.write_all(body)
}

pub(crate) fn undo_percent(raw: &str) -> String {
   let mut rest = raw.as_bytes();
   let decoded = iter::from_fn(|| {
      let (&first, after) = rest.split_first()?;
      rest = after;
      match first {
         b'+' => Some(b' '),
         b'%' => {
            let digits = after.first_chunk().and_then(|&[high, low]| hex(high, low));
            if digits.is_some() {
               rest = &after[2..];
            }
            digits.or(Some(first))
         },
         _ => Some(first),
      }
   });
   String::from_utf8_lossy(&decoded.collect::<Vec<_>>()).into_owned()
}

fn hex(high: u8, low: u8) -> Option<u8> {
   let digit = |digit: u8| char::from(digit).to_digit(16);
   u8::try_from(digit(high)? << 4 | digit(low)?).ok()
}

#[must_use]
pub fn value_in_query(query: &str, key: &str) -> Option<String> {
   let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
   let (_, value) = pairs.find(|(name, _)| *name == key)?;
   Some(undo_percent(value))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn a_request_is_read_with_its_headers_and_body() {
      let mut sent = &b"POST /eval?a=1?b HTTP/1.1\r\nHost : x\r\nHOST: y\r\nno header\r\n\
         accept:text/html\r\nContent-Length: 3\r\n\r\nabcd"[..];
      let request = Request::read(&mut sent).unwrap();
      assert_eq!(request.method, "POST");
      assert_eq!([&*request.path, &*request.query], ["/eval", "a=1?b"]);
      assert_eq!(request.header("host"), Some("y"));
      assert_eq!(request.accept, "text/html");
      assert_eq!(request.body, b"abc");
      assert_eq!(sent, b"d");
      assert!(Request::read(&mut &b""[..]).is_err());
      assert!(Request::read(&mut &b"GET / x\ncontent-length: 1\n\n"[..]).is_err());
      let short = Request::read(&mut &b"GET\n"[..]).unwrap();
      assert_eq!([&*short.method, &*short.path], ["GET", "/"]);
   }

   #[test]
   fn an_answer_is_written_with_its_cookie() {
      let mut sent = Vec::new();
      let reply = ("200 OK", "text/plain", b"hi".to_vec());
      answer(&mut sent, &reply, Some("a=b")).unwrap();
      let sent = String::from_utf8(sent).unwrap();
      let head = "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\n";
      let rest = "Set-Cookie: a=b\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi";
      assert_eq!(sent, format!("{head}{rest}"));
   }

   #[test]
   fn escaped_text_is_read() {
      let cases = [
         ("silent-typing", "silent-typing"),
         ("my%20plugin", "my plugin"),
         ("a+b%2Bc", "a b+c"),
         ("50%", "50%"),
         ("%4", "%4"),
         ("%zz%C3%A4", "%zzä"),
      ];
      for (raw, plain) in cases {
         assert_eq!(undo_percent(raw), plain);
      }
      assert_eq!(value_in_query("a&b=1&b=2", "b").as_deref(), Some("1"));
      assert_eq!(value_in_query("a&b=1", "a"), None);
   }
}
