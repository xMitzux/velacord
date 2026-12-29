use std::cell::RefCell;

use velacord_sdk::{
   commands::{
      self,
      Call,
      Command,
      Field,
      Form,
      Given,
      Takes,
   },
   screen,
};

const LONGEST_INPUT: u32 = 300;
const DEEPEST: usize = 64;
const LARGEST_FACTORIAL: f64 = 170.0;

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
   static LAST: RefCell<Option<f64>> = const { RefCell::new(None) };
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
   Number(f64),
   Name(String),
   Plus,
   Minus,
   Times,
   Divide,
   Power,
   Bang,
   Percent,
   Open,
   Close,
   Comma,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
   let chars: Vec<char> = text.chars().collect();
   let mut tokens = Vec::new();
   let mut index = 0;
   while index < chars.len() {
      let letter = chars[index];
      if letter.is_whitespace() || letter == '_' {
         index += 1;
         continue;
      }
      if letter.is_ascii_digit()
         || (letter == '.' && chars.get(index + 1).is_some_and(char::is_ascii_digit))
      {
         let start = index;
         while index < chars.len()
            && (chars[index].is_ascii_digit() || chars[index] == '.' || chars[index] == '_')
         {
            index += 1;
         }
         if index < chars.len()
            && (chars[index] == 'e' || chars[index] == 'E')
            && chars
               .get(index + 1)
               .is_some_and(|next| next.is_ascii_digit() || *next == '-' || *next == '+')
         {
            index += 2;
            while index < chars.len() && chars[index].is_ascii_digit() {
               index += 1;
            }
         }
         let written: String = chars[start..index]
            .iter()
            .filter(|letter| **letter != '_')
            .collect();
         let number = written
            .parse::<f64>()
            .map_err(|_| format!("{written} is not a number"))?;
         tokens.push(Token::Number(number));
         continue;
      }
      if letter.is_alphabetic() || letter == 'π' {
         let start = index;
         while index < chars.len() && (chars[index].is_alphanumeric() || chars[index] == 'π') {
            index += 1;
         }
         tokens.push(Token::Name(
            chars[start..index]
               .iter()
               .collect::<String>()
               .to_lowercase(),
         ));
         continue;
      }
      let token = match letter {
         '+' => Token::Plus,
         '-' | '−' => Token::Minus,
         '*' | '×' | '·' => Token::Times,
         '/' | '÷' | ':' => Token::Divide,
         '^' => Token::Power,
         '!' => Token::Bang,
         '%' => Token::Percent,
         '(' | '[' => Token::Open,
         ')' | ']' => Token::Close,
         ',' | ';' => Token::Comma,
         other => return Err(format!("I don't know the sign {other}")),
      };
      if token == Token::Times && chars.get(index + 1) == Some(&'*') {
         tokens.push(Token::Power);
         index += 2;
         continue;
      }
      tokens.push(token);
      index += 1;
   }
   Ok(tokens)
}

struct Parser {
   tokens:   Vec<Token>,
   position: usize,
   depth:    usize,
   last:     Option<f64>,
}

impl Parser {
   fn peek(&self) -> Option<&Token> {
      self.tokens.get(self.position)
   }

   fn next(&mut self) -> Option<Token> {
      let token = self.tokens.get(self.position).cloned();
      self.position += 1;
      token
   }

   fn deeper(&mut self) -> Result<(), String> {
      self.depth += 1;
      if self.depth > DEEPEST {
         Err("That calculation is nested too deeply".to_owned())
      } else {
         Ok(())
      }
   }

   fn expression(&mut self) -> Result<f64, String> {
      self.deeper()?;
      let mut value = self.term()?;
      loop {
         match self.peek() {
            Some(Token::Plus) => {
               self.next();
               let right = self.term_or_percent(value)?;
               value += right;
            },
            Some(Token::Minus) => {
               self.next();
               let right = self.term_or_percent(value)?;
               value -= right;
            },
            _ => break,
         }
      }
      self.depth -= 1;
      Ok(value)
   }

   fn term_or_percent(&mut self, base: f64) -> Result<f64, String> {
      let start = self.position;
      let value = self.term()?;
      let ends_in_percent =
         self.position > start && self.tokens.get(self.position - 1) == Some(&Token::Percent);
      Ok(if ends_in_percent { base * value } else { value })
   }

   fn term(&mut self) -> Result<f64, String> {
      let mut value = self.unary()?;
      loop {
         match self.peek() {
            Some(Token::Times) => {
               self.next();
               value *= self.unary()?;
            },
            Some(Token::Divide) => {
               self.next();
               let right = self.unary()?;
               if right == 0.0 {
                  return Err("You can't divide by zero".to_owned());
               }
               value /= right;
            },
            Some(Token::Name(name)) if name == "mod" => {
               self.next();
               let right = self.unary()?;
               if right == 0.0 {
                  return Err("You can't divide by zero".to_owned());
               }
               value %= right;
            },
            Some(Token::Number(_) | Token::Open | Token::Name(_)) => {
               value *= self.unary()?;
            },
            _ => break,
         }
      }
      Ok(value)
   }

   fn unary(&mut self) -> Result<f64, String> {
      match self.peek() {
         Some(Token::Minus) => {
            self.next();
            Ok(-self.unary()?)
         },
         Some(Token::Plus) => {
            self.next();
            self.unary()
         },
         _ => self.power(),
      }
   }

   fn power(&mut self) -> Result<f64, String> {
      let base = self.postfix()?;
      if self.peek() == Some(&Token::Power) {
         self.next();
         let exponent = self.unary()?;
         return Ok(base.powf(exponent));
      }
      Ok(base)
   }

   fn postfix(&mut self) -> Result<f64, String> {
      let mut value = self.atom()?;
      loop {
         match self.peek() {
            Some(Token::Bang) => {
               self.next();
               value = factorial(value)?;
            },
            Some(Token::Percent) => {
               self.next();
               value /= 100.0;
            },
            _ => break,
         }
      }
      Ok(value)
   }

   fn arguments(&mut self) -> Result<Vec<f64>, String> {
      if self.next() != Some(Token::Open) {
         return Err("A function needs brackets, like sqrt(9)".to_owned());
      }
      let mut values = vec![self.expression()?];
      while self.peek() == Some(&Token::Comma) {
         self.next();
         values.push(self.expression()?);
      }
      if self.next() != Some(Token::Close) {
         return Err("A bracket is missing".to_owned());
      }
      Ok(values)
   }

   fn atom(&mut self) -> Result<f64, String> {
      match self.next() {
         Some(Token::Number(number)) => Ok(number),
         Some(Token::Open) => {
            let value = self.expression()?;
            if self.next() != Some(Token::Close) {
               return Err("A bracket is missing".to_owned());
            }
            Ok(value)
         },
         Some(Token::Name(name)) => self.named(&name),
         Some(_) => Err("Something is missing between the signs".to_owned()),
         None => Err("The calculation ends too early".to_owned()),
      }
   }

   fn named(&mut self, name: &str) -> Result<f64, String> {
      let constant = match name {
         "pi" | "π" => Some(std::f64::consts::PI),
         "e" => Some(std::f64::consts::E),
         "tau" => Some(std::f64::consts::TAU),
         "ans" => Some(self.last.ok_or("There is no earlier result yet")?),
         _ => None,
      };
      if let Some(value) = constant {
         return Ok(value);
      }
      let values = self.arguments()?;
      let one = || {
         if values.len() == 1 {
            Ok(values[0])
         } else {
            Err(format!("{name} takes one number"))
         }
      };
      let result = match name {
         "sqrt" => one()?.sqrt(),
         "cbrt" => one()?.cbrt(),
         "abs" => one()?.abs(),
         "round" => one()?.round(),
         "floor" => one()?.floor(),
         "ceil" => one()?.ceil(),
         "ln" => one()?.ln(),
         "log" | "lg" => {
            if values.len() == 2 {
               values[0].ln() / values[1].ln()
            } else {
               one()?.log10()
            }
         },
         "log2" => one()?.log2(),
         "exp" => one()?.exp(),
         "sin" => one()?.to_radians().sin(),
         "cos" => one()?.to_radians().cos(),
         "tan" => one()?.to_radians().tan(),
         "asin" => one()?.asin().to_degrees(),
         "acos" => one()?.acos().to_degrees(),
         "atan" => one()?.atan().to_degrees(),
         "min" => values.iter().copied().fold(f64::INFINITY, f64::min),
         "max" => values.iter().copied().fold(f64::NEG_INFINITY, f64::max),
         "avg" | "mean" => values.iter().sum::<f64>() / values.len() as f64,
         "sum" => values.iter().sum(),
         _ => return Err(format!("I don't know {name}")),
      };
      Ok(result)
   }
}

fn factorial(value: f64) -> Result<f64, String> {
   if value < 0.0 || value.fract() != 0.0 {
      return Err("Factorials only work for whole numbers from 0".to_owned());
   }
   if value > LARGEST_FACTORIAL {
      return Err("That factorial is too big".to_owned());
   }
   Ok((1..=value as u32).fold(1.0, |all, step| all * f64::from(step)))
}

fn evaluate(text: &str, last: Option<f64>) -> Result<f64, String> {
   let tokens = tokenize(text)?;
   if tokens.is_empty() {
      return Err("Type a calculation, like 12 * (3 + 4)".to_owned());
   }
   let mut parser = Parser {
      tokens,
      position: 0,
      depth: 0,
      last,
   };
   let value = parser.expression()?;
   if parser.position < parser.tokens.len() {
      return Err("Something after the calculation doesn't fit".to_owned());
   }
   if value.is_nan() {
      return Err("That has no answer in real numbers".to_owned());
   }
   if value.is_infinite() {
      return Err("The result is too big".to_owned());
   }
   Ok(value)
}

fn group(digits: &str) -> String {
   let mut out = String::new();
   for (index, digit) in digits.chars().enumerate() {
      if index > 0 && (digits.len() - index) % 3 == 0 {
         out.push(' ');
      }
      out.push(digit);
   }
   out
}

fn shown(value: f64) -> String {
   let value = if value == 0.0 { 0.0 } else { value };
   let magnitude = value.abs();
   if magnitude != 0.0 && !(1e-6..1e15).contains(&magnitude) {
      return format!("{value:.6e}");
   }
   let rounded = format!("{value:.10}");
   let trimmed = rounded.trim_end_matches('0').trim_end_matches('.');
   let (sign, body) = trimmed
      .strip_prefix('-')
      .map_or(("", trimmed), |body| ("-", body));
   let (whole, fraction) = body
      .split_once('.')
      .map_or((body, None), |(whole, fraction)| (whole, Some(fraction)));
   match fraction {
      Some(fraction) => format!("{sign}{}.{fraction}", group(whole)),
      None => format!("{sign}{}", group(whole)),
   }
}

fn option_text(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn option_flag(invocation: &Call, name: &str) -> bool {
   invocation
      .given
      .iter()
      .any(|argument| argument.0 == name && matches!(argument.1, Given::Truth(true)))
}

fn shape() -> Form {
   Form::Fields(vec![
      Field {
         name: "calculation".to_owned(),
         about: "Like 12 * (3 + 4), 2^10, sqrt(2), 15% or 80 + 19%".to_owned(),
         takes: Takes::Text,
         needed: true,
         longest: Some(LONGEST_INPUT),
         ..Default::default()
      },
      Field {
         name: "send".to_owned(),
         about: "Send the result into the chat instead of only showing it to you".to_owned(),
         takes: Takes::Truth,
         needed: false,
         ..Default::default()
      },
   ])
}

struct Calc;

#[velacord_sdk::plugin(
   description: "Works out calculations with /calc, from simple sums to powers, roots, percentages and angles, and shows the result only to you unless you choose to send it",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for Calc {
   async fn start() -> Result<(), String> {
      let command = commands::add(0u32, "calc", "Work out a calculation", None, &shape())
         .map_err(|err| format!("no /calc: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn run(_tag: u32, invocation: Call) -> commands::Answer {
      let Some(text) = option_text(&invocation, "calculation").filter(|text| !text.is_empty())
      else {
         screen::toast("Type a calculation, like 12 * (3 + 4)");
         return commands::Answer::Nothing;
      };
      let last = LAST.with_borrow(|last| *last);
      match evaluate(&text, last) {
         Ok(value) => {
            LAST.set(Some(value));
            let result = shown(value);
            if option_flag(&invocation, "send") {
               commands::Answer::Send(format!("{text} = {result}"))
            } else {
               commands::Answer::Reply(format!("`{text}` = **{result}**"))
            }
         },
         Err(reason) => {
            screen::toast(&reason);
            commands::Answer::Nothing
         },
      }
   }
}
