pub const LIMIT: usize = 64 << 20;
pub const TIMEOUT_MS: i32 = 15_000;

const MOST_REDIRECTS: usize = 10;
const PRIVATE_HEADERS: [&str; 3] = ["authorization", "cookie", "proxy-authorization"];

#[derive(Debug, flub::Error)]
pub enum FetchError {
   #[error(transparent)]
   Backend(Box<dyn std::error::Error + Send + Sync>),
   #[error("{url}: not an HTTP URL")]
   NotHttp { url: String },
   #[error("{url}: phoenix has not started")]
   NotStarted { url: String },
   #[error("{url}: {message}")]
   Platform { url: String, message: String },
   #[error("{url}: redirected to {to}, which the plugin may not reach")]
   Redirected { url: String, to: String },
   #[error("{url}: HTTP {status}")]
   Status { url: String, status: i32 },
   #[error("{url}: larger than {LIMIT} bytes")]
   TooLarge { url: String },
}

pub struct Request {
   pub method:           String,
   pub url:              String,
   pub headers:          Vec<(String, String)>,
   pub body:             Option<Vec<u8>>,
   pub follow_redirects: bool,
}

pub struct Response {
   pub status:  i32,
   pub headers: Vec<(String, String)>,
   pub body:    Vec<u8>,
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

pub fn send(request: &Request) -> Result<Response, FetchError> {
   match crate::platform() {
      Some(platform) => platform.send(request),
      None => {
         let url = request.url.clone();
         Err(FetchError::NotStarted { url })
      },
   }
}

pub fn get(url: &str) -> Result<Vec<u8>, FetchError> {
   get_with(url, Vec::new())
}

pub fn get_with(url: &str, headers: Vec<(String, String)>) -> Result<Vec<u8>, FetchError> {
   let request = Request {
      method: "GET".to_owned(),
      url: url.to_owned(),
      headers,
      body: None,
      follow_redirects: true,
   };
   let response = send(&request)?;
   if response.is_success() {
      return Ok(response.body);
   }
   Err(FetchError::Status {
      status: response.status,
      url:    request.url,
   })
}

pub fn send_within(
   mut request: Request,
   allowed: impl Fn(&str) -> bool,
) -> Result<Response, FetchError> {
   request.follow_redirects = false;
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
         return Err(FetchError::Redirected {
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
   Err(FetchError::Platform {
      message: format!("more than {MOST_REDIRECTS} redirects"),
      url:     request.url,
   })
}

struct Address<'a> {
   scheme: Option<&'a str>,
   host:   &'a str,
   path:   &'a str,
   query:  &'a str,
}

fn split_before<'a>(text: &'a str, signs: &[char]) -> (&'a str, &'a str) {
   text.split_at(text.find(signs).unwrap_or(text.len()))
}

impl<'a> Address<'a> {
   fn of(url: &'a str) -> Self {
      let (scheme, rest) = match url.split_once("://") {
         Some((scheme, rest)) => (Some(scheme), rest),
         None => (None, url),
      };
      let (rest, _) = split_before(rest, &['#']);
      let (rest, query) = split_before(rest, &['?']);
      let (host, path) = split_before(rest, &['/']);
      Self {
         scheme,
         host,
         path,
         query,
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
      for (base, to, expected) in [
         ("https://a.b/c/d?e=1#f", "http://x/y", "http://x/y"),
         ("https://a.b/c/d?e=1#f", "//x/y", "https://x/y"),
         ("https://a.b/c/d?e=1#f", "/y?z", "https://a.b/y?z"),
         ("https://a.b/c/d?e=1#f", "y/z", "https://a.b/c/y/z"),
         ("https://a.b/c/d?e=1#f", "?y", "https://a.b/c/d?y"),
         ("https://a.b/c/d?e=1#f", "#y", "https://a.b/c/d?e=1#y"),
         ("https://a.b/c/d?e=1#f", "", "https://a.b/c/d?e=1"),
         ("https://a.b", "y", "https://a.b/y"),
         ("https://a.b?q=/x", "y", "https://a.b/y"),
      ] {
         assert_eq!(resolve(base, to), expected, "{base} {to}");
      }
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
