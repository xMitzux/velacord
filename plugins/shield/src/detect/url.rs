pub struct Url {
   pub scheme: String,
   pub host:   String,
   pub path:   String,
   pub query:  String,
}

const SPECIAL: [&str; 6] = ["http", "https", "ws", "wss", "ftp", "file"];
const FORBIDDEN_HOST: &[char] = &[
   '\0', '\t', '\n', '\r', ' ', '#', '/', ':', '<', '>', '?', '@', '[', '\\', ']', '^', '|', '%',
];

impl Url {
   pub fn parse(text: &str) -> Option<Self> {
      let text = text.trim_matches(|ch: char| ch <= ' ');
      let colon = text.find(':')?;
      let scheme = text.get(..colon)?;
      let mut letters = scheme.chars();
      if !letters.next()?.is_ascii_alphabetic()
         || !letters.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
      {
         return None;
      }
      let scheme = scheme.to_ascii_lowercase();
      let rest = text.get(colon + 1..)?;
      if !SPECIAL.contains(&scheme.as_str()) {
         let (before_hash, _) = rest.split_once('#').unwrap_or((rest, ""));
         let (path, query) = before_hash.split_once('?').unwrap_or((before_hash, ""));
         return Some(Self {
            scheme,
            host: String::new(),
            path: path.to_owned(),
            query: query.to_owned(),
         });
      }
      let rest = rest.trim_start_matches(['/', '\\']);
      let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
      let authority = rest.get(..end)?;
      let tail = rest.get(end..)?;
      let host_port = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
      let host = if host_port.starts_with('[') {
         let close = host_port.find(']')?;
         let host = host_port.get(..=close)?;
         let after = host_port.get(close + 1..)?;
         if !after.is_empty() && !valid_port(after.strip_prefix(':')?) {
            return None;
         }
         host.to_owned()
      } else {
         let (host, port) = host_port.split_once(':').unwrap_or((host_port, ""));
         if !valid_port(port) {
            return None;
         }
         if host.is_empty() || host.contains(FORBIDDEN_HOST) {
            return None;
         }
         host.to_lowercase()
      };
      let (before_hash, _) = tail.split_once('#').unwrap_or((tail, ""));
      let (path, query) = before_hash.split_once('?').unwrap_or((before_hash, ""));
      let path = if path.is_empty() {
         "/".to_owned()
      } else {
         path.replace('\\', "/")
      };
      Some(Self {
         scheme,
         host,
         path,
         query: query.to_owned(),
      })
   }

   pub fn is_web(&self) -> bool {
      self.scheme == "http" || self.scheme == "https"
   }

   pub fn param(&self, name: &str) -> Option<String> {
      self.query.split('&').find_map(|pair| {
         let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
         (form_decode(key) == name).then(|| form_decode(value))
      })
   }
}

fn valid_port(port: &str) -> bool {
   port.chars().all(|ch| ch.is_ascii_digit())
}

pub fn form_decode(text: &str) -> String {
   let bytes = text.as_bytes();
   let mut out = Vec::with_capacity(bytes.len());
   let mut at = 0;
   while at < bytes.len() {
      match bytes[at] {
         b'+' => out.push(b' '),
         b'%' => {
            let hex = text.get(at + 1..at + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok());
            if let Some(byte) = hex {
               out.push(byte);
               at += 2;
            } else {
               out.push(b'%');
            }
         },
         byte => out.push(byte),
      }
      at += 1;
   }
   String::from_utf8_lossy(&out).into_owned()
}

pub fn hostname_of(url: &str) -> Option<String> {
   let parsed = Url::parse(url)?;
   if !parsed.is_web() {
      return None;
   }
   let host = parsed.host.strip_suffix('.').unwrap_or(&parsed.host);
   let host = host.strip_prefix("www.").unwrap_or(host);
   (!host.is_empty()).then(|| host.to_owned())
}
