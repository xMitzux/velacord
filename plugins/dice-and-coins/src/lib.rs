use velacord_sdk::{
   chance::Dice,
   commands,
   commands::{
      Call,
      Field,
      Given,
      Slash,
   },
   screen,
};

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

velacord_sdk::options! {
   share = switch(on),
      "Share results in chat",
      "Send the result as a message so everyone sees it. When off, only you see it";
}

fn its_text(invocation: &Call, name: &str) -> Option<String> {
   invocation.given.iter().find_map(|argument| {
      match &argument.1 {
         Given::Text(text) if argument.0 == name => Some(text.trim().to_owned()),
         _ => None,
      }
   })
}

fn text_option(name: &str, description: &str, required: bool) -> Field {
   Field::text(name, description)
      .needed_if(required)
      .up_to(300)
}

struct Throw {
   count: u64,
   sides: u64,
   bonus: i64,
}

fn parse_throw(text: &str) -> Option<Throw> {
   let flat: String = text
      .chars()
      .filter(|letter| !letter.is_whitespace())
      .collect::<String>()
      .to_lowercase();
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
   let count = if count.is_empty() {
      1
   } else {
      count.parse().ok()?
   };
   let split = rest.find(['+', '-']).unwrap_or(rest.len());
   let sides = rest[..split].parse().ok()?;
   let bonus = if split < rest.len() {
      rest[split..].parse().ok()?
   } else {
      0
   };
   Some(Throw {
      count,
      sides,
      bonus,
   })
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
   let mut dice = Dice::default();
   let rolls: Vec<u64> = (0..throw.count)
      .map(|_| dice.below(throw.sides) + 1)
      .collect();
   let sum = rolls.iter().sum::<u64>() as i64 + throw.bonus;
   let label = match throw.bonus {
      0 => format!("{}d{}", throw.count, throw.sides),
      bonus if bonus > 0 => format!("{}d{}+{bonus}", throw.count, throw.sides),
      bonus => format!("{}d{}{bonus}", throw.count, throw.sides),
   };
   if rolls.len() == 1 && throw.bonus == 0 {
      return Ok(format!("🎲 {label} rolled **{sum}**"));
   }
   let mut parts = rolls
      .iter()
      .map(u64::to_string)
      .collect::<Vec<_>>()
      .join(" + ");
   if throw.bonus != 0 {
      parts = format!(
         "{parts} {} {}",
         if throw.bonus > 0 { "+" } else { "-" },
         throw.bonus.abs()
      );
   }
   Ok(format!("🎲 {label}: {parts} = **{sum}**"))
}

fn choose(text: &str) -> Result<String, &'static str> {
   let separator = if text.contains(',') {
      ','
   } else if text.contains('|') {
      '|'
   } else {
      ' '
   };
   let options: Vec<&str> = text
      .split(separator)
      .map(str::trim)
      .filter(|option| !option.is_empty())
      .take(MOST_CHOICES)
      .collect();
   if options.len() < 2 {
      return Err("Give at least two options, separated by commas");
   }
   let picked = options[Dice::default().place_in(&options)];
   Ok(format!(
      "🤔 Out of {}, I pick **{picked}**",
      options.join(", ")
   ))
}

fn eight_ball(question: &str) -> String {
   let answer = ANSWERS[Dice::default().place_in(&ANSWERS)];
   if question.is_empty() {
      format!("🎱 **{answer}**")
   } else {
      format!("🎱 {question}\n**{answer}**")
   }
}

fn deliver(text: String) -> commands::Answer {
   if Options::load().share {
      commands::Answer::Send(text)
   } else {
      commands::Answer::Reply(text)
   }
}

struct DiceAndCoins;

#[velacord_sdk::plugin(
   options: Options,
   description: "Adds /roll, /flip, /choose and /8ball for dice, coin flips, random picks and fortune answers in any chat",
   version: "1.0.1",
   author: "Velacord",
)]
impl Plugin for DiceAndCoins {
   async fn start() -> Result<(), String> {
      let commands = [
         (ROLL, "roll", "Roll dice, like 2d6 or d20+3", vec![
            text_option(
               "dice",
               "Like 2d6, d20 or 3d8+2. Leave empty for one normal die",
               false,
            ),
         ]),
         (FLIP, "flip", "Flip a coin", Vec::new()),
         (
            CHOOSE,
            "choose",
            "Let chance pick one of your options",
            vec![text_option(
               "options",
               "Options separated by commas, like pizza, sushi, tacos",
               true,
            )],
         ),
         (
            EIGHT_BALL,
            "8ball",
            "Ask the magic 8 ball a yes or no question",
            vec![text_option("question", "Your yes or no question", false)],
         ),
      ];
      let added = commands.map(|(tag, name, description, options)| {
         Slash::new(name, description).asks(options).offer(tag)
      });
      if !added.contains(&true) {
         return Err("none of the commands could be added".to_owned());
      }
      Ok(())
   }

   async fn run(tag: u32, invocation: Call) -> commands::Answer {
      match tag {
         ROLL => {
            match roll(&its_text(&invocation, "dice").unwrap_or_default()) {
               Ok(text) => deliver(text),
               Err(reason) => {
                  screen::toast(reason);
                  commands::Answer::Nothing
               },
            }
         },
         FLIP => {
            let side = if Dice::default().one_in(2) {
               "Heads"
            } else {
               "Tails"
            };
            deliver(format!("🪙 The coin landed on **{side}**"))
         },
         CHOOSE => {
            match choose(&its_text(&invocation, "options").unwrap_or_default()) {
               Ok(text) => deliver(text),
               Err(reason) => {
                  screen::toast(reason);
                  commands::Answer::Nothing
               },
            }
         },
         EIGHT_BALL => {
            deliver(eight_ball(
               &its_text(&invocation, "question").unwrap_or_default(),
            ))
         },
         _ => commands::Answer::Nothing,
      }
   }
}
