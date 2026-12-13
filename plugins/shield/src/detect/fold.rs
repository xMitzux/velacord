const ACCENTED: &[(&str, char)] = &[
   ("àáâãäåāăąǎǟǡǻȁȃȧ", 'a'),
   ("ÀÁÂÃÄÅĀĂĄǍǞǠǺȀȂȦ", 'A'),
   ("çćĉċč", 'c'),
   ("ÇĆĈĊČ", 'C'),
   ("ďḋḍ", 'd'),
   ("ĎḊḌ", 'D'),
   ("èéêëēĕėęěȅȇȩ", 'e'),
   ("ÈÉÊËĒĔĖĘĚȄȆȨ", 'E'),
   ("ĝğġģǧǵ", 'g'),
   ("ĜĞĠĢǦǴ", 'G'),
   ("ĥȟḣḥ", 'h'),
   ("ĤȞḢḤ", 'H'),
   ("ìíîïĩīĭįǐȉȋ", 'i'),
   ("ÌÍÎÏĨĪĬĮİǏȈȊ", 'I'),
   ("ĵǰ", 'j'),
   ("Ĵ", 'J'),
   ("ķǩḳ", 'k'),
   ("ĶǨḲ", 'K'),
   ("ĺļľḷ", 'l'),
   ("ĹĻĽḶ", 'L'),
   ("ḿṁṃ", 'm'),
   ("ḾṀṂ", 'M'),
   ("ñńņňǹṅṇ", 'n'),
   ("ÑŃŅŇǸṄṆ", 'N'),
   ("òóôõöōŏőơǒǫȍȏȯ", 'o'),
   ("ÒÓÔÕÖŌŎŐƠǑǪȌȎȮ", 'O'),
   ("ṕṗ", 'p'),
   ("ṔṖ", 'P'),
   ("ŕŗřȑȓṙṛ", 'r'),
   ("ŔŖŘȐȒṘṚ", 'R'),
   ("śŝşšșṡṣ", 's'),
   ("ŚŜŞŠȘṠṢ", 'S'),
   ("ţťțṫṭ", 't'),
   ("ŢŤȚṪṬ", 'T'),
   ("ùúûüũūŭůűųưǔǖǘǚǜȕȗ", 'u'),
   ("ÙÚÛÜŨŪŬŮŰŲƯǓǕǗǙǛȔȖ", 'U'),
   ("ṽṿ", 'v'),
   ("ṼṾ", 'V'),
   ("ŵẁẃẅẇẉ", 'w'),
   ("ŴẀẂẄẆẈ", 'W'),
   ("ẋẍ", 'x'),
   ("ẊẌ", 'X'),
   ("ýÿŷẏỳỵỷỹ", 'y'),
   ("ÝŸŶẎỲỴỶỸ", 'Y'),
   ("źżžẑẓ", 'z'),
   ("ŹŻŽẐẒ", 'Z'),
   ("ёѐ", 'е'),
   ("ЁЀ", 'Е'),
   ("ї", 'і'),
   ("Ї", 'І'),
   ("ѓ", 'г'),
   ("ќ", 'к'),
   ("ў", 'у'),
   ("й", 'и'),
   ("ά", 'α'),
   ("έ", 'ε'),
   ("ίϊΐ", 'ι'),
   ("όϋ", 'ο'),
   ("ύΰ", 'υ'),
   ("ώ", 'ω'),
];

const LETTERLIKE: &[(char, char)] = &[
   ('ℂ', 'C'),
   ('ℊ', 'g'),
   ('ℋ', 'H'),
   ('ℌ', 'H'),
   ('ℍ', 'H'),
   ('ℎ', 'h'),
   ('ℐ', 'I'),
   ('ℑ', 'I'),
   ('ℒ', 'L'),
   ('ℓ', 'l'),
   ('ℕ', 'N'),
   ('ℙ', 'P'),
   ('ℚ', 'Q'),
   ('ℛ', 'R'),
   ('ℜ', 'R'),
   ('ℝ', 'R'),
   ('ℤ', 'Z'),
   ('ℬ', 'B'),
   ('ℭ', 'C'),
   ('ℯ', 'e'),
   ('ℰ', 'E'),
   ('ℱ', 'F'),
   ('ℳ', 'M'),
   ('ℴ', 'o'),
   ('ℹ', 'i'),
   ('ſ', 's'),
   ('¹', '1'),
   ('²', '2'),
   ('³', '3'),
   ('ª', 'a'),
   ('º', 'o'),
];

const LIGATURES: &[(char, &str)] = &[
   ('ﬀ', "ff"),
   ('ﬁ', "fi"),
   ('ﬂ', "fl"),
   ('ﬃ', "ffi"),
   ('ﬄ', "ffl"),
   ('ﬅ', "st"),
   ('ﬆ', "st"),
   ('ĳ', "ij"),
   ('Ĳ', "IJ"),
   ('ŉ', "ʼn"),
];

fn offset(base: char, by: u32) -> char {
   char::from_u32(base as u32 + by).unwrap_or(base)
}

fn compatible(ch: char) -> Option<char> {
   let code = ch as u32;
   match code {
      0xFF01..=0xFF5E => return char::from_u32(code - 0xFEE0),
      0x1D400..=0x1D6A3 => {
         let at = (code - 0x1D400) % 52;
         return Some(if at < 26 {
            offset('A', at)
         } else {
            offset('a', at - 26)
         });
      },
      0x1D6A4 => return Some('ı'),
      0x1D6A5 => return Some('ȷ'),
      0x1D7CE..=0x1D7FF => return Some(offset('0', (code - 0x1D7CE) % 10)),
      0x24B6..=0x24CF => return Some(offset('A', code - 0x24B6)),
      0x24D0..=0x24E9 => return Some(offset('a', code - 0x24D0)),
      0x2070 => return Some('0'),
      0x2074..=0x2079 => return Some(offset('4', code - 0x2074)),
      0x2080..=0x2089 => return Some(offset('0', code - 0x2080)),
      _ => {},
   }
   if let Some(&(_, plain)) = LETTERLIKE.iter().find(|(from, _)| *from == ch) {
      return Some(plain);
   }
   ACCENTED
      .iter()
      .find(|(group, _)| group.contains(ch))
      .map(|&(_, plain)| plain)
}

fn is_combining(ch: char) -> bool {
   ('\u{300}'..='\u{36F}').contains(&ch)
}

pub fn decompose(text: &str) -> String {
   let mut out = String::with_capacity(text.len());
   for ch in text.chars() {
      if is_combining(ch) {
         continue;
      }
      if let Some(&(_, parts)) = LIGATURES.iter().find(|(from, _)| *from == ch) {
         out.push_str(parts);
      } else if let Some(plain) = compatible(ch) {
         out.push(plain);
      } else {
         out.push(ch);
      }
   }
   out
}

pub fn lower_decomposed(text: &str) -> String {
   decompose(&text.to_lowercase())
}

const NAME_CONFUSABLES: &[(char, char)] = &[
   ('0', 'o'),
   ('1', 'i'),
   ('3', 'e'),
   ('4', 'a'),
   ('5', 's'),
   ('7', 't'),
   ('!', 'i'),
   ('|', 'l'),
   ('@', 'a'),
   ('$', 's'),
   ('а', 'a'),
   ('е', 'e'),
   ('і', 'i'),
   ('о', 'o'),
   ('р', 'p'),
   ('с', 'c'),
   ('ѕ', 's'),
   ('ԁ', 'd'),
   ('ο', 'o'),
   ('ι', 'i'),
   ('α', 'a'),
];

pub fn fold_name(name: &str) -> String {
   lower_decomposed(name)
      .chars()
      .map(|ch| {
         NAME_CONFUSABLES
            .iter()
            .find(|(from, _)| *from == ch)
            .map_or(ch, |&(_, to)| to)
      })
      .filter(char::is_ascii_lowercase)
      .collect()
}

const SKELETON_CONFUSABLES: &[(char, &str)] = &[
   ('а', "a"),
   ('в', "b"),
   ('е', "e"),
   ('ё', "e"),
   ('і', "i"),
   ('ї', "i"),
   ('ј', "j"),
   ('к', "k"),
   ('м', "m"),
   ('н', "h"),
   ('о', "o"),
   ('р', "p"),
   ('с', "c"),
   ('т', "t"),
   ('у', "y"),
   ('х', "x"),
   ('ѕ', "s"),
   ('ԁ', "d"),
   ('ԛ', "q"),
   ('ԝ', "w"),
   ('ӏ', "l"),
   ('ү', "y"),
   ('ɡ', "g"),
   ('α', "a"),
   ('β', "b"),
   ('ε', "e"),
   ('ι', "i"),
   ('κ', "k"),
   ('ν', "v"),
   ('ο', "o"),
   ('ρ', "p"),
   ('τ', "t"),
   ('υ', "u"),
   ('χ', "x"),
   ('ω', "w"),
   ('ı', "i"),
   ('ł', "l"),
   ('ø', "o"),
   ('đ', "d"),
   ('ß', "ss"),
   ('0', "o"),
   ('1', "l"),
   ('3', "e"),
   ('4', "a"),
   ('5', "s"),
   ('7', "t"),
   ('8', "b"),
   ('9', "g"),
   ('|', "l"),
];

pub fn skeleton(text: &str) -> String {
   let mut out = String::new();
   for ch in lower_decomposed(text).chars() {
      match SKELETON_CONFUSABLES.iter().find(|(from, _)| *from == ch) {
         Some(&(_, to)) => out.push_str(to),
         None => out.push(ch),
      }
   }
   out.replace("rn", "m")
      .replace("vv", "w")
      .replace("cl", "d")
      .replace('i', "l")
}
