use phoenix_runtime::permissions::Permission;

pub(crate) const NOT_IN_THIS_VERSION: &str = "Not available in this Discord version yet";

pub(super) const OWN_RISK: &str = "Use at your own risk";

const KNOWN: &[(&str, &str)] = &[
   ("notfoundinthisbuild", NOT_IN_THIS_VERSION),
   ("notinthisbuild", NOT_IN_THIS_VERSION),
   ("noendpoint", NOT_IN_THIS_VERSION),
   ("notonthisplatform", "Doesn't run on this system"),
   ("unsupported", "Doesn't run on this system"),
   (
      "refused",
      "Discord said no to something this plugin tried to do",
   ),
   (
      "wrongkind",
      "This plugin asked Discord for something in the wrong way",
   ),
   (
      "permission",
      "This plugin tried to do something it did not ask permission for",
   ),
   (
      "notallowed",
      "This plugin tried to do something it did not ask permission for",
   ),
   (
      "outoffuel",
      "This plugin worked too hard and was stopped to keep Discord fast",
   ),
   (
      "fuel",
      "This plugin worked too hard and was stopped to keep Discord fast",
   ),
   ("timedout", "This plugin took too long and was stopped"),
   ("timeout", "This plugin took too long and was stopped"),
   (
      "toomanytraps",
      "This plugin crashed too often and was turned off",
   ),
   ("trap", "This plugin crashed"),
   ("unreachable", "This plugin crashed"),
   ("panicked", "This plugin crashed"),
   ("panic", "This plugin crashed"),
   (
      "nothread",
      "Velacord could not start a helper for this plugin",
   ),
   ("syntaxerror", "This plugin has a mistake in its code"),
   ("referenceerror", "This plugin has a mistake in its code"),
   ("typeerror", "This plugin has a mistake in its code"),
   ("minvelacord", "This plugin needs a newer Velacord"),
   ("loaderoutdated", "Update Velacord first, then try again"),
   ("network", "Could not reach the internet"),
   ("winhttp", "Could not reach the internet"),
   ("oserror12", "Could not reach the internet"),
   ("dns", "Could not reach the internet"),
   ("connection", "Could not reach the internet"),
   ("tls", "Could not make a safe connection"),
   ("notfound", "It was not found"),
   ("denied", "Windows did not allow access to the file"),
   ("badjson", "Its saved data is damaged"),
   ("disk", "Could not save to disk"),
   (
      "invalid",
      "Something about this plugin's request was not valid",
   ),
];

fn squash(text: &str) -> String {
   text
      .chars()
      .filter(char::is_ascii_alphanumeric)
      .map(|c| c.to_ascii_lowercase())
      .collect()
}

#[must_use]
pub(crate) fn error_sentence(raw: &str) -> String {
   let squashed = squash(raw);
   if squashed.is_empty() {
      return "Something went wrong".to_owned();
   }
   KNOWN
      .iter()
      .find(|(needle, _)| squashed.contains(needle))
      .map_or_else(
         || "Something went wrong".to_owned(),
         |(_, words)| (*words).to_owned(),
      )
}

#[must_use]
pub(crate) fn error_is_known(raw: &str) -> bool {
   let squashed = squash(raw);
   KNOWN.iter().any(|(needle, _)| squashed.contains(needle))
}

#[must_use]
pub(crate) fn error_details(raw: &str) -> Option<String> {
   if error_is_known(raw) {
      return None;
   }
   let line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
   let mut short: String = line.chars().take(160).collect();
   if short.len() < line.len() {
      short.push_str("...");
   }
   Some(short)
}

#[must_use]
pub(crate) fn with_reason(lead: &str, raw: &str, hint: &str) -> String {
   if error_is_known(raw) {
      return format!("{lead}. {}.", error_sentence(raw));
   }
   format!("{lead}. {hint}")
}

#[must_use]
pub(crate) const fn permission(permission: Permission) -> &'static str {
   match permission {
      Permission::Gateway => "Reads new messages and events",
      Permission::Rewrite => "Can change messages and events as they arrive",
      Permission::Outgoing => "Can change what Discord sends, like your status or voice state",
      Permission::DiscordRead => "Reads from your Discord account",
      Permission::DiscordWrite => "Can act on your Discord account (send, edit, delete)",
      Permission::Http => "Talks to the internet",
      Permission::Messages => "Reads and changes messages",
      Permission::Hooks => "Hooks deep into Discord",
      Permission::Audio => "Plays sounds and reads text aloud",
      Permission::Navigation => "Opens channels and messages for you",
      Permission::Presence => "Shows an activity on your profile",
      Permission::Voice => "Joins voice channels for you",
      Permission::Recording => "Records Discord's sound and your microphone",
      Permission::Sharing => "Starts and stops streams of your screen",
   }
}

#[must_use]
pub(crate) const fn permission_is_risky(permission: Permission) -> bool {
   matches!(
      permission,
      Permission::DiscordWrite
         | Permission::Hooks
         | Permission::Voice
         | Permission::Recording
         | Permission::Sharing
   )
}

#[must_use]
pub(crate) fn missing_sentence(parts: &[&str]) -> String {
   match parts {
      [] => NOT_IN_THIS_VERSION.to_owned(),
      [one] => format!("{NOT_IN_THIS_VERSION}: {one}"),
      [rest @ .., last] => format!("{NOT_IN_THIS_VERSION}: {} and {last}", rest.join(", ")),
   }
}

#[must_use]
pub(crate) fn plural(count: usize, one: &str, many: &str) -> String {
   if count == 1 {
      format!("1 {one}")
   } else {
      format!("{count} {many}")
   }
}

#[cfg(test)]
mod tests {
   use super::{
      NOT_IN_THIS_VERSION,
      error_details,
      error_sentence,
      missing_sentence,
   };

   #[test]
   fn build_errors_read_like_sentences() {
      for raw in [
         "not-found-in-this-build",
         "start: UiError::NotFoundInThisBuild",
         "ui error not_found_in_this_build (error 1)",
      ] {
         assert_eq!(error_sentence(raw), NOT_IN_THIS_VERSION, "{raw}");
         assert_eq!(error_details(raw), None, "{raw}");
      }
      assert_eq!(error_sentence(""), "Something went wrong");
      assert_eq!(
         error_details("weird thing happened\nmore"),
         Some("weird thing happened".to_owned())
      );
      assert_eq!(
         missing_sentence(&["avatar viewer", "forwarding"]),
         format!("{NOT_IN_THIS_VERSION}: avatar viewer and forwarding")
      );
   }
}
