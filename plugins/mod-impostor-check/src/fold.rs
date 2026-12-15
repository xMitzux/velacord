pub fn invisible(letter: char) -> bool {
   matches!(
      letter,
      '\u{00AD}'
         | '\u{034F}'
         | '\u{115F}'
         | '\u{1160}'
         | '\u{17B4}'
         | '\u{17B5}'
         | '\u{180E}'
         | '\u{200B}'
         | '\u{202A}'..='\u{202E}'
         | '\u{2060}'..='\u{2064}'
         | '\u{2066}'..='\u{206F}'
         | '\u{3164}'
         | '\u{FEFF}'
         | '\u{FFA0}'
   )
}

fn latin_twin(letter: char) -> Option<char> {
   Some(match letter {
      'а' | 'α' | 'ɑ' | '@' | '4' => 'a',
      'в' | 'β' | 'Ь' | 'ь' => 'b',
      'с' | 'ϲ' | '¢' => 'c',
      'ԁ' => 'd',
      'е' | 'ё' | 'ε' | '3' | 'є' => 'e',
      'ƒ' => 'f',
      'ɡ' | '9' => 'g',
      'һ' | 'н' => 'h',
      'і' | 'ι' | 'ı' | '1' | '!' | '|' | 'ӏ' => 'i',
      'ј' => 'j',
      'κ' | 'к' => 'k',
      'ⅼ' => 'l',
      'м' => 'm',
      'п' | 'η' => 'n',
      'о' | 'ο' | 'σ' | '0' | 'ө' => 'o',
      'р' | 'ρ' => 'p',
      'ԛ' => 'q',
      'г' => 'r',
      'ѕ' | '$' | '5' => 's',
      'т' | 'τ' | '7' | '+' => 't',
      'υ' | 'ս' => 'u',
      'ν' | 'ѵ' => 'v',
      'ш' | 'ω' | 'ԝ' => 'w',
      'х' | 'χ' => 'x',
      'у' | 'γ' | 'ү' => 'y',
      'ᴢ' | '2' => 'z',
      _ => return None,
   })
}

pub fn fold(name: &str) -> String {
   let mut out = String::new();
   for letter in name.chars().filter(|letter| !invisible(*letter)) {
      for lower in letter.to_lowercase() {
         if let Some(twin) = latin_twin(lower) {
            out.push(twin);
         } else if lower.is_alphanumeric() {
            out.push(lower);
         }
      }
   }
   let mut squeezed = String::new();
   for letter in out.replace("rn", "m").replace("vv", "w").chars() {
      if letter == 'l' {
         squeezed.push('i');
      } else {
         squeezed.push(letter);
      }
   }
   squeezed
}

pub fn distance(a: &str, b: &str) -> usize {
   let a = a.chars().collect::<Vec<_>>();
   let b = b.chars().collect::<Vec<_>>();
   let mut row = (0..=b.len()).collect::<Vec<_>>();
   for (i, left) in a.iter().enumerate() {
      let mut previous = row[0];
      row[0] = i + 1;
      for (j, right) in b.iter().enumerate() {
         let current = row[j + 1];
         row[j + 1] = if left == right {
            previous
         } else {
            1 + previous.min(row[j]).min(row[j + 1])
         };
         previous = current;
      }
   }
   row[b.len()]
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn folds_lookalikes() {
      assert_eq!(fold("Pаypаl"), fold("paypal"));
      assert_eq!(fold("M0d_Team"), fold("modteam"));
      assert_eq!(distance("kitten", "sitting"), 3);
   }
}
