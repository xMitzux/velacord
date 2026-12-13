use std::cell::RefCell;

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
   types::Place,
   ui::toast,
};

const PERMISSIONS: [(u32, &str, bool); 52] = [
   (0, "Create invites", false),
   (1, "Kick members", true),
   (2, "Ban members", true),
   (3, "Administrator", true),
   (4, "Manage channels", true),
   (5, "Manage server", true),
   (6, "Add reactions", false),
   (7, "View audit log", false),
   (8, "Priority speaker", false),
   (9, "Video and screen share", false),
   (10, "View channels", false),
   (11, "Send messages", false),
   (12, "Send text-to-speech messages", false),
   (13, "Manage messages", true),
   (14, "Embed links", false),
   (15, "Attach files", false),
   (16, "Read message history", false),
   (17, "Mention @everyone, @here and all roles", true),
   (18, "Use external emojis", false),
   (19, "View server insights", false),
   (20, "Connect to voice", false),
   (21, "Speak", false),
   (22, "Mute members", false),
   (23, "Deafen members", false),
   (24, "Move members", false),
   (25, "Use voice activity", false),
   (26, "Change own nickname", false),
   (27, "Manage nicknames", false),
   (28, "Manage roles", true),
   (29, "Manage webhooks", true),
   (30, "Manage emojis, stickers and sounds", false),
   (31, "Use app commands", false),
   (32, "Request to speak", false),
   (33, "Manage events", false),
   (34, "Manage threads", false),
   (35, "Create public threads", false),
   (36, "Create private threads", false),
   (37, "Use external stickers", false),
   (38, "Send messages in threads", false),
   (39, "Use activities", false),
   (40, "Time out members", true),
   (41, "View creator monetization analytics", false),
   (42, "Use soundboard", false),
   (43, "Create emojis, stickers and sounds", false),
   (44, "Create events", false),
   (45, "Use external sounds", false),
   (46, "Send voice messages", false),
   (48, "Set voice channel status", false),
   (49, "Create polls", false),
   (50, "Use external apps", false),
   (51, "Pin messages", false),
   (52, "Bypass slow mode", false),
];

thread_local! {
   static COMMAND: RefCell<Option<Command>> = const { RefCell::new(None) };
}

fn number_in(text: &str) -> Option<u64> {
   let text = text.trim();
   if text.contains("oauth2") && !text.contains("permissions=") {
      return None;
   }
   let start = text
      .find("permissions=")
      .map_or(0, |at| at + "permissions=".len());
   let digits: String = text[start..]
      .chars()
      .skip_while(|letter| !letter.is_ascii_digit())
      .take_while(char::is_ascii_digit)
      .collect();
   digits.parse().ok()
}

fn describe(bits: u64) -> String {
   if bits == 0 {
      return "**0** means no permissions at all.".to_owned();
   }
   let mut lines = Vec::new();
   let mut risky = 0;
   for bit in 0..64u32 {
      if bits & (1u64 << bit) == 0 {
         continue;
      }
      match PERMISSIONS.iter().find(|(known, _, _)| *known == bit) {
         Some((_, name, true)) => {
            risky += 1;
            lines.push(format!("⚠️ {name}"));
         },
         Some((_, name, false)) => lines.push(format!("• {name}")),
         None => lines.push(format!("• Unknown permission (bit {bit})")),
      }
   }
   let mut text = format!("**{bits}** gives {}:\n{}", plural(lines.len()), lines.join("\n"));
   if bits & (1 << 3) != 0 {
      text.push_str("\n\nAdministrator alone already allows everything, whatever else is listed.");
   } else if risky > 0 {
      text.push_str("\n\n⚠️ marks permissions that can do real damage in the wrong hands.");
   }
   text
}

fn plural(count: usize) -> String {
   if count == 1 { "1 permission".to_owned() } else { format!("{count} permissions") }
}

struct PermissionDecoder;

#[velacord_sdk::plugin(
   grants: [],
   description: "Adds /permissions, which turns a permission number or a bot invite link into a readable list and marks the risky ones",
   version: "1.0.0",
   author: "Velacord",
)]
impl Plugin for PermissionDecoder {
   async fn init() -> Result<(), String> {
      let shape = CommandShape::Options(vec![CommandOption {
         name: "value".to_owned(),
         description: "A permission number like 8, or a bot invite link".to_owned(),
         kind: OptionKind::Text,
         required: true,
         max_length: Some(500),
         ..Default::default()
      }]);
      let command = declare_command(0, "permissions", "Explain a permission number or bot invite link", None, &shape)
         .map_err(|err| format!("no /permissions: {err:?}"))?;
      COMMAND.set(Some(command));
      Ok(())
   }

   async fn invoked(_tag: u32, invocation: Invocation, _place: Place) -> Outcome {
      let typed = invocation
         .arguments
         .iter()
         .find_map(|argument| {
            match &argument.value {
               OptionValue::Text(text) if argument.name == "value" => Some(text.clone()),
               _ => None,
            }
         })
         .unwrap_or_default();
      match number_in(&typed) {
         Some(bits) => Outcome::Reply(describe(bits)),
         None => {
            if typed.contains("discord.com/oauth2") || typed.contains("discord.com/api/oauth2") {
               toast("This invite link asks for no permissions");
            } else {
               toast("Type a permission number like 8 or paste a bot invite link");
            }
            Outcome::None
         },
      }
   }
}
