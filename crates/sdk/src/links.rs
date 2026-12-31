use std::ops::Range;

const SCHEMES: [&str; 2] = ["https", "http"];
const ENDS: [char; 9] = ['<', '>', '"', '`', '|', '{', '}', '\\', '^'];
const TAIL: [char; 10] = ['.', ',', ';', ':', '!', '?', '*', '_', '~', '\''];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
   pub place: Range<usize>,
   pub url:   String,
   pub host:  String,
}

#[must_use]
pub fn without_tail(mut url: &str) -> &str {
   loop {
      let mut inner = url.trim_end_matches(TAIL);
      for (open, close) in [('(', ')'), ('[', ']')] {
         if let Some(shorter) = inner.strip_suffix(close)
            && shorter.matches(close).count() >= shorter.matches(open).count()
         {
            inner = shorter;
         }
      }
      if inner.len() == url.len() {
         return url;
      }
      url = inner;
   }
}

#[must_use]
pub fn host(url: &str) -> String {
   let start = url.find("://").map_or(0, |at| at + 3);
   let end = url[start..]
      .find(['/', '?', '#'])
      .map_or(url.len(), |at| start + at);
   let place = &url[start..end];
   let place = &place[place.rfind('@').map_or(0, |at| at + 1)..];
   let (name, closing) = match place.strip_prefix('[') {
      Some(numbers) => (numbers, ']'),
      None => (place, ':'),
   };
   let name = name.split(closing).next().unwrap_or_default();
   name.trim_end_matches('.').to_lowercase()
}

#[must_use]
pub fn is_under(host: &str, domain: &str) -> bool {
   host
      .strip_suffix(domain)
      .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
}

#[must_use]
pub fn find(text: &str) -> Vec<Link> {
   let mut links: Vec<Link> = Vec::new();
   for (colon, _) in text.match_indices("://") {
      let start = SCHEMES.iter().find_map(|scheme| {
         let start = colon.checked_sub(scheme.len())?;
         let written = text.get(start..colon)?;
         written.eq_ignore_ascii_case(scheme).then_some(start)
      });
      let taken = links.last().map_or(0, |last| last.place.end);
      let Some(start) = start.filter(|start| *start >= taken) else {
         continue;
      };
      let rest = &text[start..];
      let end = rest
         .find(|letter: char| {
            letter.is_whitespace() || letter.is_control() || ENDS.contains(&letter)
         })
         .unwrap_or(rest.len());
      let url = without_tail(&rest[..end]);
      let host = host(url);
      if !host.is_empty() {
         links.push(Link {
            place: start..start + url.len(),
            url: url.to_owned(),
            host,
         });
      }
   }
   links
}

#[must_use]
pub fn addresses(text: &str) -> Vec<String> {
   let mut urls = Vec::new();
   for link in find(text) {
      if !urls.contains(&link.url) {
         urls.push(link.url);
      }
   }
   urls
}

#[must_use]
pub fn room_behind(text: &str) -> &'static str {
   let word = text.rsplit(char::is_whitespace).next().unwrap_or_default();
   let word = word.to_ascii_lowercase();
   let ends_with_link = SCHEMES
      .iter()
      .any(|scheme| word.contains(&format!("{scheme}:")));
   if ends_with_link { " " } else { "" }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn only_a_link_at_the_end_needs_room() {
      for text in [
         "https://a.example",
         "see (HTTPS://a.example/x).",
         "<http://a.example>",
      ] {
         assert_eq!(room_behind(text), " ", "{text:?}");
      }
      for text in [
         "",
         "a word",
         "https://a.example ",
         "https://a.example is nice",
      ] {
         assert_eq!(room_behind(text), "", "{text:?}");
      }
   }

   #[test]
   fn links_end_where_the_sentence_goes_on() {
      for (text, wanted) in [
         ("see https://a.example/x.", "https://a.example/x"),
         ("(https://a.example/x_(y))", "https://a.example/x_(y)"),
         ("[t](https://a.example/?q=1)!", "https://a.example/?q=1"),
         ("<HTTP://A.example>", "HTTP://A.example"),
         ("**https://a.example/**", "https://a.example/"),
         ("ähttps://a.example/ü ü", "https://a.example/ü"),
      ] {
         let links = find(text);
         let [link] = links.as_slice() else {
            panic!("{text:?}: {links:?}");
         };
         assert_eq!(link.url, wanted);
         assert_eq!(&text[link.place.clone()], wanted);
         assert_eq!(link.host, "a.example");
      }
   }

   #[test]
   fn only_web_addresses_count() {
      for text in [
         "",
         "://",
         "ftp://a.example",
         "https://",
         "https:///x",
         "http: //a",
      ] {
         assert_eq!(find(text), [], "{text:?}");
      }
      let double = "https://a.example/?to=https://b.example https://b.example";
      assert_eq!(find(double).len(), 2);
      assert_eq!(addresses("https://a.example, https://a.example"), [
         "https://a.example"
      ]);
   }

   #[test]
   fn the_host_is_what_the_browser_opens() {
      for (url, wanted) in [
         ("https://discord.com@evil.example/x", "evil.example"),
         ("https://A.Example.:443?x#y", "a.example"),
         ("http://[::1]:80/", "::1"),
         ("a.example/https", "a.example"),
         ("https://a.example#@b.example", "a.example"),
      ] {
         assert_eq!(host(url), wanted, "{url}");
      }
      assert!(is_under("a.b.example", "b.example") && is_under("b.example", "b.example"));
      assert!(!is_under("ab.example", "b.example"));
   }
}
