use crate::trackers::{
   is_one_post,
   is_tracker,
};

const SCHEMES: [&str; 2] = ["https://", "http://"];
const AFTER_A_LINK: [char; 9] = ['.', ',', ';', ':', '!', '?', '\'', '*', '~'];

fn next_address(text: &str) -> Option<usize> {
   text.match_indices("://").find_map(|(colon, separator)| {
      let after = colon + separator.len();
      SCHEMES
         .iter()
         .any(|scheme| {
            after
               .checked_sub(scheme.len())
               .and_then(|start| text.get(start..after))
               .is_some_and(|found| found.eq_ignore_ascii_case(scheme))
         })
         .then_some(after)
   })
}

const fn fits_in_link(letter: char) -> bool {
   letter.is_ascii_graphic()
      && !matches!(letter, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}')
}

fn letters_in_link(text: &str) -> usize {
   let mut link = &text[..text
      .find(|letter| !fits_in_link(letter))
      .unwrap_or(text.len())];
   loop {
      let trimmed = link.trim_end_matches(AFTER_A_LINK);
      let shorter = match trimmed.strip_suffix(')') {
         Some(inside) if trimmed.matches(')').count() > trimmed.matches('(').count() => inside,
         _ => trimmed,
      };
      if shorter.len() == link.len() {
         return link.len();
      }
      link = shorter;
   }
}

fn host_in(link: &str) -> String {
   let end = link.find(['/', '?', '#']).unwrap_or(link.len());
   let authority = &link[..end];
   let host = authority.rsplit('@').next().unwrap_or(authority);
   host.split(':').next().unwrap_or(host).to_ascii_lowercase()
}

fn useful_query(host: &str, path: &str, query: &str) -> Option<String> {
   if is_one_post(host, path) {
      return None;
   }
   let kept = query
      .split('&')
      .filter(|parameter| {
         let name = parameter.split('=').next().unwrap_or(parameter);
         !is_tracker(host, name)
      })
      .collect::<Vec<_>>();
   (!kept.is_empty()).then(|| kept.join("&"))
}

fn without_trackers(link: &str) -> Option<String> {
   let (address, fragment) = link.find('#').map_or((link, ""), |at| link.split_at(at));
   let (page, query) = address
      .split_once('?')
      .map_or((address, None), |(page, query)| (page, Some(query)));
   let path = page.find('/').map_or("", |at| &page[at..]);
   let host = host_in(link);
   let mut short = page.to_owned();
   if let Some(query) = query.and_then(|query| useful_query(&host, path, query)) {
      short.push('?');
      short.push_str(&query);
   }
   short.push_str(fragment);
   (short != link).then_some(short)
}

pub fn cleaned(text: &str) -> Option<String> {
   let mut out = String::with_capacity(text.len());
   let mut rest = text;
   let mut changed = false;
   while let Some(address) = next_address(rest) {
      let (before, tail) = rest.split_at(address);
      let (link, after) = tail.split_at(letters_in_link(tail));
      out.push_str(before);
      match without_trackers(link) {
         Some(short) => {
            out.push_str(&short);
            changed = true;
         },
         None => out.push_str(link),
      }
      rest = after;
   }
   out.push_str(rest);
   changed.then_some(out)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn check(pairs: &[(&str, &str)]) {
      for (long, short) in pairs {
         assert_eq!(cleaned(long).as_deref(), Some(*short), "{long}");
         assert_eq!(cleaned(short), None, "{short}");
      }
   }

   #[test]
   fn shops_are_found_in_every_country() {
      check(&[
         (
            "https://de.aliexpress.com/item/1.html?spm=a&x=1",
            "https://de.aliexpress.com/item/1.html?x=1",
         ),
         (
            "https://smile.amazon.de/dp/B0?tag=a",
            "https://smile.amazon.de/dp/B0",
         ),
         (
            "https://news.google.com/read/a?hl=de&ved=1",
            "https://news.google.com/read/a?hl=de",
         ),
      ]);
   }

   #[test]
   fn the_address_itself_never_changes() {
      assert_eq!(cleaned("https://www.amazon.de/dp/B0/ref=sr_1_1"), None);
      check(&[(
         "https://www.amazon.de/dp/B0/ref=sr_1_1?qid=1&m=2#top",
         "https://www.amazon.de/dp/B0/ref=sr_1_1?m=2#top",
      )]);
   }

   #[test]
   fn preview_mirrors_follow_their_site() {
      for host in ["fixupx.com", "fixvx.com", "fxtwitter.com", "vxtwitter.com"] {
         check(&[(
            &format!("https://{host}/velacord?s=20&a=1"),
            &format!("https://{host}/velacord?a=1"),
         )]);
      }
      for host in [
         "tnktok.com",
         "vxtiktok.com",
         "tfxktok.com",
         "www.tiktok.com",
      ] {
         check(&[(
            &format!("https://{host}/@a?s=1&t=2&_r=1&b=1"),
            &format!("https://{host}/@a?b=1"),
         )]);
      }
      check(&[(
         "https://soundcloud.com/a/b?si=1&in=c",
         "https://soundcloud.com/a/b?in=c",
      )]);
   }

   #[test]
   fn a_link_to_one_post_loses_its_whole_query() {
      check(&[
         (
            "https://x.com/a/status/12?lang=de&new=1",
            "https://x.com/a/status/12",
         ),
         (
            "https://fxtwitter.com/a/status/12/photo/1?new=1#b",
            "https://fxtwitter.com/a/status/12/photo/1#b",
         ),
         (
            "https://www.tiktok.com/@a/video/12?new=1",
            "https://www.tiktok.com/@a/video/12",
         ),
         (
            "https://vxtiktok.com/@a/photo/12?new=1",
            "https://vxtiktok.com/@a/photo/12",
         ),
      ]);
      for link in [
         "https://x.com/search?q=status/12",
         "https://x.com/a/status/12a?new=1",
         "https://example.com/a/status/12?new=1",
      ] {
         assert_eq!(cleaned(link), None, "{link}");
      }
   }

   #[test]
   fn an_encoded_name_is_cut_and_the_rest_stays_as_typed() {
      check(&[(
         "https://example.com/?utm%5Fsource=a&b%5Fc=%20d",
         "https://example.com/?b%5Fc=%20d",
      )]);
   }

   #[test]
   fn a_search_on_amazon_keeps_its_words() {
      assert_eq!(
         cleaned("https://www.amazon.de/gp/search?keywords=lamp"),
         None
      );
      check(&[(
         "https://www.amazon.de/s?k=lamp&crid=1",
         "https://www.amazon.de/s?k=lamp",
      )]);
   }

   #[test]
   fn an_empty_query_stays() {
      assert_eq!(cleaned("https://example.com/?#a"), None);
      assert_eq!(cleaned("no link at all"), None);
   }
}
