use crate::label::{
   is_hidden,
   values,
};

const SIGNS: [char; 3] = [':', '=', ';'];

const PROVIDERS: [&str; 44] = [
   "gmail.com",
   "googlemail.com",
   "web.de",
   "gmx.de",
   "gmx.net",
   "gmx.at",
   "gmx.ch",
   "gmx.com",
   "t-online.de",
   "freenet.de",
   "arcor.de",
   "outlook.com",
   "outlook.de",
   "hotmail.com",
   "hotmail.de",
   "hotmail.fr",
   "live.com",
   "live.de",
   "msn.com",
   "yahoo.com",
   "yahoo.de",
   "yahoo.fr",
   "yahoo.co.uk",
   "icloud.com",
   "me.com",
   "mac.com",
   "aol.com",
   "aol.de",
   "proton.me",
   "protonmail.com",
   "pm.me",
   "posteo.de",
   "mailbox.org",
   "tuta.com",
   "tutanota.com",
   "tutanota.de",
   "mail.com",
   "mail.de",
   "mail.ru",
   "yandex.ru",
   "yandex.com",
   "zoho.com",
   "1und1.de",
   "vodafone.de",
];

const WRITTEN: [(&str, &str); 9] = [
   ("(at)", "@"),
   ("[at]", "@"),
   ("{at}", "@"),
   ("(ät)", "@"),
   ("[ät]", "@"),
   ("(dot)", "."),
   ("[dot]", "."),
   ("(punkt)", "."),
   ("[punkt]", "."),
];

fn spelled(text: &str) -> String {
   let mut out = text.to_lowercase();
   for (words, sign) in WRITTEN {
      out = out
         .replace(&format!(" {words} "), sign)
         .replace(words, sign);
   }
   out
}

fn is_link(word: &str) -> bool {
   let word = word.trim_start_matches(['<', '(', '[', '"']);
   word.starts_with("http://") || word.starts_with("https://") || word.starts_with("www.")
}

fn local_before(text: &str) -> &str {
   let start = text
      .char_indices()
      .rev()
      .take_while(|(_, letter)| letter.is_alphanumeric() || "._%+-".contains(*letter))
      .last()
      .map_or(text.len(), |(at, _)| at);
   &text[start..]
}

fn domain_after(text: &str) -> &str {
   let end = text
      .find(|letter: char| !(letter.is_alphanumeric() || letter == '.' || letter == '-'))
      .unwrap_or(text.len());
   text[..end].trim_end_matches(['.', '-'])
}

fn is_domain(domain: &str) -> bool {
   domain.rsplit_once('.').is_some_and(|(host, end)| {
      host.chars().any(char::is_alphanumeric)
         && end.len() >= 2
         && end.bytes().all(|byte| byte.is_ascii_alphabetic())
   })
}

fn address_in(text: &str) -> bool {
   text.match_indices('@').any(|(at, _)| {
      let after = &text[at + 1..];
      let local = local_before(&text[..at]);
      if local != "git"
         && local.chars().any(char::is_alphanumeric)
         && is_domain(domain_after(after))
      {
         return true;
      }
      let before = text[..at].chars().next_back();
      let free = before.is_none_or(|letter| letter != '/');
      free && PROVIDERS.contains(&domain_after(after.trim_start_matches(' ')))
   })
}

fn telling(value: &str) -> bool {
   value.contains(['@', '.', '_']) || value.bytes().any(|byte| byte.is_ascii_digit())
}

pub fn email_in(text: &str) -> bool {
   let spelled = spelled(text);
   let without_links = spelled
      .split_inclusive(char::is_whitespace)
      .filter(|word| !is_link(word))
      .collect::<String>();
   if address_in(&without_links) {
      return true;
   }
   let named = values(
      &without_links,
      &[
         "email",
         "e-mail",
         "e mail",
         "mailadresse",
         "mail-adresse",
         "mail adresse",
         "email address",
         "e-mail address",
      ],
      &SIGNS,
      false,
   );
   if named
      .iter()
      .any(|found| found.value.chars().count() >= 3 && !is_hidden(found.value))
   {
      return true;
   }
   values(&without_links, &["mail"], &SIGNS, false)
      .iter()
      .any(|found| {
         found.value.chars().count() >= 3
            && !is_hidden(found.value)
            && (found.alone || telling(found.value))
      })
}

pub fn paypal_in(text: &str) -> bool {
   let lower = text.to_lowercase();
   let linked = ["paypal.me/", "paypal.com/paypalme/"].iter().any(|start| {
      lower
         .match_indices(start)
         .any(|(at, _)| lower[at + start.len()..].starts_with(char::is_alphanumeric))
   });
   if linked {
      return true;
   }
   let named = values(
      &lower,
      &[
         "paypal",
         "pay pal",
         "paypal-adresse",
         "paypal adresse",
         "paypal address",
      ],
      &SIGNS,
      false,
   );
   if named.iter().any(|found| {
      found.value.chars().count() >= 3 && !is_hidden(found.value) && !is_link(found.value)
   }) {
      return true;
   }
   values(&lower, &["pp"], &SIGNS, false).iter().any(|found| {
      found.value.chars().count() >= 4
         && !is_hidden(found.value)
         && !is_link(found.value)
         && (found.alone || telling(found.value))
   })
}
