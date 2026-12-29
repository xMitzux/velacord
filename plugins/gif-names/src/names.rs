use crate::library::Library;

pub const LONGEST: usize = 32;
const SUGGESTED_WORDS: usize = 2;
const EMPTY_WORDS: [&str; 4] = ["gif", "gifs", "giphy", "tenor"];

pub fn tidy(typed: &str) -> String {
   typed.trim().trim_matches(':').to_lowercase()
}

fn is_allowed(letter: char) -> bool {
   letter.is_ascii_alphanumeric() || matches!(letter, '_' | '-')
}

pub fn problem(name: &str, old_name: Option<&str>, library: &Library) -> Option<String> {
   if name.is_empty() {
      return Some("Type a name for this GIF".to_owned());
   }
   if name.chars().count() > LONGEST {
      return Some(format!("The name can have at most {LONGEST} characters"));
   }
   if !name.chars().all(is_allowed) {
      return Some("Use only letters from a to z, digits, _ and -".to_owned());
   }
   let is_taken = Some(name) != old_name && library.named(name).is_some();
   is_taken.then(|| format!(":{name}: is taken"))
}

pub fn suggested(link: &str) -> String {
   let page = link.split(['?', '#']).next().unwrap_or_default();
   let last = page
      .trim_end_matches('/')
      .rsplit('/')
      .next()
      .unwrap_or_default();
   last
      .split(|letter: char| !letter.is_ascii_alphanumeric())
      .filter(|word| !word.is_empty() && !word.contains(|letter: char| letter.is_ascii_digit()))
      .map(str::to_ascii_lowercase)
      .filter(|word| !EMPTY_WORDS.contains(&word.as_str()))
      .take(SUGGESTED_WORDS)
      .collect::<Vec<_>>()
      .join("_")
      .chars()
      .take(LONGEST)
      .collect()
}

fn emoji_length(text: &str) -> Option<usize> {
   let inside = text.strip_prefix('<')?;
   let end = inside.find('>')?;
   let body = &inside[..end];
   let named = body.strip_prefix("a:").or_else(|| body.strip_prefix(':'))?;
   let (name, id) = named.split_once(':')?;
   let is_emoji =
      !name.is_empty() && !id.is_empty() && id.bytes().all(|digit| digit.is_ascii_digit());
   is_emoji.then_some(end + 2)
}

fn name_at(text: &str) -> Option<&str> {
   let (name, _) = text.strip_prefix(':')?.split_once(':')?;
   (!name.is_empty() && name.chars().all(is_allowed)).then_some(name)
}

pub fn with_links(text: &str, link_of: impl Fn(&str) -> Option<String>) -> Option<String> {
   let mut out = String::with_capacity(text.len());
   let mut rest = text;
   let mut changed = false;
   while let Some(at) = rest.find([':', '<']) {
      out.push_str(&rest[..at]);
      rest = &rest[at..];
      if let Some(length) = emoji_length(rest) {
         out.push_str(&rest[..length]);
         rest = &rest[length..];
         continue;
      }
      let found = name_at(rest).and_then(|name| Some((name, link_of(&name.to_ascii_lowercase())?)));
      let Some((name, link)) = found else {
         out.push_str(&rest[..1]);
         rest = &rest[1..];
         continue;
      };
      if out
         .chars()
         .next_back()
         .is_some_and(|letter| !letter.is_whitespace())
      {
         out.push(' ');
      }
      out.push_str(&link);
      rest = &rest[name.len() + 2..];
      if rest
         .chars()
         .next()
         .is_some_and(|letter| !letter.is_whitespace())
      {
         out.push(' ');
      }
      changed = true;
   }
   out.push_str(rest);
   changed.then_some(out)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn link_of(name: &str) -> Option<String> {
      (name == "jolly").then(|| "https://a.b/c.gif".to_owned())
   }

   #[test]
   fn puts_links_in_with_space_around_them() {
      assert_eq!(
         with_links("so:jolly:!", link_of).as_deref(),
         Some("so https://a.b/c.gif !")
      );
      assert_eq!(
         with_links(":Jolly: yes", link_of).as_deref(),
         Some("https://a.b/c.gif yes")
      );
      assert_eq!(
         with_links(":other:jolly:", link_of).as_deref(),
         Some(":other https://a.b/c.gif")
      );
   }

   #[test]
   fn leaves_emojis_and_unknown_names_alone() {
      assert_eq!(with_links("<:jolly:123> <a:jolly:456>", link_of), None);
      assert_eq!(with_links("at 10:30 :other: <", link_of), None);
   }

   #[test]
   fn suggests_two_words_from_the_link() {
      assert_eq!(
         suggested("https://tenor.com/view/happy-cat-dance-gif-12345"),
         "happy_cat"
      );
      assert_eq!(
         suggested("https://cdn.example/1/party-time.gif?ex=1"),
         "party_time"
      );
      assert_eq!(suggested("https://media.giphy.com/media/x1/giphy.gif"), "");
   }
}
