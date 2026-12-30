#[cfg(unix)] pub mod curl;
#[cfg(windows)] mod winhttp;

#[cfg(unix)] use curl as backend;
use phoenix_runtime::fetch::{
   FetchTrouble,
   Request,
   Response,
};
#[cfg(windows)] use winhttp as backend;

pub fn send(request: &Request) -> Result<Response, FetchTrouble> {
   let breaks_out = |text: &str| text.contains(['\r', '\n', '\0']);
   let mut headers = request.headers.iter();
   if let Some((name, _)) = headers.find(|(name, value)| breaks_out(name) || breaks_out(value)) {
      return Err(FetchTrouble::Platform {
         url:     request.url.clone(),
         message: format!("no line breaks or zero bytes allowed in header {name}"),
      });
   }
   backend::exchange(request).map_err(|trouble| trouble.at(&request.url))
}

enum Trouble {
   NotHttp,
   TooLarge,
   Other(String),
}

impl Trouble {
   fn at(self, url: &str) -> FetchTrouble {
      let url = url.to_owned();
      match self {
         Self::NotHttp => FetchTrouble::NotHttp { url },
         Self::TooLarge => FetchTrouble::TooLarge { url },
         Self::Other(message) => FetchTrouble::Platform { url, message },
      }
   }
}

#[cfg(test)]
mod tests {
   use std::{
      io::{
         Read as _,
         Write as _,
      },
      net::TcpListener,
      thread::{
         self,
         JoinHandle,
      },
   };

   use super::*;

   fn is_whole(asked: &str) -> bool {
      let Some((head, body)) = asked.split_once("\r\n\r\n") else {
         return false;
      };
      let mut lines = head.lines();
      let size = lines.find_map(|line| line.strip_prefix("Content-Length: "));
      body.len() >= size.map_or(0, |size| size.parse().unwrap())
   }

   fn answering(answer: &'static str) -> (String, JoinHandle<String>) {
      let listener = TcpListener::bind("127.0.0.1:0").unwrap();
      let url = format!("http://{}/place?one=1", listener.local_addr().unwrap());
      let serve = move || {
         let (mut stream, _) = listener.accept().unwrap();
         let mut asked = String::new();
         let mut part = [0; 4096];
         while !is_whole(&asked) {
            let read = stream.read(&mut part).unwrap();
            asked.push_str(std::str::from_utf8(&part[..read]).unwrap());
         }
         stream.write_all(answer.as_bytes()).unwrap();
         asked
      };
      (url, thread::spawn(serve))
   }

   fn request(method: &str, url: String) -> Request {
      Request {
         method: method.to_owned(),
         url,
         headers: vec![("X-Own".to_owned(), "a value".to_owned())],
         body: None,
         redirects: false,
      }
   }

   #[test]
   fn a_request_goes_out_and_its_answer_comes_back() {
      let (url, asked) = answering(
         "HTTP/1.1 207 Fine\r\nContent-Length: 6\r\nX-Two:  b: c \r\nConnection: \
          close\r\n\r\nanswer",
      );
      let sent = Request {
         body: Some(b"the body".to_vec()),
         ..request("PATCH", url)
      };
      let response = send(&sent).unwrap();
      assert_eq!((response.status, &response.body[..]), (207, &b"answer"[..]));
      let own = ("X-Two".to_owned(), "b: c".to_owned());
      assert!(response.headers.contains(&own), "{:?}", response.headers);
      let asked = asked.join().unwrap();
      assert!(
         asked.starts_with("PATCH /place?one=1 HTTP/1.1\r\n"),
         "{asked}"
      );
      assert!(asked.contains("X-Own: a value\r\n"), "{asked}");
      assert!(asked.contains("User-Agent: Velacord\r\n"), "{asked}");
      assert!(asked.ends_with("\r\n\r\nthe body"), "{asked}");
   }

   #[test]
   fn a_redirect_is_handed_back_if_nobody_wants_to_follow() {
      let (url, asked) = answering(
         "HTTP/1.1 302 Found\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: \
          close\r\n\r\n",
      );
      let response = send(&request("GET", url)).unwrap();
      assert_eq!((response.status, response.body.len()), (302, 0));
      asked.join().unwrap();
   }

   #[test]
   fn what_is_no_web_address_is_refused() {
      for url in ["ftp://example.com/", "file:///a", "nothing"] {
         let refused = send(&request("GET", url.to_owned()));
         assert!(
            matches!(refused, Err(FetchTrouble::NotHttp { .. })),
            "{url}"
         );
      }
   }

   #[test]
   fn headers_can_not_break_out_of_their_line() {
      for text in ["a\r\nCookie: b", "a\nCookie: b", "a\rCookie: b", "a\0b"] {
         let mut sent = request("GET", "https://example.com/".to_owned());
         sent.headers[0].1 = text.to_owned();
         let err = send(&sent).err().unwrap().to_string();
         assert!(
            err.contains("no line breaks or zero bytes allowed in header X-Own"),
            "{text:?}: {err}"
         );
      }
   }
}
