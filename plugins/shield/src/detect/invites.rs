use std::sync::LazyLock;

use super::{
   fold::fold_name,
   pattern::Pattern,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteLevel {
   High,
   Medium,
   Ok,
}

#[derive(Clone, Debug)]
pub struct InviteFinding {
   pub high: bool,
   pub text: String,
}

#[derive(Clone, Debug)]
pub struct InviteAssessment {
   pub level:    InviteLevel,
   pub age_text: String,
   pub findings: Vec<InviteFinding>,
}

pub struct InviteInput<'a> {
   pub how_server_is_called: &'a str,
   pub guild_created_at:     i64,
   pub message_sent_at:      i64,
   pub verified:             bool,
   pub now:                  i64,
}

const ONE_DAY: i64 = 24 * 60 * 60 * 1000;
const TAKEOVER_SLACK_MS: i64 = 60 * 60 * 1000;

static BAIT_NAME: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(
      r"nitro|gift|giveaway|airdrop|free|steam|support|staff|official|verif|crypto|nft|robux|v-?bucks|mr\.?\s?beast|claim|reward|drop|skins?|cs2|csgo",
   )
});
static DISCORD_IN_NAME: LazyLock<Pattern> = LazyLock::new(|| Pattern::new("d[il]sc[o]rd"));
static OFFICIAL_WORDS: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::new("support|staff|team|admin|moderator|safety|trust|official|hypesquad|security|nitro")
});
static INVITE_LINK: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::new(
      r"(?:https?:\/\/)?(?:www\.)?(?:discord(?:app)?\.com\/invite|discord\.gg)\/([A-Za-z0-9-]{2,32})",
   )
});

pub const MAX_INVITES: usize = 5;

pub fn invite_codes(content: &str) -> Vec<String> {
   let mut codes: Vec<String> = Vec::new();
   for code in INVITE_LINK.all(content, 1) {
      if !codes.iter().any(|known| known == code) {
         codes.push(code.to_owned());
      }
   }
   codes.truncate(MAX_INVITES);
   codes
}

fn claims_to_be_discord(name: &str) -> bool {
   let folded = fold_name(name);
   folded == "discord" || (DISCORD_IN_NAME.test(&folded) && OFFICIAL_WORDS.test(&folded))
}

pub fn format_age(ms: i64) -> String {
   let days = ms.div_euclid(ONE_DAY);
   if days <= 0 {
      return "today".to_owned();
   }
   if days == 1 {
      return "yesterday".to_owned();
   }
   if days < 60 {
      return format!("{days} days ago");
   }
   let months = (days as f64 / 30.44).floor() as i64;
   if months < 24 {
      return format!("{months} months ago");
   }
   let years = (days as f64 / 365.25).floor() as i64;
   format!("{years} years ago")
}

pub fn assess_invite(input: &InviteInput<'_>) -> InviteAssessment {
   let mut findings = Vec::new();
   let age_ms = input.now - input.guild_created_at;
   let age_days = age_ms as f64 / ONE_DAY as f64;

   if input.guild_created_at > input.message_sent_at + TAKEOVER_SLACK_MS {
      findings.push(InviteFinding {
         high: true,
         text: "This invite was taken over: the server it leads to was created after this message was sent. Scammers re-register old invite links.".to_owned(),
      });
   }
   if !input.verified && claims_to_be_discord(input.how_server_is_called) {
      findings.push(InviteFinding {
         high: true,
         text: "Calls itself an official Discord server, but Discord hasn't verified it."
            .to_owned(),
      });
   }
   if age_days < 30.0 && BAIT_NAME.test(input.how_server_is_called) {
      findings.push(InviteFinding {
         high: age_days < 7.0,
         text: "A brand-new server about giveaways, Nitro, Steam or support: typical for scam servers that make you \"verify\" with a QR code or a command.".to_owned(),
      });
   }

   let level = if findings.iter().any(|finding| finding.high) {
      InviteLevel::High
   } else if findings.is_empty() {
      InviteLevel::Ok
   } else {
      InviteLevel::Medium
   };
   InviteAssessment {
      level,
      age_text: format_age(age_ms),
      findings,
   }
}
