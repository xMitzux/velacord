const LOOKALIKES: &[(char, char)] = &[
   ('à', 'a'),
   ('á', 'a'),
   ('â', 'a'),
   ('ã', 'a'),
   ('ä', 'a'),
   ('å', 'a'),
   ('ā', 'a'),
   ('ă', 'a'),
   ('ą', 'a'),
   ('ç', 'c'),
   ('ć', 'c'),
   ('č', 'c'),
   ('ď', 'd'),
   ('đ', 'd'),
   ('ð', 'd'),
   ('è', 'e'),
   ('é', 'e'),
   ('ê', 'e'),
   ('ë', 'e'),
   ('ē', 'e'),
   ('ė', 'e'),
   ('ę', 'e'),
   ('ě', 'e'),
   ('ğ', 'g'),
   ('ì', 'i'),
   ('í', 'i'),
   ('î', 'i'),
   ('ï', 'i'),
   ('ī', 'i'),
   ('į', 'i'),
   ('ı', 'i'),
   ('ł', 'l'),
   ('ñ', 'n'),
   ('ń', 'n'),
   ('ň', 'n'),
   ('ò', 'o'),
   ('ó', 'o'),
   ('ô', 'o'),
   ('õ', 'o'),
   ('ö', 'o'),
   ('ø', 'o'),
   ('ō', 'o'),
   ('ő', 'o'),
   ('ř', 'r'),
   ('ś', 's'),
   ('š', 's'),
   ('ş', 's'),
   ('ß', 's'),
   ('ţ', 't'),
   ('ť', 't'),
   ('ù', 'u'),
   ('ú', 'u'),
   ('û', 'u'),
   ('ü', 'u'),
   ('ū', 'u'),
   ('ů', 'u'),
   ('ű', 'u'),
   ('ų', 'u'),
   ('ý', 'y'),
   ('ÿ', 'y'),
   ('ź', 'z'),
   ('ż', 'z'),
   ('ž', 'z'),
   ('а', 'a'),
   ('в', 'b'),
   ('е', 'e'),
   ('ё', 'e'),
   ('і', 'i'),
   ('ї', 'i'),
   ('ј', 'j'),
   ('к', 'k'),
   ('м', 'm'),
   ('н', 'h'),
   ('о', 'o'),
   ('р', 'p'),
   ('с', 'c'),
   ('т', 't'),
   ('у', 'y'),
   ('х', 'x'),
   ('ѕ', 's'),
   ('ԁ', 'd'),
   ('һ', 'h'),
   ('ӏ', 'l'),
   ('ԛ', 'q'),
   ('ԝ', 'w'),
   ('α', 'a'),
   ('β', 'b'),
   ('ε', 'e'),
   ('η', 'n'),
   ('ι', 'i'),
   ('κ', 'k'),
   ('ν', 'v'),
   ('ο', 'o'),
   ('ρ', 'p'),
   ('τ', 't'),
   ('υ', 'u'),
   ('χ', 'x'),
   ('ω', 'w'),
   ('0', 'o'),
   ('1', 'l'),
   ('3', 'e'),
   ('4', 'a'),
   ('5', 's'),
   ('7', 't'),
   ('!', 'l'),
   ('|', 'l'),
   ('@', 'a'),
   ('$', 's'),
];

const SHORTEST: usize = 4;

fn wide(ch: char) -> char {
   let code = u32::from(ch);
   let mapped = match code {
      0xFF21..=0xFF3A => code - 0xFF21 + u32::from(b'a'),
      0xFF41..=0xFF5A => code - 0xFF41 + u32::from(b'a'),
      0xFF10..=0xFF19 => code - 0xFF10 + u32::from(b'0'),
      0x1D400..=0x1D6A3 => {
         let offset = (code - 0x1D400) % 52;
         u32::from(b'a') + offset % 26
      },
      0x1D7CE..=0x1D7FF => (code - 0x1D7CE) % 10 + u32::from(b'0'),
      _ => return ch,
   };
   char::from_u32(mapped).unwrap_or(ch)
}

fn combining(ch: char) -> bool {
   matches!(u32::from(ch), 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F)
}

pub fn fold(name: &str) -> String {
   let mut out = String::with_capacity(name.len());
   for ch in name.chars().map(wide).flat_map(char::to_lowercase) {
      if combining(ch) {
         continue;
      }
      let ch = LOOKALIKES
         .iter()
         .find(|(from, _)| *from == ch)
         .map_or(ch, |&(_, to)| to);
      let ch = if ch == 'i' { 'l' } else { ch };
      if ch.is_ascii_lowercase() {
         out.push(ch);
      }
   }
   out.replace("rn", "m").replace("vv", "w")
}

pub fn usable(folded: &str) -> bool {
   folded.len() >= SHORTEST
}
