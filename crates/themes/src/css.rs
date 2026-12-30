use std::iter;

use crate::{
   params::{
      self,
      Knob,
   },
   spec::{
      LightOrDark,
      ThemeAbout,
      ThemePlan,
   },
   variables::{
      outside_brackets,
      unquoted,
   },
};

const NESTED: usize = 8;

#[derive(Clone, Copy)]
struct Modes {
   dark:  bool,
   light: bool,
}

impl Modes {
   const BOTH: Self = Self {
      dark:  true,
      light: true,
   };
   const NONE: Self = Self {
      dark:  false,
      light: false,
   };

   const fn within(self, outer: Self) -> Self {
      Self {
         dark:  self.dark && outer.dark,
         light: self.light && outer.light,
      }
   }

   fn of_media(rule: &str) -> Self {
      let rule = rule.to_ascii_lowercase();
      if !rule.starts_with("@media") || !rule.contains("prefers-color-scheme") {
         return Self::NONE;
      }
      let (dark, light) = (rule.contains("dark"), rule.contains("light"));
      Self {
         dark:  dark && !light,
         light: light && !dark,
      }
   }

   fn of_selectors(list: &str) -> Self {
      list
         .split(',')
         .map(Self::of_selector)
         .fold(Self::NONE, |all, one| {
            Self {
               dark:  all.dark || one.dark,
               light: all.light || one.light,
            }
         })
   }

   fn of_selector(selector: &str) -> Self {
      let selector = selector.trim().to_ascii_lowercase();
      if selector.is_empty() {
         return Self::NONE;
      }
      let (mut dark, mut light) = (false, false);
      for part in selector.split_ascii_whitespace().flat_map(simple_selectors) {
         match part {
            ".theme-dark" | ".theme-darker" | ".theme-midnight" => dark = true,
            ".theme-light" => light = true,
            "*" | ":root" | "html" | "body" | "#app-mount" | ".app-focused" | ".visual-refresh" => {
            },
            _ => return Self::NONE,
         }
      }
      if dark == light {
         Self::BOTH
      } else {
         Self { dark, light }
      }
   }
}

fn simple_selectors(mut compound: &str) -> impl Iterator<Item = &str> {
   iter::from_fn(move || {
      let mut chars = compound.char_indices();
      chars.next()?;
      let end = chars
         .find(|(_, c)| matches!(c, '.' | '#' | ':'))
         .map_or(compound.len(), |(at, _)| at);
      let (first, rest) = compound.split_at(end);
      compound = rest;
      Some(first)
   })
}

fn statements(text: &str) -> impl DoubleEndedIterator<Item = &str> {
   let ends = outside_brackets(text)
      .filter(|(_, byte)| *byte == b';')
      .map(|(at, _)| at);
   let mut from = 0;
   let parts: Vec<&str> = ends
      .chain([text.len()])
      .map(|end| {
         let part = &text[from..end];
         from = end + 1;
         part
      })
      .collect();
   parts.into_iter()
}

fn variables(body: &str) -> impl Iterator<Item = (String, String)> {
   statements(body).filter_map(|statement| {
      let (colon, _) = outside_brackets(statement).find(|(_, byte)| *byte == b':')?;
      let name = statement[..colon].trim();
      let value = without_important(statement[colon + 1..].trim());
      let named =
         name.starts_with("--") && !name.contains([' ', '\t', '\r', '\n', '{', '}', '(', ')']);
      (named && !value.is_empty()).then(|| (name.to_ascii_lowercase(), value.to_owned()))
   })
}

fn without_important(value: &str) -> &str {
   match unquoted(value).filter(|(_, byte)| *byte == b'!').last() {
      Some((at, _)) if value[at + 1..].trim().eq_ignore_ascii_case("important") => {
         value[..at].trim_end()
      },
      _ => value,
   }
}

fn blocks(mut text: &str) -> impl Iterator<Item = (&str, &str)> {
   iter::from_fn(move || {
      let (open, _) = unquoted(text).find(|(_, byte)| *byte == b'{')?;
      let head = statements(&text[..open]).next_back()?.trim();
      let inside = &text[open + 1..];
      let mut depth = 1_usize;
      let close = unquoted(inside).find(|(_, byte)| {
         match byte {
            b'{' => depth += 1,
            b'}' => depth -= 1,
            _ => {},
         }
         depth == 0
      });
      let (body, rest) = close.map_or((inside, ""), |(at, _)| (&inside[..at], &inside[at + 1..]));
      text = rest;
      Some((head, body))
   })
}

fn read_blocks(text: &str, outer: Modes, nested: usize, theme: &mut ThemePlan) -> bool {
   let mut any = false;
   for (head, body) in blocks(text) {
      any = true;
      if head.starts_with('@') {
         let modes = Modes::of_media(head).within(outer);
         if nested < NESTED && (modes.dark || modes.light) {
            read_blocks(body, modes, nested + 1, theme);
         }
         continue;
      }
      let modes = Modes::of_selectors(head).within(outer);
      let values = match (modes.dark, modes.light) {
         (true, true) => &mut theme.root,
         (true, false) => &mut theme.dark,
         (false, true) => &mut theme.light,
         (false, false) => continue,
      };
      values.extend(variables(body));
   }
   any
}

fn draws_a_background(css: &str) -> bool {
   css.split("@shader").skip(1).any(|rule| {
      let name = rule.trim_start();
      name.len() < rule.len()
         && name
            .strip_prefix("background")
            .is_some_and(|rest| rest.starts_with(|c: char| c == '{' || c.is_ascii_whitespace()))
   })
}

pub fn read(css: &str) -> ThemePlan {
   let mut theme = ThemePlan::default();
   let mut plain = String::with_capacity(css.len());
   let mut rest = css;
   while let Some((before, comment)) = rest.split_once("/*") {
      plain.push_str(before);
      let (comment, after) = comment.split_once("*/").unwrap_or_default();
      theme.meta.read_tags(comment);
      rest = after;
   }
   plain.push_str(rest);
   theme.has_shader = draws_a_background(&plain);
   if !read_blocks(&plain, Modes::BOTH, 0, &mut theme) {
      theme.root.extend(variables(&plain));
   }
   theme
}

impl ThemeAbout {
   fn read_tags(&mut self, comment: &str) {
      for line in comment.lines() {
         let line = line.trim().trim_start_matches('*').trim_start();
         let tag = line
            .strip_prefix('@')
            .and_then(|tag| tag.split_once(|c: char| c.is_ascii_whitespace()));
         let Some((tag, value)) = tag.map(|(tag, value)| (tag.to_ascii_lowercase(), value.trim()))
         else {
            continue;
         };
         let text = || Some(value.to_owned()).filter(|value| !value.is_empty());
         match tag.as_str() {
            "name" if self.name.is_empty() => value.clone_into(&mut self.name),
            "description" => self.description = self.description.take().or_else(text),
            "author" => self.author = self.author.take().or_else(text),
            "version" => self.version = self.version.take().or_else(text),
            "source" | "website" => self.source = self.source.take().or_else(text),
            "mode" => self.mode = self.mode.or_else(|| LightOrDark::named(value)),
            "param" => params::add(&mut self.params, Knob::read(value)),
            _ => {},
         }
      }
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   fn found(css: &str) -> [String; 3] {
      let theme = read(css);
      [theme.root, theme.dark, theme.light].map(|values| {
         let pairs: Vec<String> = values
            .into_iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
         pairs.join(" ")
      })
   }

   #[test]
   fn a_rule_counts_for_the_modes_it_names() {
      for (selector, expected) in [
         (":root", ["--x=1", "", ""]),
         ("HTML BODY *", ["--x=1", "", ""]),
         (".theme-dark", ["", "--x=1", ""]),
         (":root.theme-midnight #app-mount", ["", "--x=1", ""]),
         (".visual-refresh.theme-light, .sidebar", ["", "", "--x=1"]),
         (".theme-darker, .theme-light", ["--x=1", "", ""]),
         (".theme-dark.theme-light", ["--x=1", "", ""]),
         (".sidebar", ["", "", ""]),
         (":root > .theme-dark", ["", "", ""]),
         (".theme-darkest", ["", "", ""]),
         ("a::before", ["", "", ""]),
         ("", ["", "", ""]),
         ("@media (prefers-color-scheme: light) { :root", [
            "", "", "--x=1",
         ]),
         (
            "@media (prefers-color-scheme: dark) { .theme-dark, .theme-light",
            ["", "--x=1", ""],
         ),
         ("@media (prefers-color-scheme: dark) { .theme-light", [
            "", "", "",
         ]),
         ("@media (min-width: 10px) { :root", ["", "", ""]),
         ("@supports (color: red) { :root", ["", "", ""]),
      ] {
         assert_eq!(
            found(&format!("{selector} {{ --x: 1; }}")),
            expected,
            "{selector}"
         );
      }
   }

   #[test]
   fn values_keep_what_stands_in_quotes_and_brackets() {
      let css = r#"
         @charset "utf-8";
         @import url("https://example.com/a;b{c}.css");
         :root {
            color: red;
            --Ink : #112233 ! important ;;
            --quoted: "a; } !important b";
            --link: url(data:image/png;base64,AA==);
            --empty: ;
            --not a name: 1;
            --last: 'it\'s'
         }
         @import url(b.css);
         .theme-dark { --ink: blue }
         .theme-light { --ink: red"#;
      assert_eq!(found(css), [
         r#"--ink=#112233 --last='it\'s' --link=url(data:image/png;base64,AA==) --quoted="a; } !important b""#,
         "--ink=blue",
         "--ink=red",
      ]);
   }

   #[test]
   fn bare_variables_need_no_rule() {
      assert_eq!(found("--a: 1; --b: 2")[0], "--a=1 --b=2");
      assert_eq!(found(".x { --a: 1 } --b: 2"), ["", "", ""]);
   }

   #[test]
   fn comments_carry_the_tags() {
      let theme = read(
         "/**\n * @name Ink\n * @name Later\n * @author\n * @Author Zeno\n\t* @website a.dev\n * \
          @source b.dev\n * @mode purple\n * @mode DARK\n * @param ink color #f00 Ink\n * @param \
          ink switch on\n * @param no\n */\n:root { --a: /* @version 2 */ 1; } /* --b: 3 */ /* \
          @description never closed",
      );
      let meta = theme.meta;
      assert_eq!(
         (meta.name.as_str(), meta.author.as_deref()),
         ("Ink", Some("Zeno"))
      );
      assert_eq!(
         (meta.source.as_deref(), meta.version.as_deref()),
         (Some("a.dev"), Some("2"))
      );
      assert_eq!(
         (meta.description, meta.mode, meta.params.len()),
         (None, Some(LightOrDark::Dark), 1)
      );
      assert_eq!(theme.root["--a"], "1");
      assert_eq!(theme.root.len(), 1);
   }

   #[test]
   fn a_background_shader_is_noticed() {
      for (css, expected) in [
         (
            ":root { --x: #fff; }\n@shader background {\n fn f() {}\n}",
            true,
         ),
         ("@shader\tbackground{}", true),
         ("@shader backgrounds {} @shader background\n{}", true),
         ("@shader backgrounds {}", false),
         ("@shaderbackground {}", false),
         ("/* @shader background { } */", false),
      ] {
         assert_eq!(read(css).has_shader, expected, "{css}");
      }
   }

   #[test]
   fn endless_nesting_ends_early() {
      let nested = "@media (prefers-color-scheme: dark) { ".repeat(50_000) + ":root { --a: 1; }";
      assert_eq!(found(&nested), ["", "", ""]);
      let fine = "@media (prefers-color-scheme: dark) { ".repeat(NESTED) + ":root { --a: 1; }";
      assert_eq!(found(&fine), ["", "--a=1", ""]);
   }
}
