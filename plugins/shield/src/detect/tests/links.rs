use crate::detect::{
   links::{
      LinkContext,
      LinkKind,
      LinkLevel,
      LinkVerdict,
      check_link,
      links_in,
      lookalike_reason,
      masked_link_reason,
      matches_token,
      punycode_decode,
   },
   url::{
      form_decode,
      hostname_of,
   },
};

const TRUSTED: [&str; 5] = [
   "github.com",
   "youtube.com",
   "x.com",
   "tenor.com",
   "twitch.tv",
];

fn grabbers() -> Vec<String> {
   ["grabify", "iplogger", "2no.co", "yip.su", "blasze"]
      .iter()
      .map(|entry| (*entry).to_owned())
      .collect()
}

fn trusted(host: &str) -> bool {
   TRUSTED
      .iter()
      .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}

fn never(_: &str) -> bool {
   false
}

fn check(url: &str) -> Option<LinkVerdict> {
   let list = grabbers();
   check_link(url, &LinkContext {
      is_trusted:       &trusted,
      is_scam_host:     &never,
      grabbers:         &list,
      check_lookalikes: true,
      anchor_text:      None,
   })
}

fn encode_label(label: &str) -> String {
   const BASE: u32 = 36;
   let adapt = |mut delta: u32, points: u32, first: bool| {
      delta = if first { delta / 700 } else { delta / 2 };
      delta += delta / points;
      let mut k = 0;
      while delta > ((BASE - 1) * 26) / 2 {
         delta /= BASE - 1;
         k += BASE;
      }
      k + (BASE * delta) / (delta + 38)
   };
   let digit = |value: u32| -> char {
      if value < 26 {
         char::from(b'a' + value as u8)
      } else {
         char::from(b'0' + (value - 26) as u8)
      }
   };
   let input = label.chars().map(u32::from).collect::<Vec<_>>();
   let mut output = input
      .iter()
      .filter(|&&code| code < 0x80)
      .map(|&code| char::from_u32(code).unwrap_or('?'))
      .collect::<String>();
   let basic = output.chars().count() as u32;
   if basic == input.len() as u32 {
      return label.to_owned();
   }
   if basic > 0 {
      output.push('-');
   }
   let (mut n, mut delta, mut bias, mut handled) = (128u32, 0u32, 72u32, basic);
   while (handled as usize) < input.len() {
      let next = input
         .iter()
         .copied()
         .filter(|&code| code >= n)
         .min()
         .unwrap_or(n);
      delta += (next - n) * (handled + 1);
      n = next;
      for &code in &input {
         if code < n {
            delta += 1;
         }
         if code == n {
            let mut q = delta;
            let mut k = BASE;
            loop {
               let t = if k <= bias {
                  1
               } else if k >= bias + 26 {
                  26
               } else {
                  k - bias
               };
               if q < t {
                  break;
               }
               output.push(digit(t + (q - t) % (BASE - t)));
               q = (q - t) / (BASE - t);
               k += BASE;
            }
            output.push(digit(q));
            bias = adapt(delta, handled + 1, handled == basic);
            delta = 0;
            handled += 1;
         }
      }
      delta += 1;
      n += 1;
   }
   format!("xn--{output}")
}

fn to_ascii(host: &str) -> String {
   host
      .split('.')
      .map(encode_label)
      .collect::<Vec<_>>()
      .join(".")
}

#[test]
fn grabber_entries_without_a_dot_match_whole_domain_parts_only() {
   assert!(matches_token("grabify.link", "grabify"));
   assert!(matches_token("cdn.grabify.org", "grabify"));
   assert!(!matches_token("notgrabify.org", "grabify"));
   assert!(!matches_token("grabifyfan.net", "grabify"));
}

#[test]
fn grabber_entries_with_a_dot_match_the_domain_and_its_subdomains() {
   assert!(matches_token("2no.co", "2no.co"));
   assert!(matches_token("x.2no.co", "2no.co"));
   assert!(!matches_token("evil2no.co", "2no.co"));
}

#[test]
fn ports_and_www_do_not_hide_the_host() {
   assert_eq!(
      hostname_of("https://2no.co:8443/abc").as_deref(),
      Some("2no.co")
   );
   assert_eq!(
      hostname_of("https://www.grabify.link/x").as_deref(),
      Some("grabify.link")
   );
   assert_eq!(hostname_of("javascript:alert(1)"), None);
   assert_eq!(
      check("https://2no.co:8443/abc").map(|v| v.kind),
      Some(LinkKind::Grabber)
   );
}

#[test]
fn punycode_decoding_matches_known_names() {
   for (label, expected) in [
      ("xn--mnchen-3ya", "münchen"),
      ("xn--d1acufc", "домен"),
      ("xn--e1afmkfd", "пример"),
      ("xn--80ak6aa92e", "\u{430}\u{440}\u{440}\u{4cf}\u{435}"),
   ] {
      assert_eq!(
         punycode_decode(&label[4..]).as_deref(),
         Some(expected),
         "{label}"
      );
      assert_eq!(encode_label(expected), label, "{label}");
   }
}

#[test]
fn lookalikes_of_discord_steam_epic_and_roblox_are_flagged() {
   let mut fakes = [
      "dlscord.com",
      "d1scord.com",
      "discorcl.gift",
      "dicsord.com",
      "discrod.com",
      "disscord.com",
      "discord-nitro.ru",
      "discordgift.site",
      "nitro-discord.com",
      "discord.me",
      "discordapp.co",
      "free-nitro.gift",
      "nitrodrop.xyz",
      "steamcommunlty.com",
      "steamcomrnunity.ru",
      "steamcomunity.com",
      "steamcommunity-trade.com",
      "steamcommunity.com.ru",
      "steampowered-promo.net",
      "epicgarnes.com",
      "rob1ox.com",
      "robiox.com",
      "free-robux.org",
   ]
   .iter()
   .map(|host| (*host).to_owned())
   .collect::<Vec<_>>();
   fakes.push(to_ascii("d\u{456}scord.com"));
   fakes.push(to_ascii("steamc\u{43e}mmunity.com"));
   fakes.push("d\u{456}scord.com".to_owned());
   for host in &fakes {
      let verdict = check(&format!("https://{host}/claim"));
      assert_eq!(
         verdict.as_ref().map(|v| v.level),
         Some(LinkLevel::Warn),
         "{host} should be flagged"
      );
      assert!(verdict.is_some_and(|v| !v.reason.is_empty()), "{host}");
   }
}

#[test]
fn official_and_ordinary_sites_are_not_flagged() {
   for path in [
      "discord.com/channels/1/2",
      "discord.gg/abc",
      "discord.gift/abc",
      "cdn.discordapp.com/a.png",
      "media.discordapp.net/x",
      "support.discord.com",
      "steamcommunity.com/tradeoffer/new",
      "store.steampowered.com/app/1",
      "store.epicgames.com",
      "www.roblox.com/games/1",
      "github.com/x/y",
      "youtube.com/watch?v=1",
      "discogs.com",
      "disboard.org",
      "discords.com",
      "discordbotlist.com",
      "steamdb.info",
      "steamgifts.com",
      "top.gg",
      "nitrotype.com",
      "dropbox.com",
      "freecodecamp.org",
      "reddit.com",
      "google.com",
      "wikipedia.org",
      "spotify.com",
   ] {
      assert!(
         check(&format!("https://{path}")).is_none(),
         "{path} should not be flagged"
      );
   }
}

#[test]
fn masked_links_that_show_a_different_site_are_flagged() {
   assert!(masked_link_reason("github.com", "https://example.org/login").is_some());
   assert!(
      masked_link_reason(
         "https://discord.com/gift",
         "https://discord.com.evil.ru/gift"
      )
      .is_some()
   );
   assert!(masked_link_reason("Click here", "https://example.org").is_none());
   assert!(masked_link_reason("https://github.com/a", "https://github.com/b").is_none());
   assert!(masked_link_reason("www.github.com", "https://github.com").is_none());
   let list = grabbers();
   let verdict = check_link("https://example.org/login", &LinkContext {
      is_trusted:       &trusted,
      is_scam_host:     &never,
      grabbers:         &list,
      check_lookalikes: true,
      anchor_text:      Some("steamcommunity.com"),
   });
   assert_eq!(verdict.map(|v| v.kind), Some(LinkKind::Masked));
}

#[test]
fn known_scam_domains_and_grabbers_are_blocked_even_if_trusted() {
   let list = grabbers();
   let scam = |host: &str| host == "evil-scam.com";
   let always = |_: &str| true;
   let ctx = LinkContext {
      is_trusted:       &always,
      is_scam_host:     &scam,
      grabbers:         &list,
      check_lookalikes: true,
      anchor_text:      None,
   };
   assert_eq!(
      check_link("https://evil-scam.com/x", &ctx).map(|v| v.level),
      Some(LinkLevel::Block)
   );
   assert_eq!(
      check_link("https://grabify.link/abc", &ctx).map(|v| v.kind),
      Some(LinkKind::Grabber)
   );
}

#[test]
fn turning_lookalike_checks_off_keeps_the_hard_blocks() {
   let list = grabbers();
   let ctx = LinkContext {
      is_trusted:       &trusted,
      is_scam_host:     &never,
      grabbers:         &list,
      check_lookalikes: false,
      anchor_text:      None,
   };
   assert!(check_link("https://dlscord.com", &ctx).is_none());
   assert_eq!(
      check_link("https://grabify.link/x", &ctx).map(|v| v.kind),
      Some(LinkKind::Grabber)
   );
}

#[test]
fn lookalike_reasons_explain_what_was_found() {
   assert!(lookalike_reason("dlscord.com").is_some_and(|r| r.contains("lookalike")));
   assert!(lookalike_reason("discord-nitro.ru").is_some_and(|r| r.contains("nitro")));
   assert!(lookalike_reason("steamcomunity.com").is_some_and(|r| r.contains("misspelling")));
}

#[test]
fn links_in_text_include_masked_markdown_links() {
   let found = links_in("look [github.com](https://example.org/login) and https://grabify.link/x.");
   assert_eq!(found.len(), 2);
   assert_eq!(found[0].anchor.as_deref(), Some("github.com"));
   assert_eq!(found[0].url, "https://example.org/login");
   assert_eq!(found[1].url, "https://grabify.link/x");
   assert!(found[1].anchor.is_none());
}

#[test]
fn decodes_form_text() {
   for (coded, plain) in [
      ("", ""),
      ("a+b", "a b"),
      ("a%2Bb%20c", "a+b c"),
      ("%C3%A4", "ä"),
      ("100%", "100%"),
      ("%%41", "%A"),
      ("%4%41", "%4A"),
      ("%ä1", "%ä1"),
      ("%FF", "\u{fffd}"),
   ] {
      assert_eq!(form_decode(coded), plain);
   }
}
