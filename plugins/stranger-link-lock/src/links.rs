#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
   pub start: usize,
   pub end:   usize,
   pub url:   String,
   pub host:  String,
}

fn stops(letter: char) -> bool {
   letter.is_whitespace() || matches!(letter, '<' | '>' | '"' | '`' | '|' | '{' | '}' | '\\' | '^')
}

fn trim_tail(url: &str) -> &str {
   let mut url = url;
   loop {
      let Some(last) = url.chars().last() else {
         return url;
      };
      let cut = match last {
         '.' | ',' | ';' | ':' | '!' | '?' | '*' | '_' | '~' | '\'' => true,
         ')' => url.matches('(').count() < url.matches(')').count(),
         ']' => url.matches('[').count() < url.matches(']').count(),
         _ => false,
      };
      if !cut {
         return url;
      }
      url = &url[..url.len() - last.len_utf8()];
   }
}

pub fn host_of(url: &str) -> String {
   let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
   let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
   let authority = authority
      .rsplit_once('@')
      .map_or(authority, |(_, host)| host);
   let host = if authority.starts_with('[') {
      authority
         .split(']')
         .next()
         .unwrap_or_default()
         .trim_start_matches('[')
   } else {
      authority.split(':').next().unwrap_or_default()
   };
   host.trim_end_matches('.').to_lowercase()
}

pub fn links_in(text: &str) -> Vec<Link> {
   let lower = text.to_ascii_lowercase();
   let mut found = Vec::new();
   let mut from = 0;
   while from < lower.len() {
      let next = ["https://", "http://"]
         .iter()
         .filter_map(|scheme| lower[from..].find(scheme).map(|at| from + at))
         .min();
      let Some(start) = next else {
         break;
      };
      let end = text[start..]
         .char_indices()
         .find(|(_, letter)| stops(*letter))
         .map_or(text.len(), |(at, _)| start + at);
      let url = trim_tail(&text[start..end]);
      let end = start + url.len();
      let host = host_of(url);
      if !host.is_empty() {
         found.push(Link {
            start,
            end,
            url: url.to_owned(),
            host,
         });
      }
      from = end.max(start + 1);
   }
   found
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn finds_links_and_hosts() {
      let found = links_in("look (https://Example.com/a_(b)). and http://x.y:80/z?q=1, ok");
      assert_eq!(found.len(), 2);
      assert_eq!(found[0].url, "https://Example.com/a_(b)");
      assert_eq!(found[0].host, "example.com");
      assert_eq!(found[1].host, "x.y");
   }
}
