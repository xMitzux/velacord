use std::collections::HashMap;

use super::*;

const NOW: i64 = 1_765_000_000;

fn names() -> KnownNames {
   let role = |name: &str, color| {
      Role {
         color,
         name: name.to_owned(),
      }
   };
   KnownNames {
      channels: HashMap::from([(20, "general".to_owned())]),
      roles:    HashMap::from([
         (30, role("Mods", Some(0x00FF_AA00))),
         (31, role("@everyone", None)),
      ]),
      users:    HashMap::from([(10, "Ada".to_owned())]),
   }
}

fn read(text: &str) -> String {
   plain(&parse(text), &names(), &Clock::utc(true), NOW)
}

fn sketch(text: &str) -> String {
   let letters = [
      (Style::BOLD, 'b'),
      (Style::ITALIC, 'i'),
      (Style::UNDERLINE, 'u'),
      (Style::STRIKE, 's'),
      (Style::SPOILER, 'x'),
      (Style::CODE, 'c'),
      (Style::LINK, 'l'),
   ];
   let lines = parse(text).blocks.into_iter().map(|block| {
      let line = match block {
         Block::Line(line) => line,
         Block::Code { text, quote } => {
            return format!("{}```{text}```", if quote { "> " } else { "" });
         },
      };
      let mut out = String::new();
      if line.quote {
         out += "> ";
      }
      match line.kind {
         LineKind::Text => out += &"- ".repeat(line.bullet.into()),
         LineKind::Subtext => out += "small ",
         LineKind::Heading(size) => out += &format!("h{size} "),
      }
      for span in line.spans {
         let used = letters.iter().filter(|(style, _)| span.style.has(*style));
         let used = used.map(|(_, letter)| *letter).collect::<String>();
         let shown = match span.item {
            Item::Text(text) => text,
            Item::Emoji(Emoji::Unicode(text)) => format!("emoji {text}"),
            Item::Emoji(Emoji::Custom { id, name, animated }) => {
               format!("emoji {name} {id}{}", if animated { " moves" } else { "" })
            },
            other => format!("{other:?}"),
         };
         out += &format!("{used}[{shown}]");
      }
      out
   });
   lines.collect::<Vec<_>>().join("\n")
}

fn check(cases: &[(&str, &str)]) {
   for (text, expected) in cases {
      assert_eq!(sketch(text), *expected, "{text:?}");
   }
}

#[test]
fn styles() {
   check(&[
      ("**b** *i* _i_ __u__", "b[b][ ]i[i][ ]i[i][ ]u[u]"),
      ("~~s~~||x||`c`", "s[s]x[x]c[c]"),
      ("***both***", "bi[both]"),
      ("**bold *and italic***", "b[bold ]bi[and italic]"),
      ("**a `b**` c**", "b[a ]bc[b**]b[ c]"),
      ("``a`b``", "c[a`b]"),
      ("` ` `x`", "[` ` ]c[x]"),
      ("snake_case_name", "[snake_case_name]"),
      ("2*3*4", "[2]i[3][4]"),
      ("a * b * c", "[a * b * c]"),
      (r"\*no\* \a \", r"[*no* \a \]"),
      ("**open", "[**open]"),
      ("**open *shut*", "[*]i[open *shut]"),
      ("*é*", "i[é]"),
      ("****", "[****]"),
   ]);
   let style = Style::BOLD.with(Style::LINK);
   assert!(style.has(Style::LINK) && style.has(style) && !style.has(Style::CODE));
   assert!(Style::NONE.is_plain() && !style.is_plain());
}

#[test]
fn links() {
   check(&[
      (
         "see https://a.example/x?y=1, ok",
         "[see ]l[https://a.example/x?y=1][, ok]",
      ),
      ("(http://a.example)", "[(]l[http://a.example][)]"),
      (
         "xhttps://a.example https://",
         "[xhttps://a.example https://]",
      ),
      ("<https://a.example/x_y_z>", "l[https://a.example/x_y_z]"),
      ("<https://a b>", "[<]l[https://a][ b>]"),
      ("[a *b*](https://a.example) [x](y)", "l[a ]il[b][ [x](y)]"),
      ("[a](<https://a.example>)", "l[a]"),
   ]);
}

#[test]
fn tags() {
   check(&[
      ("<@10><@!10>", "[Mention(User(10))][Mention(User(10))]"),
      (
         "**<@&30>** <#20>",
         "b[Mention(Role(30))][ ][Mention(Channel(20))]",
      ),
      (
         "@everyone and @here",
         "[Mention(Everyone)][ and ][Mention(Here)]",
      ),
      (
         "<:blob:7><a:party:8>",
         "[emoji blob 7][emoji party 8 moves]",
      ),
      ("</ban user:9>", "[Command(\"ban user\")]"),
      ("<id:guide>", "[Page(\"Server Guide\")]"),
      ("<t:5:R>", "[Time { secs: 5, style: Relative }]"),
      ("<t:-5>", "[Time { secs: -5, style: DateAndTime }]"),
   ]);
   for text in [
      "<@>",
      "<@x>",
      "<@+1>",
      "<#>",
      "<@&-1>",
      "<:b-l:1>",
      "<::1>",
      "<:b:>",
      "<t:>",
      "<t:1:x>",
      "<t:1:>",
      "<t:1:RR>",
      "<t:8640000000001>",
      "</:1>",
      "</a>",
      "<id:x>",
      "<é>",
      "a < b > c",
   ] {
      assert_eq!(sketch(text), format!("[{text}]"));
   }
}

#[test]
fn unicode_emojis() {
   check(&[
      ("hi 👋🏽!", "[hi ][emoji 👋🏽][!]"),
      ("👨‍👩‍👧🇫🇷❤️1️⃣", "[emoji 👨‍👩‍👧][emoji 🇫🇷][emoji ❤️][emoji 1️⃣]"),
      ("🇫 a", "[emoji 🇫][ a]"),
      ("👋\u{200D}x", "[emoji 👋][\u{200D}x]"),
      ("12 é © #", "[12 é © #]"),
      ("`👋`**👋**", "c[👋]b[emoji 👋]"),
   ]);
}

#[test]
fn lines() {
   check(&[
      (
         "# a\n## b\n### c\n-# d",
         "h1 [a]\nh2 [b]\nh3 [c]\nsmall [d]",
      ),
      ("#a\n# \n#### b", "[#a]\n[# ]\n[#### b]"),
      (
         "- a\n * b\n    - c\n          * d\n-e",
         "- [a]\n- [b]\n- - - [c]\n- - - [d]\n[-e]",
      ),
      ("> a\n>b\n>>> c\n> d\ne", "> [a]\n[>b]\n> [c]\n> [d]\n> [e]"),
      ("> # a\n> - b", "> h1 [a]\n> - [b]"),
      ("a\n\nb", "[a]\n\n[b]"),
   ]);
}

#[test]
fn code() {
   check(&[
      ("a\n```rs\n*b*\n```\nc", "[a]\n```*b*```\n[c]"),
      ("a```b```c", "[a]\n```b```\n[c]"),
      ("```not a language\nb```", "```not a language\nb```"),
      (">>> a\n```\nb\n```", "> [a]\n> ```b```"),
      ("``` ```", "c[`][`]"),
      ("```open", "[```open]"),
   ]);
}

#[test]
fn only_a_few_emojis_alone_are_big() {
   for (text, big) in [
      ("🎉 <:a:1>\n🎉", true),
      ("🎉 yay", false),
      ("**🎉**", false),
      ("> 🎉", false),
      ("- 🎉", false),
      ("", false),
      (" ", false),
   ] {
      assert_eq!(parse(text).jumbo, big, "{text:?}");
   }
   assert!(parse(&"🎉".repeat(30)).jumbo);
   assert!(!parse(&"🎉".repeat(31)).jumbo);
}

#[test]
fn names_and_mentions() {
   assert_eq!(
      read("<@10> <@11> <#20> <#21> <@&30> <@&31> <@&32>"),
      "@Ada @unknown-user #general #unknown @Mods @everyone @deleted-role"
   );
   assert_eq!(names().color(Mention::Role(30)), Some(0x00FF_AA00));
   assert_eq!(names().color(Mention::Role(31)), None);
   assert_eq!(names().color(Mention::User(30)), None);
   let markup = parse("<@1> `<@2>` <#3>\n```\n<@4>\n```\n> <@1> @here");
   assert_eq!(markup.mentions(), [
      Mention::User(1),
      Mention::Channel(3),
      Mention::Here
   ]);
}

#[test]
fn plain_text() {
   assert_eq!(
      read("# a\n- **b**\n  - :x: <:y:1>\n```\nc\n```\n</d:1> <id:browse>"),
      "a\n• b\n  • :x: :y:\nc\n/d Browse Channels"
   );
   let url = |animated| {
      let emoji = Emoji::Custom {
         id: 5,
         name: "a".to_owned(),
         animated,
      };
      emoji.url(48).unwrap()
   };
   assert_eq!(url(true), "https://cdn.discordapp.com/emojis/5.gif?size=48");
   assert_eq!(
      url(false),
      "https://cdn.discordapp.com/emojis/5.png?size=48"
   );
   assert_eq!(Emoji::Unicode("🎉".to_owned()).url(48), None);
}

#[test]
fn times() {
   for (style, half_days, whole_days) in [
      ("t", "5:46 AM", "05:46"),
      ("T", "5:46:40 AM", "05:46:40"),
      ("d", "12/06/2025", "12/06/2025"),
      ("D", "December 6, 2025", "December 6, 2025"),
      (
         "f",
         "December 6, 2025 at 5:46 AM",
         "December 6, 2025 at 05:46",
      ),
      (
         "F",
         "Saturday, December 6, 2025 at 5:46 AM",
         "Saturday, December 6, 2025 at 05:46",
      ),
      ("R", "in a few seconds", "in a few seconds"),
   ] {
      let markup = parse(&format!("<t:{NOW}:{style}>"));
      let shown = |half_day| plain(&markup, &names(), &Clock::utc(half_day), NOW);
      assert_eq!((&*shown(true), &*shown(false)), (half_days, whole_days));
   }
   let at = |hour: i64| Clock::utc(true).format(hour * 3600, ClockStyle::ShortTime, 0);
   assert_eq!([at(0), at(11), at(12), at(23)], [
      "12:00 AM", "11:00 AM", "12:00 PM", "11:00 PM"
   ]);
   let east = Clock {
      offset:   |_| 3600,
      half_day: false,
   };
   assert_eq!(east.format(0, ClockStyle::ShortTime, 0), "01:00");
}

#[test]
fn long_and_torn_texts_are_read_quickly() {
   for piece in [
      "*a ",
      "[",
      "`",
      "<",
      "**",
      "_",
      "\\",
      "||*",
      ">>> ```",
      "\u{200D}👋",
   ] {
      let text = piece.repeat(4000 / piece.len());
      let began = std::time::Instant::now();
      let _ = read(&text);
      assert!(began.elapsed().as_millis() < 900, "{piece:?}");
   }
}
