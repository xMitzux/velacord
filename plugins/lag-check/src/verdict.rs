pub const SLOW_ANSWER_MS: u64 = 1_500;
pub const SLOW_PLUGIN_MS: u32 = 1_000;
pub const LATE_MESSAGE_MS: u64 = 3_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
   Took(u64),
   Failed,
}

impl Answer {
   pub const fn slow(self) -> bool {
      match self {
         Self::Took(ms) => ms >= SLOW_ANSWER_MS,
         Self::Failed => true,
      }
   }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
   pub plugin:  String,
   pub ms:      u32,
   pub sending: bool,
}

#[derive(Clone, Debug)]
pub struct Findings {
   pub discord:  Answer,
   pub internet: Answer,
   pub trouble:  Option<String>,
   pub late:     usize,
   pub held:     Option<Held>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
   Internet,
   Discord,
   Plugin,
   Connection,
   Nothing,
}

pub fn causes(findings: &Findings) -> Vec<Cause> {
   let mut found = Vec::new();
   let internet = findings.internet.slow() && findings.discord.slow();
   if internet {
      found.push(Cause::Internet);
   }
   if findings.trouble.is_some() || (findings.discord.slow() && !internet) {
      found.push(Cause::Discord);
   }
   if findings
      .held
      .as_ref()
      .is_some_and(|held| held.ms >= SLOW_PLUGIN_MS)
   {
      found.push(Cause::Plugin);
   }
   if found.is_empty() && findings.late > 0 {
      found.push(Cause::Connection);
   }
   if found.is_empty() {
      found.push(Cause::Nothing);
   }
   found
}

pub fn middle(mut answers: Vec<Answer>) -> Answer {
   answers.sort_by_key(|answer| {
      match answer {
         Answer::Took(ms) => *ms,
         Answer::Failed => u64::MAX,
      }
   });
   answers
      .get(answers.len() / 2)
      .copied()
      .unwrap_or(Answer::Failed)
}

pub fn seconds(ms: u64) -> String {
   if ms < 1_000 {
      return format!("{ms} ms");
   }
   format!("{}.{} s", ms / 1_000, ms % 1_000 / 100)
}
