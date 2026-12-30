use crate::shared::until;

pub const LIMIT: usize = 64 << 20;
pub const WAIT_LIMIT_MS: i32 = 15_000;

const MOST_REDIRECTS: usize = 10;
const PRIVATE_HEADERS: [&str; 3] = ["authorization", "cookie", "proxy-authorization"];

#[derive(Debug, flub::Error)]
pub enum FetchTrouble {
   #[error("{url} doesn't start with http:// or https://")]
   NotHttp { url: String },
   #[error("{url} has to wait until Discord is up")]
   NotStarted { url: String },
   #[error("{url}: {message}")]
   Platform { url: String, message: String },
   #[error("{url} leads on to {to}, that's out of reach for this plugin")]
   Redirected { url: String, to: String },
   #[error("{url}: HTTP {status}")]
   Status { url: String, status: i32 },
   #[error("{url} holds over {LIMIT} bytes")]
   TooLarge { url: String },
}

pub type Headers = Vec<(String, String)>;

pub struct Request {
   pub method:    String,
   pub url:       String,
   pub headers:   Headers,
   pub body:      Option<Vec<u8>>,
   pub redirects: bool,
}

pub struct Response {
   pub body:    Vec<u8>,
   pub headers: Headers,
   pub status:  i32,
}

impl Response {
   #[must_use]
   pub const fn is_success(&self) -> bool {
      matches!(self.status, 200..=299)
   }

   fn header(&self, wanted: &str) -> Option<&str> {
      let mut headers = self.headers.iter();
      let found = headers.find(|(name, _)| name.eq_ignore_ascii_case(wanted));
      found.map(|(_, value)| value.trim())
   }
}

pub fn send(request: &Request) -> Result<Response, FetchTrouble> {
   let platform = crate::platform().ok_or_else(|| {
      let url = request.url.clone();
      FetchTrouble::NotStarted { url }
   });
   platform?.send(request)
}

pub fn get(url: &str) -> Result<Vec<u8>, FetchTrouble> {
   get_using(url, Vec::new())
}

pub fn get_using(url: &str, headers: Headers) -> Result<Vec<u8>, FetchTrouble> {
   let request = Request {
      method: "GET".to_owned(),
      url: url.to_owned(),
      headers,
      body: None,
      redirects: true,
   };
   let response = send(&request)?;
   if response.is_success() {
      return Ok(response.body);
   }
   Err(FetchTrouble::Status {
      status: response.status,
      url:    request.url,
   })
}

pub fn send_checked(
   mut request: Request,
   allowed: impl Fn(&str) -> bool,
) -> Result<Response, FetchTrouble> {
   request.redirects = false;
   for _ in 0..=MOST_REDIRECTS {
      let response = send(&request)?;
      let forgets_body = match response.status {
         301 | 302 => request.method == "POST",
         303 => true,
         307 | 308 => false,
         _ => return Ok(response),
      };
      let Some(to) = response.header("location") else {
         return Ok(response);
      };
      let to = resolve(&request.url, to);
      let (old, new) = (Address::of(&request.url), Address::of(&to));
      if !allowed(&to) || (old.is_secure() && !new.is_secure()) {
         return Err(FetchTrouble::Redirected {
            url: request.url,
            to,
         });
      }
      if !old.same_place(&new) {
         let private = |name: &str| {
            let mut headers = PRIVATE_HEADERS.iter();
            headers.any(|header| header.eq_ignore_ascii_case(name))
         };
         request.headers.retain(|(name, _)| !private(name));
      }
      if forgets_body {
         request.method = "GET".to_owned();
         request.body = None;
      }
      request.url = to;
   }
   Err(FetchTrouble::Platform {
      message: format!("it was sent on more than {MOST_REDIRECTS} times"),
      url:     request.url,
   })
}

struct Address<'a> {
   scheme: Option<&'a str>,
   host:   &'a str,
   path:   &'a str,
   query:  &'a str,
}

impl<'a> Address<'a> {
   fn of(url: &'a str) -> Self {
      let (scheme, rest) = match url.split_once("://") {
         Some((scheme, rest)) => (Some(scheme), rest),
         None => (None, url),
      };
      let rest = until(rest, &['#']);
      let place = until(rest, &['?']);
      let host = until(place, &['/']);
      Self {
         scheme,
         host,
         path: &place[host.len()..],
         query: &rest[place.len()..],
      }
   }

   fn is_secure(&self) -> bool {
      self.scheme == Some("https")
   }

   fn same_place(&self, other: &Self) -> bool {
      let scheme = |address: &Self| address.scheme.unwrap_or_default().to_ascii_lowercase();
      scheme(self) == scheme(other) && self.host.eq_ignore_ascii_case(other.host)
   }
}

pub(crate) fn resolve(base: &str, to: &str) -> String {
   if to.starts_with("https://") || to.starts_with("http://") {
      return to.to_owned();
   }
   let Address {
      scheme,
      host,
      path,
      query,
   } = Address::of(base);
   let scheme = scheme.unwrap_or("https");
   if let Some(elsewhere) = to.strip_prefix("//") {
      return format!("{scheme}://{elsewhere}");
   }
   let kept = match to.chars().next() {
      Some('/') => String::new(),
      Some('?') => path.to_owned(),
      Some('#') | None => format!("{path}{query}"),
      Some(_) => {
         let folder = path.rfind('/').map_or("/", |end| &path[..=end]);
         folder.to_owned()
      },
   };
   format!("{scheme}://{host}{kept}{to}")
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn redirects_resolve_like_links() {
      let page = "https://shop.example/catalog/list?page=2#top";
      for (to, expected) in [
         ("http://other.example/", "http://other.example/"),
         ("//cdn.example/x.png", "https://cdn.example/x.png"),
         ("/cart?step=1", "https://shop.example/cart?step=1"),
         ("item.html", "https://shop.example/catalog/item.html"),
         ("?page=3", "https://shop.example/catalog/list?page=3"),
         ("#end", "https://shop.example/catalog/list?page=2#end"),
         ("", "https://shop.example/catalog/list?page=2"),
      ] {
         assert_eq!(resolve(page, to), expected);
      }
      assert_eq!(
         resolve("http://[::1]:80?next=/a/b", "c"),
         "http://[::1]:80/c"
      );
   }

   #[test]
   fn a_place_is_its_scheme_and_host() {
      let same = |one, two| Address::of(one).same_place(&Address::of(two));
      assert!(same("https://A.b/x", "https://a.b?y"));
      assert!(!same("https://a.b", "http://a.b"));
      assert!(!same("https://a.b", "https://a.b:444"));
      assert!(!same("https://a.b", "https://b.a.b"));
   }
}
