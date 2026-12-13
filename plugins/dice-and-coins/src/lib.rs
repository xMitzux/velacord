mod words;

use std::cell::{
   Cell as Counter,
   RefCell,
};

use velacord::plugin::{
   commands::{
      Command,
      CommandOption,
      CommandShape,
      Invocation,
      OptionKind,
      OptionValue,
      Outcome,
      declare_command,
   },
   host::now,
   log::{
      Level,
      write,
   },
   types::Place,
   ui::toast,
};

use crate::words::Dice;

const MOST_DICE: u64 = 50;
const MOST_SIDES: u64 = 1000;
const MOST_CHOICES: usize = 25;

const ROLL: u32 = 1;
const FLIP: u32 = 2;
const CHOOSE: u32 = 3;
const EIGHT_BALL: u32 = 4;

const ANSWERS: [&str; 20] = [
   "It is certain.",
   "Without a doubt.",
   "Yes, definitely.",
   "You may rely on it.",
   "As I see it, yes.",
   "Most likely.",
   "Outlook good.",
   "Yes.",
   "Signs point to yes.",
   "Reply hazy, try again.",
   "Ask again later.",
   "Better not tell you now.",
   "Cannot predict now.",
   "Concentrate and ask again.",
   "Don't count on it.",
   "My reply is no.",
   "My sources say no.",
   "Outlook not so good.",
   "Very doubtful.",
   "No.",
];

#[derive(Clone, velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "share",
      title = "Share results in chat",
      description = "Send the result as a message so everyone sees it. When off, only you see it",
      default = true
   )]
   share: bool,
}

thread_local! {
   static COMMANDS: RefCell<Vec<Command>> = const { RefCell::new(Vec::new()) };
   static STIR: Counter<u64> = const { Counter::new(0) };
}

fn dice() -> Dice {
   let stir = STIR.get().wrapping_add(0x5851_F42D_4C95_7F2D);
   STIR.set(stir);
   Dice::new(now() ^ stir.rotate_left(17))
}

fn text_of(invocation: &Invocation, name: &str) -> Option<String> {
   invocation.arguments.iter().find_map(|argument| {
      match &argument.value {
         OptionValue::Text(text) if argument.name == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn text_option(name: &str, description: &str, required: bool) -> CommandOption {
   CommandOption {
      name: name.to_owned(),
      description: description.to_owned(),
      kind: OptionKind::Text,
      required,
      max_length: Some(300),
      ..Default::default()
   }
}

struct Throw {
   count: u64,
   sides: u64,
   bonus: i64,
}

fn parse_throw(text: &str) -> Option<Throw> {
   let flat: String = text.chars().filter(|letter| !letter.is_whitespace()).collect::<String>().to_lowercase();
   if flat.is_empty() {
      return Some(Throw {
         count: 1,
         sides: 6,
         bonus: 0,
      });
   }
   if let Ok(sides) = flat.parse::<u64>() {
      return Some(Throw {
         count: 1,
         sides,
         bonus: 0,
      });
   }
   let (count, rest) = flat.split_once('d')?;
   let count = if count.is_empty() { 1 } else { count.parse().ok()? };
   let split = rest.find(['+', '-']).unwrap_or(rest.len());
   let sides = rest[..split].parse().ok()?;
   let bonus = if split < rest.len() { rest[split..].parse().ok()? } else { 0 };
   Some(Throw { count, sides, bonus })
}

fn roll(text: &str) -> Result<String, &'static str> {
   let throw = parse_throw(text).ok_or("Write dice like 2d6, d20 or 3d8+2")?;
   if throw.count == 0 || throw.count > MOST_DICE {
      return Err("Roll between 1 and 50 dice at once");
   }
   if throw.sides < 2 || throw.sides > MOST_SIDES {
      return Err("A die needs between 2 and 1000 sides");
   }
   if throw.bonus.abs() > 10_000 {
      return Err("That bonus is a bit much");
   }
   let mut dice = dice();
   let rolls: Vec<u64> = (0..throw.count).map(|_| dice.below(throw.sides) + 1).collect();
   let sum = rolls.iter().sum::<u64>() as i64 + throw.bonus;
   let label = match throw.bonus {
      0 => format!("{}d{}", throw.count, throw.sides),
      bonus if bonus > 0 => format!("{}d{}+{bonus}", throw.count, throw.sides),
      bonus => format!("{}d{}{bonus}", throw.count, throw.sides),
   };
   if rolls.len() == 1 && throw.bonus == 0 {
      return Ok(format!("🎲 {label} rolled **{sum}**"));
   }
   let mut parts = rolls.iter().map(u64::to_string).collect::<Vec<_>>().join(" + ");
   if throw.bonus != 0 {
      parts = format!("{parts} {} {}", if throw.bonus > 0 { "+" } else { "-" }, throw.bonus.abs());
   }
   Ok(format!("🎲 {label}: {parts} = **{sum}**"))
}

fn choose(text: &str) -> Result<String, &'static str> {
   let separator = if text.contains(',') { ',' } else if text.contains('|') { '|' } else { ' ' };
   let options: Vec<&str> = text
      .split(separator)
      .map(str::trim)
      .filter(|option| !option.is_empty())
      .take(MOST_CHOICES)
      .collect();
   if options.len() < 2 {
      return Err("Give at least two options, separated by commas");
   }
   let picked = options[usize::try_from(dice().below(options.len() as u64)).unwrap_or(0)];
   Ok(format!("🤔 Out of {}, I pick **{picked}**", options.join(", ")))
}

fn eight_ball(question: &str) -> String {
   let answer = ANSWERS[usize::try_from(dice().below(ANSWERS.len() as u64)).unwrap_or(0)];
   if question.is_empty() {
      format!("🎱 **{answer}**")
   } else {
      format!("🎱 {question}\n**{answer}**")
   }
}

fn deliver(text: String) -> Outcome {
   if Options::load().share { Outcome::Send(text) } else { Outcome::Reply(text) }
}

struct DiceAndCoins;

#[velacord_sdk::plugin(
   grants: [],
   settings: Options,
   description: "Adds /roll, /flip, /choose and /8ball for dice, coin flips, random picks and fortune answers in any chat",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for DiceAndCoins {
   async fn init() -> Result<(), String> {
      let commands = [
         (
            ROLL,
            "roll",
            "Roll dice, like 2d6 or d20+3",
            vec![text_option("dice", "Like 2d6, d20 or 3d8+2. Leave empty for one normal die", false)],
         ),
         (FLIP, "flip", "Flip a coin", Vec::new()),
         (
            CHOOSE,
            "choose",
            "Let chance pick one of your options",
            vec![text_option("options", "Options separated by commas, like pizza, sushi, tacos", true)],
         ),
         (
            EIGHT_BALL,
            "8ball",
            "Ask the magic 8 ball a yes or no question",
            vec![text_option("question", "Your yes or no question", false)],
         ),
      ];
      let mut held = Vec::new();
      for (tag, name, description, options) in commands {
         match declare_command(tag, name, description, None, &CommandShape::Options(options)) {
            Ok(command) => held.push(command),
            Err(err) => write(Level::Warn, &format!("/{name} was not added: {err:?}")),
         }
      }
      if held.is_empty() {
         return Err("none of the commands could be added".to_owned());
      }
      COMMANDS.set(held);
      Ok(())
   }

   async fn invoked(tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      match tag {
         ROLL => {
            match roll(&text_of(&invocation, "dice").unwrap_or_default()) {
               Ok(text) => deliver(text),
               Err(reason) => {
                  toast(reason);
                  Outcome::None
               },
            }
         },
         FLIP => {
            let side = if dice().below(2) == 0 { "Heads" } else { "Tails" };
            deliver(format!("🪙 The coin landed on **{side}**"))
         },
         CHOOSE => {
            match choose(&text_of(&invocation, "options").unwrap_or_default()) {
               Ok(text) => deliver(text),
               Err(reason) => {
                  toast(reason);
                  Outcome::None
               },
            }
         },
         EIGHT_BALL => deliver(eight_ball(&text_of(&invocation, "question").unwrap_or_default())),
         _ => Outcome::None,
      }
   }
}
