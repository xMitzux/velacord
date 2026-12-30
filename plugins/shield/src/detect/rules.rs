use std::{
   collections::HashMap,
   sync::LazyLock,
};

use super::{
   fold::fold_name,
   pattern::{
      Pattern,
      any,
   },
   url::Url,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
   High,
   Medium,
   Info,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
   pub id:       String,
   pub severity: Severity,
   pub text:     String,
}

impl Finding {
   pub fn new(id: &str, severity: Severity, text: impl Into<String>) -> Self {
      Self {
         id: id.to_owned(),
         severity,
         text: text.into(),
      }
   }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
   High,
   Medium,
}

#[derive(Clone, Debug)]
pub struct Analysis {
   pub level:    Level,
   pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, Default)]
pub struct Embed {
   pub title:       String,
   pub description: String,
   pub url:         String,
}

#[derive(Clone, Debug, Default)]
pub struct Author {
   pub username:     String,
   pub display_name: String,
   pub verified_bot: bool,
   pub created_at:   i64,
}

pub struct ScanInput<'a> {
   pub content:          String,
   pub attachments:      Vec<String>,
   pub embeds:           Vec<Embed>,
   pub author:           Author,
   pub is_dm:            bool,
   pub is_group:         bool,
   pub author_is_friend: bool,
   pub friend_names:     &'a HashMap<String, String>,
   pub now:              i64,
   pub new_account_days: i64,
}

struct TextRule {
   id:       &'static str,
   severity: Severity,
   bait:     bool,
   needs:    Option<Pattern>,
   patterns: Vec<Pattern>,
   text:     &'static str,
}

fn patterns(sources: &[&str]) -> Vec<Pattern> {
   sources
      .iter()
      .map(|source| Pattern::caseless(source))
      .collect()
}

fn rule(
   id: &'static str,
   severity: Severity,
   bait: bool,
   sources: &[&str],
   text: &'static str,
) -> TextRule {
   TextRule {
      id,
      severity,
      bait,
      needs: None,
      patterns: patterns(sources),
      text,
   }
}

static TEXT_RULES: LazyLock<Vec<TextRule>> = LazyLock::new(|| {
   vec![
      rule(
         "false-report",
         Severity::High,
         false,
         &[
            r"\b(?:accidental+y|by (?:a )?mistake|mistakenly|wrongly)\b.{0,40}\breport(?:ed)?\b",
            r"\breport(?:ed)? (?:you|your account)\b.{0,40}\b(?:accident|mistake)",
            r"\b(?:aus ?versehen|versehentlich)\b.{0,40}\b(?:gemeldet|reportet|report)",
            r"\b(?:gemeldet|reportet)\b.{0,30}\b(?:aus ?versehen|versehentlich)",
         ],
         "Claims they reported you by accident. This is the most common way Discord accounts get stolen: next they send you to a fake \"Discord support\".",
      ),
      rule(
         "fake-support",
         Severity::Medium,
         false,
         &[
            r"\bdiscord[\s-]*(?:staff|support|team|employees?|mods?|moderators?|admins?|trust\s*(?:and|&)\s*safety|t&s|security)\b",
            r"\bdiscord[\s-]*(?:mitarbeiter\w*|moderator(?:en)?)\b",
            r"\bhype\s?squad\s+(?:events?|team|staff)\b",
         ],
         "Mentions \"Discord staff\". Discord staff never contact you through DMs or friend requests.",
      ),
      rule(
         "code-request",
         Severity::High,
         false,
         &[
            r"\b(?:send|give|tell|share|type|read|forward|what(?:'s| is))\b.{0,40}\b(?:verification|2fa|two[- ]factor|backup|login|sms|e-?mail|auth(?:entication)?|security|\d[- ]?digit)[- ]?codes?\b",
            r"\b(?:schick|send|gib|sag|nenn|teil|schreib)\w*\b.{0,40}\b(?:bestätigungs|verifizierungs|sicherheits|anmelde|2fa|backup|sms|e-?mail|\d[- ]?stellig\w*)[- ]?codes?\b",
         ],
         "Asks for a code. Verification and backup codes let someone log in as you or take over your account.",
      ),
      rule(
         "email-change",
         Severity::Medium,
         false,
         &[
            r"\b(?:change|update|switch)\b.{0,25}\b(?:your |the |account )?e-?mail\b",
            r"\be-?mail(?:-?adresse)?\b.{0,25}\b(?:ändern|änderst|wechseln|umstellen)\b",
         ],
         "Asks you to change your email. Scammers have you switch it to theirs and then lock you out.",
      ),
      rule(
         "game-test",
         Severity::Medium,
         true,
         &[
            r"\b(?:test|try|play|download)\b.{0,20}\b(?:my|our)\b.{0,15}\b(?:new )?(?:game|beta|demo|launcher|program)\b",
            r"\b(?:made|making|created|developing|coded)\b.{0,15}\b(?:a|my|our)\b.{0,10}\bgame\b",
            r"\bbeta[- ]?test(?:er|ing)?\b",
            r"\b(?:test|teste|testen|probier|spiel)\w*\b.{0,20}\b(?:mein|meine|unser|unsere)\b.{0,15}\b(?:spiel|game|beta|demo|programm|launcher)\b",
            r"\b(?:hab|habe|haben)\b.{0,15}\b(?:ein|eigenes)\b.{0,10}\b(?:spiel|game)\b.{0,15}\b(?:gemacht|programmiert|entwickelt|erstellt)\b",
         ],
         "Asks you to test a game or program. These \"games\" are usually token loggers that steal your account, often sent from a friend's hacked account.",
      ),
      rule(
         "free-nitro",
         Severity::Medium,
         true,
         &[
            r"\b(?:free|gratis|kostenlos\w*)\b.{0,20}\bnitro\b",
            r"\bnitro\b.{0,25}\b(?:for free|giveaway|claim|airdrop|generator|gen)\b",
            r"\bnitro\b.{0,25}\b(?:geschenkt|verlosung|gewinnspiel)\b",
         ],
         "Offers free Nitro. Real Nitro gifts show up as a Discord gift card with an \"Accept\" button, never as something to claim on another site.",
      ),
      rule(
         "steam-scam",
         Severity::Medium,
         true,
         &[
            r"\b(?:steam|cs2|cs:?go)\b.{0,30}\b(?:gift ?card|giveaway|free skins?|trade ?offer)\b",
            r"\bfree\b.{0,10}\bskins?\b",
            r"(?:\$\s?\d{2,3}|\b\d{2,3}\s?\$)\s?(?:steam|gift)",
            r"\bvote for (?:my|our) (?:team|clan|stream)",
            r"\b(?:stimm|vote)\w*\b.{0,20}\b(?:mein|unser)\w*\s+(?:team|clan)\b",
         ],
         "Typical Steam scam: gift cards, free skins or \"vote for my team\" lead to fake Steam login pages.",
      ),
      rule(
         "crypto",
         Severity::Medium,
         true,
         &[
            r"\bairdrop\b",
            r"\bclaim\b.{0,20}\b(?:your )?(?:reward|prize|tokens?|airdrop|bonus)\b",
            r"\b(?:connect|verify|link)\b.{0,15}\b(?:your )?wallet\b",
            r"\b(?:seed|recovery|secret)\s+phrase\b",
            r"\bmr\.?\s?beast\b.{0,60}\b(?:giveaway|crypto|usdt|btc|eth|claim)\b",
            r"\b(?:giveaway|verlosung)\b.{0,40}\b(?:usdt|btc|eth|bitcoin|crypto|krypto)\b",
         ],
         "Crypto giveaway or airdrop. These empty your wallet: never connect a wallet or share a seed phrase.",
      ),
      rule(
         "money-back",
         Severity::Medium,
         false,
         &[
            r"\b(?:sent|transferred|paid)\b.{0,30}\b(?:by (?:a )?mistake|accidental+y|wrongly)\b",
            r"\b(?:send|give|pay) (?:it|the money) back\b",
            r"\b(?:aus ?versehen|versehentlich)\b.{0,30}\b(?:überwiesen|geschickt|gesendet|bezahlt)\b",
            r"\bzurück(?:überweisen|schicken|senden|zahlen)\b",
         ],
         "Says they sent you money by mistake. The payment is fake or gets reversed, and whatever you send back is gone.",
      ),
      rule(
         "qr-login",
         Severity::High,
         false,
         &[
            r"\b(?:scan|scanne)\w*\b.{0,30}\bqr\b",
            r"\bqr[- ]?codes?\b.{0,40}\b(?:verify|verification|claim|nitro|log ?in|reward|verifizier\w*|einlösen|scannen)\b",
         ],
         "Asks you to scan a QR code. Scanning a Discord QR code logs THEM into YOUR account, even with 2FA.",
      ),
      TextRule {
         needs: Some(Pattern::caseless(
            r"\b(?:verif\w*|human|robot|captcha|mensch|bestätig\w*)\b|\b(?:ctrl|strg)\s*\+\s*v\b",
         )),
         ..rule(
            "run-command",
            Severity::High,
            false,
            &[
               r"\bwin(?:dows)?(?:[\s-]*(?:key|taste))?\s*\+\s*r\b",
               r"\b(?:paste|füg|einfüg)\w*\b.{0,40}\b(?:run box|run dialog|powershell|terminal|cmd|command prompt|ausführen|eingabeaufforderung)\b",
               r"\b(?:powershell|cmd)(?:\.exe)?\s+-\w+",
            ],
            "Tells you to run a command to \"verify\" (Win+R, PowerShell). Steps like this install malware that steals your accounts.",
         )
      },
      rule(
         "token",
         Severity::Medium,
         false,
         &[
            r"\b(?:your|ur|dein\w*)\s+(?:discord\s+)?token\b",
            r"\bpaste\b.{0,30}\b(?:console|dev ?tools)\b",
            r"\b(?:ctrl|strg)\s*\+\s*shift\s*\+\s*i\b",
         ],
         "Mentions your token or the developer console. Your token is your login: whoever has it controls your account.",
      ),
   ]
});

const KNOWN_SITES: &[&str] = &[
   "discord.com",
   "discord.gg",
   "discord.gift",
   "discordapp.com",
   "discordapp.net",
   "steamcommunity.com",
   "steampowered.com",
   "epicgames.com",
   "roblox.com",
   "youtube.com",
   "youtu.be",
   "twitch.tv",
   "x.com",
   "twitter.com",
   "reddit.com",
   "github.com",
   "tenor.com",
];

static URL_IN_TEXT: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"https?:\/\/[^\s<>()]+"));

fn unknown_link_host(content: &str) -> Option<String> {
   for url in URL_IN_TEXT.all(content, 0) {
      let Some(parsed) = Url::parse(url) else {
         continue;
      };
      let host = parsed
         .host
         .strip_prefix("www.")
         .unwrap_or(&parsed.host)
         .to_owned();
      if !KNOWN_SITES
         .iter()
         .any(|site| host == *site || host.ends_with(&format!(".{site}")))
      {
         return Some(host);
      }
   }
   None
}

const PROGRAM_EXTENSIONS: &[&str] = &[
   "exe",
   "scr",
   "bat",
   "cmd",
   "com",
   "msi",
   "msix",
   "msp",
   "ps1",
   "psm1",
   "vbs",
   "vbe",
   "jse",
   "wsf",
   "wsh",
   "hta",
   "lnk",
   "pif",
   "reg",
   "cpl",
   "jar",
   "appx",
   "appxbundle",
   "apk",
   "dll",
   "scf",
   "url",
   "inf",
   "application",
   "gadget",
   "msc",
];
const SCRIPT_EXTENSIONS: &[&str] = &["js", "py", "pyw", "iso", "img", "vhd", "vhdx"];
const ARCHIVE_EXTENSIONS: &[&str] = &["zip", "rar", "7z", "tar", "gz", "tgz"];

pub static DISGUISE: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(r"\.(?:png|jpe?g|gif|webp|pdf|docx?|xlsx?|pptx?|txt|mp4|mp3|wav|mov)\s*\.\w+$")
});
pub static HIDDEN_DIRECTION: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new("[\u{200e}\u{200f}\u{202a}-\u{202e}\u{2066}-\u{2069}]"));
pub static PASSWORD_HINT: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"\b(?:password|passwort|kennwort|pw|pass)\b\s*[:=]"));
static EXTENSION: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"\.([a-z0-9]+)\s*$"));

pub fn extension_of(filename: &str) -> String {
   EXTENSION
      .first(filename, 1)
      .map(str::to_lowercase)
      .unwrap_or_default()
}

pub fn file_risk(filename: &str) -> Option<Finding> {
   let ext = extension_of(filename);
   if HIDDEN_DIRECTION.test(filename) {
      return Some(Finding::new(
         "file-disguised",
         Severity::High,
         format!(
            "\"{filename}\" hides its real file type with invisible characters. It's almost certainly malware."
         ),
      ));
   }
   if PROGRAM_EXTENSIONS.contains(&ext.as_str()) {
      if DISGUISE.test(filename) {
         return Some(Finding::new(
            "file-disguised",
            Severity::High,
            format!(
               "\"{filename}\" pretends to be a picture or document but is a program (.{ext})."
            ),
         ));
      }
      return Some(Finding::new(
         "file-program",
         Severity::High,
         format!(
            "\"{filename}\" is a program (.{ext}). Programs from chats are the most common way accounts get stolen, even when a friend sends them."
         ),
      ));
   }
   if SCRIPT_EXTENSIONS.contains(&ext.as_str()) {
      return Some(Finding::new(
         "file-script",
         Severity::Info,
         format!("Contains a script or disk image (.{ext})."),
      ));
   }
   if ARCHIVE_EXTENSIONS.contains(&ext.as_str()) {
      return Some(Finding::new(
         "file-archive",
         Severity::Info,
         format!("Contains an archive (.{ext}) that can hide programs."),
      ));
   }
   None
}

static DISCORD_IN_NAME: LazyLock<Pattern> = LazyLock::new(|| Pattern::new("d[il]sc[o]rd"));
static STAFF_IN_NAME: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::new(
      "support|staff|team|admin|moderator|safety|trust|official|hypesquad|security|system|service|helpdesk|employee|mitarbeiter",
   )
});
static HYPESQUAD_NAME: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::new("hypesquad(?:events|team|staff)"));

pub fn looks_like_discord_staff(name: &str) -> bool {
   let folded = fold_name(name);
   if folded == "discord" || HYPESQUAD_NAME.test(&folded) {
      return true;
   }
   DISCORD_IN_NAME.test(&folded) && STAFF_IN_NAME.test(&folded)
}

static OFFICIAL_GIFT_HOST: LazyLock<Pattern> = LazyLock::new(|| {
   Pattern::caseless(r"^(?:[\w-]+\.)*(?:discord\.com|discord\.gift|discordapp\.com)$")
});
static NITRO_WORD: LazyLock<Pattern> = LazyLock::new(|| Pattern::caseless(r"\bnitro\b"));
static GIFT_WORD: LazyLock<Pattern> =
   LazyLock::new(|| Pattern::caseless(r"\b(?:gift|free|claim|accept|giveaway|month)"));

fn host_of(url: &str) -> String {
   Url::parse(url).map(|url| url.host).unwrap_or_default()
}

pub const ONE_DAY: i64 = 24 * 60 * 60 * 1000;

pub fn analyze(input: &ScanInput<'_>) -> Option<Analysis> {
   let mut findings: Vec<Finding> = Vec::new();
   let mut add = |finding: Finding| {
      if !findings.iter().any(|known| known.id == finding.id) {
         findings.push(finding);
      }
   };

   let embed_text = input
      .embeds
      .iter()
      .map(|embed| format!("{}\n{}", embed.title, embed.description))
      .collect::<Vec<_>>()
      .join("\n");
   let text = format!("{}\n{embed_text}", input.content);
   let mut baited = false;
   for rule in TEXT_RULES.iter() {
      let matched =
         rule.needs.as_ref().is_none_or(|needs| needs.test(&text)) && any(&rule.patterns, &text);
      if !matched {
         continue;
      }
      add(Finding::new(rule.id, rule.severity, rule.text));
      baited |= rule.bait;
   }

   if baited && let Some(host) = unknown_link_host(&input.content) {
      add(Finding::new(
         "link",
         Severity::Info,
         format!("Links to {host}."),
      ));
   }

   let mut has_archive = false;
   for filename in &input.attachments {
      let Some(risk) = file_risk(filename) else {
         continue;
      };
      if risk.id == "file-archive" {
         has_archive = true;
      }
      add(risk);
   }
   if has_archive && PASSWORD_HINT.test(&input.content) {
      add(Finding::new(
         "file-password",
         Severity::High,
         "Sends a password-protected archive. The password is there so virus scanners can't look inside.",
      ));
   }

   for embed in &input.embeds {
      let embed_text = format!("{} {}", embed.title, embed.description);
      if NITRO_WORD.test(&embed_text)
         && GIFT_WORD.test(&embed_text)
         && !OFFICIAL_GIFT_HOST.test(&host_of(&embed.url))
      {
         add(Finding::new(
            "fake-nitro-embed",
            Severity::High,
            "Shows a fake Nitro gift. Real gifts come as a Discord gift card, not as a link preview.",
         ));
      }
   }

   let names = [&input.author.display_name, &input.author.username]
      .into_iter()
      .filter(|name| !name.is_empty())
      .collect::<Vec<_>>();
   if names.iter().any(|name| looks_like_discord_staff(name)) {
      add(Finding::new(
         "fake-staff",
         Severity::High,
         "The sender's name pretends to be Discord staff. Real Discord staff never message you here.",
      ));
   }

   if input.is_dm && !input.is_group && !input.author_is_friend {
      for name in &names {
         if let Some(friend) = input.friend_names.get(&fold_name(name)) {
            add(Finding::new(
               "copies-friend",
               Severity::High,
               format!("Uses the same name as your friend {friend}, but is a different account."),
            ));
            break;
         }
      }
      add(Finding::new(
         "stranger",
         Severity::Info,
         "Not on your friends list.",
      ));
   }

   let age_days = (input.now - input.author.created_at).div_euclid(ONE_DAY);
   if age_days >= 0 && age_days < input.new_account_days {
      let when = match age_days {
         0 => "today".to_owned(),
         1 => "yesterday".to_owned(),
         days => format!("{days} days ago"),
      };
      add(Finding::new(
         "new-account",
         Severity::Info,
         format!("The account was created {when}."),
      ));
   }

   let mut relevant = if input.author.verified_bot {
      findings
         .into_iter()
         .filter(|finding| finding.severity == Severity::High)
         .collect::<Vec<_>>()
   } else {
      findings
   };
   let count = |severity| {
      relevant
         .iter()
         .filter(|finding| finding.severity == severity)
         .count()
   };
   let (high, medium, info) = (
      count(Severity::High),
      count(Severity::Medium),
      count(Severity::Info),
   );

   if high == 0 && !(medium > 0 && (info > 0 || medium >= 2)) {
      return None;
   }
   relevant.sort_by_key(|finding| finding.severity);
   Some(Analysis {
      level:    if high > 0 { Level::High } else { Level::Medium },
      findings: relevant,
   })
}
