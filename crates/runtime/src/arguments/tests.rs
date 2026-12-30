use super::*;

fn needs(name: &str, kind: KindOfValue) -> ArgumentRule {
   ArgumentRule {
      kind,
      name: name.to_owned(),
      required: true,
      ..ArgumentRule::default()
   }
}

fn may(name: &str, kind: KindOfValue) -> ArgumentRule {
   ArgumentRule {
      required: false,
      ..needs(name, kind)
   }
}

fn choice(name: &str, value: Value) -> Choice {
   Choice {
      name: name.to_owned(),
      value,
   }
}

fn given(name: &str, value: Value) -> Argument {
   Argument {
      name: name.to_owned(),
      value,
   }
}

fn text(words: &str) -> Value {
   Value::Text(words.to_owned())
}

fn leaf(name: &str, parameters: Vec<ArgumentRule>) -> Subcommand {
   Subcommand {
      kind:        KindOfBranch::Leaf(parameters),
      name:        name.to_owned(),
      description: String::new(),
   }
}

fn group(name: &str, level: Vec<Subcommand>) -> Subcommand {
   Subcommand {
      kind: KindOfBranch::Group(level),
      ..leaf(name, Vec::new())
   }
}

fn values(parameters: &[ArgumentRule], line: &str) -> Result<Vec<Value>, String> {
   let arguments = parse(parameters, Input::Typed(line))?;
   Ok(arguments
      .into_iter()
      .map(|argument| argument.value)
      .collect())
}

fn told(parameters: &[ArgumentRule], line: &str) -> String {
   values(parameters, line).expect_err(line)
}

#[test]
fn every_kind_knows_its_name_and_number() {
   for (at, facts) in KINDS.iter().enumerate() {
      assert_eq!(facts.kind as usize, at);
      assert_eq!(KindOfValue::named(facts.name), Some(facts.kind));
   }
   let numbers = KINDS.iter().map(|facts| facts.kind.discord_type());
   assert_eq!(numbers.collect::<Vec<_>>(), [3, 4, 10, 5, 6, 7, 8, 9, 11]);
   assert_eq!(KindOfValue::named("text"), Some(KindOfValue::Text));
   assert_eq!(KindOfValue::named("Text"), None);
}

#[test]
fn declared_parameters_are_tidied() {
   let long = ArgumentRule {
      description: format!("  {}", "é".repeat(120)),
      ..may("b", KindOfValue::Text)
   };
   let tidy = validate(vec![needs(" Name ", KindOfValue::Text), long]).unwrap();
   assert_eq!((&*tidy[0].name, &*tidy[0].description), ("name", "name"));
   assert_eq!(tidy[1].description, "é".repeat(100));
}

#[test]
fn what_discord_would_refuse_is_refused() {
   use KindOfValue::{
      Channel,
      Integer,
      Number,
      Text,
      User,
   };
   let with = |kind, change: fn(&mut ArgumentRule)| {
      let mut parameter = may("a", kind);
      change(&mut parameter);
      vec![parameter]
   };
   for (parameters, message) in [
      (
         vec![may("", Text)],
         "parameter \"\" can't be named like that: 1 to 32 characters and no spaces",
      ),
      (
         vec![may("a b", Text)],
         "parameter \"a b\" can't be named like that",
      ),
      (
         vec![may("a", Text), may("A", Text)],
         "parameter \"a\" exists more than once",
      ),
      (
         vec![may("a", Text), needs("b", Text)],
         "\"b\" is required, so it can't follow",
      ),
      (
         vec![may("a", Text); 26],
         "a command can't have over 25 parameters",
      ),
      (
         with(User, |p| p.choices = vec![choice("x", Value::User(1))]),
         "a is for a user, choices don't work there",
      ),
      (
         with(Text, |p| p.choices = vec![choice("x", Value::Integer(1))]),
         "the choice \"x\" of a has to have a name and be text",
      ),
      (
         with(Text, |p| {
            p.choices = vec![choice(" ", Value::Text(String::new()))]
         }),
         "the choice \" \" of a has to have a name",
      ),
      (
         with(Integer, |p| {
            p.choices = vec![choice("x", Value::Integer(1)); 26]
         }),
         "a offers over 25 choices",
      ),
      (
         with(Text, |p| p.floor_value = Some(1.0)),
         "a is for text, a lowest and highest don't work there",
      ),
      (
         with(Integer, |p| p.max_chars = Some(1)),
         "a is for a whole number, a length doesn't work there",
      ),
      (
         with(User, |p| p.channel_types = vec![0]),
         "a is for a user, kinds of channels don't work there",
      ),
      (
         with(Channel, |p| p.suggested = true),
         "a can only suggest things if it's text",
      ),
      (
         with(Number, |p| {
            (p.floor_value, p.ceiling_value) = (Some(3.0), Some(1.0))
         }),
         "the lowest of a is above its highest",
      ),
      (
         with(Number, |p| p.ceiling_value = Some(f64::NAN)),
         "the lowest of a is above its highest",
      ),
      (
         with(Text, |p| (p.min_chars, p.max_chars) = (Some(3), Some(1))),
         "the lowest of a is above its highest",
      ),
   ] {
      let told = validate(parameters).expect_err(message);
      assert!(told.starts_with(message), "{told}");
   }
   assert!(
      validate(with(Number, |p| {
         p.choices = vec![choice("x", Value::Integer(1))]
      }))
      .is_ok()
   );
}

#[test]
fn typed_words_become_values() {
   use KindOfValue::{
      Attachment,
      Boolean,
      Channel,
      Integer,
      Mentionable,
      Number,
      Role,
      Text,
      User,
   };
   let line = [needs("n", Integer), may("rest", Text)];
   assert_eq!(values(&line, " 3  hello  there ").unwrap(), [
      Value::Integer(3),
      text("hello  there")
   ]);
   assert_eq!(values(&line, "3 \"a b\"").unwrap(), [
      Value::Integer(3),
      text("a b")
   ]);
   assert_eq!(
      values(&line, "3 \"a\" \"b\"").unwrap()[1],
      text("\"a\" \"b\"")
   );
   assert_eq!(values(&line, "3").unwrap(), [Value::Integer(3)]);
   assert_eq!(told(&line, ""), "n has to be filled in");
   assert_eq!(told(&line, "x"), "n needs a whole number, got \"x\"");
   assert_eq!(told(&line, "\"3"), "there's a quote without its end");

   for (kind, word, value) in [
      (User, "<@!12>", Value::User(12)),
      (User, "12", Value::User(12)),
      (Role, "<@&9>", Value::Role(9)),
      (Channel, "<#7>", Value::Channel(7)),
      (Mentionable, "<@&9>", Value::Mentionable(9)),
      (Boolean, "Yes", Value::Boolean(true)),
      (Boolean, "0", Value::Boolean(false)),
      (Number, "-2.5", Value::Number(-2.5)),
   ] {
      assert_eq!(values(&[needs("a", kind)], word), Ok(vec![value]), "{word}");
   }
   for (kind, word) in [
      (User, "<#12>"),
      (User, "+1"),
      (Role, "<@9>"),
      (Number, "inf"),
      (Boolean, "ja"),
   ] {
      assert!(told(&[needs("a", kind)], word).ends_with(&format!("got {word:?}")));
   }
   assert_eq!(
      told(&[needs("a", Attachment)], "x"),
      "a is a file, so typing can't fill it"
   );
   assert_eq!(
      told(&[needs("a", User)], "1 2"),
      "\"2\" is left over, the command has no place for it"
   );
   assert_eq!(values(&[], "  "), Ok(Vec::new()));
}

#[test]
fn picked_values_follow_the_declared_order() {
   let parameters = [
      needs("who", KindOfValue::Mentionable),
      needs("ratio", KindOfValue::Number),
      may("note", KindOfValue::Text),
   ];
   let ask = |given| parse(&parameters, Input::Picked(given));
   let full = vec![
      given("ratio", Value::Integer(2)),
      given("who", Value::Role(5)),
   ];
   assert_eq!(ask(full.clone()).unwrap(), [
      given("who", Value::Mentionable(5)),
      given("ratio", Value::Number(2.0)),
   ]);
   let with = |more| [full.clone(), vec![more]].concat();
   assert_eq!(
      ask(with(given("note", Value::Integer(7)))).unwrap()[2].value,
      text("7")
   );
   assert_eq!(
      ask(with(given("note", Value::Boolean(true)))).unwrap_err(),
      "note takes text"
   );
   assert_eq!(
      ask(with(given("x", Value::Integer(7)))).unwrap_err(),
      "the command knows no option called x"
   );
   assert_eq!(
      ask(full[..1].to_vec()).unwrap_err(),
      "who has to be filled in"
   );
}

#[test]
fn choices_and_bounds_hold() {
   let level = ArgumentRule {
      choices: vec![
         choice("Low", Value::Integer(1)),
         choice("9", Value::Integer(3)),
         choice("High", Value::Integer(9)),
      ],
      ..needs("level", KindOfValue::Number)
   };
   for (word, number) in [("low", 1.0), ("HIGH", 9.0), ("3", 3.0), ("9", 3.0)] {
      let level = std::slice::from_ref(&level);
      assert_eq!(values(level, word), Ok(vec![Value::Number(number)]));
   }
   assert_eq!(told(&[level], "5"), "level has to be one of Low, 9, High");

   let bounded = [
      ArgumentRule {
         floor_value: Some(0.5),
         ceiling_value: Some(2.0),
         ..needs("ratio", KindOfValue::Number)
      },
      ArgumentRule {
         min_chars: Some(2),
         max_chars: Some(3),
         ..may("tag", KindOfValue::Text)
      },
   ];
   assert!(values(&bounded, "2 äöü").is_ok());
   assert_eq!(told(&bounded, "0.4"), "ratio can't go below 0.5");
   assert_eq!(told(&bounded, "2.1"), "ratio can't go above 2");
   assert_eq!(
      told(&bounded, "1 a"),
      "tag is too short, it starts at 2 characters"
   );
   assert_eq!(
      told(&bounded, "1 abcd"),
      "tag is too long, it ends at 3 characters"
   );
}

fn notes() -> Vec<Subcommand> {
   let config = group("Config", vec![
      leaf("show", Vec::new()),
      leaf("set", vec![needs("n", KindOfValue::Integer)]),
   ]);
   check_branches(vec![
      leaf("add", vec![needs("who", KindOfValue::User)]),
      config,
   ])
   .unwrap()
}

#[test]
fn subcommands_are_checked_too() {
   for (level, message) in [
      (vec![], "a group can have 1 to 25 subcommands"),
      (
         vec![leaf("a", vec![]); 26],
         "a group can have 1 to 25 subcommands",
      ),
      (
         vec![leaf("a", vec![]), leaf("A", vec![])],
         "subcommand \"a\" exists more than once",
      ),
      (
         vec![leaf("a", vec![may("", KindOfValue::Text)])],
         "parameter \"\" can't be named like that",
      ),
      (
         vec![group("a", vec![group("b", vec![leaf("c", vec![])])])],
         "the group \"b\" is inside another one",
      ),
   ] {
      let told = check_branches(level).expect_err(message);
      assert!(told.starts_with(message), "{told}");
   }
   let paths = leaves(&notes()).into_iter().map(|leaf| leaf.path.join(" "));
   assert_eq!(paths.collect::<Vec<_>>(), [
      "add",
      "config show",
      "config set"
   ]);
}

#[test]
fn a_command_finds_its_leaf() {
   let notes = notes();
   let words = |line: &str| {
      line
         .split_whitespace()
         .map(str::to_owned)
         .collect::<Vec<_>>()
   };
   let run = |path: &str, input| {
      match Run::of(input, &words(path), Some(&[]), &notes) {
         Ok(Run::Invoked(run)) => Ok((run.path.join(" "), joined(&run.arguments))),
         Ok(Run::Text(text)) => panic!("{text}"),
         Err(err) => Err(err),
      }
   };
   let ok = |path: &str, words: &str| Ok((path.to_owned(), words.to_owned()));
   assert_eq!(run("", Input::Typed("ADD <@5>")), ok("add", "<@5>"));
   assert_eq!(
      run("config", Input::Typed("  set 4")),
      ok("config set", "4")
   );
   let four = || Input::Picked(vec![given("n", Value::Integer(4))]);
   assert_eq!(run("Config SET", four()), ok("config set", "4"));
   let paths = "say which one: add, config show, config set";
   assert_eq!(run("config", four()), Err(paths.to_owned()));
   assert_eq!(
      run("", Input::Typed("x")),
      Err("say which one: add, config".to_owned())
   );
   assert_eq!(
      run("config", Input::Typed("x")),
      Err("say which one: show, set".to_owned())
   );

   assert_eq!(
      rules_at(&[], &notes, &words("config set")).map(|found| found.len()),
      Some(1)
   );
   assert_eq!(rules_at(&[], &notes, &words("config")), None);
   assert_eq!(rules_at(&[], &[], &words("x")), None);
   assert_eq!(
      name_in_two(" //Notes  Config show"),
      ("notes".to_owned(), words("config show"))
   );
   assert_eq!(name_in_two("/"), (String::new(), Vec::new()));
}

#[test]
fn commands_without_parameters_get_the_text() {
   let of = |parameters, path: &[String], input| {
      match Run::of(input, path, parameters, &[]) {
         Ok(Run::Text(text)) => text,
         Ok(Run::Invoked(run)) => format!("{run:?}"),
         Err(err) => err,
      }
   };
   assert_eq!(of(None, &[], Input::Typed("  a  b ")), "a  b");
   let everything = vec![
      given("a", text("hi")),
      given("b", Value::User(1)),
      given("c", Value::Role(2)),
      given("d", Value::Channel(3)),
      given("e", Value::Number(-0.5)),
      given("f", Value::Boolean(true)),
      given("g", Value::Mentionable(4)),
   ];
   assert_eq!(
      of(None, &[], Input::Picked(everything)),
      "hi <@1> <@&2> <#3> -0.5 true 4"
   );
   assert_eq!(
      of(None, &["x".to_owned()], Input::Typed("")),
      "x isn't one of its subcommands"
   );
   assert_eq!(
      of(Some(&[]), &[], Input::Typed("")),
      "Invocation { path: [], arguments: [] }"
   );
}
