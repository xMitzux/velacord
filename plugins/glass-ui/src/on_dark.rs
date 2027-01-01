const RAISED: &[&str] = &[
   "background-secondary-alt",
   "bg-surface-raised",
   "card-primary-pressed-bg",
   "card-secondary-pressed-bg",
   "channel-background-default",
   "chat-background",
   "chat-banner-bg",
   "custom-status-bubble-bg",
   "embed-background",
   "embed-background-alternate",
   "panel-bg",
   "polls-normal-image-background",
   "redesign-input-control-active-bg",
   "share-chat-input-background",
   "spoiler-revealed-background",
   "standalone-channel-content-background",
   "tab-bar-background",
   "user-profile-activity-toolbar-background",
   "user-profile-note-background-focus",
   "user-profile-toolbar-background",
   "voice-channel-user-limit-background",
];
const PLAIN: &[(&str, &[&str])] = &[
   ("#ffffff", &[
      "badge-expressive-background",
      "badge-expressive-border",
      "badge-inverted-background",
      "badge-inverted-border",
      "badge-secondary-text",
      "button-outline-primary-text",
      "chat-input-action-icon-active-tint",
      "control-expressive-background-default",
      "control-expressive-background-hover",
      "control-icon-only-icon-active",
      "control-icon-only-icon-hover",
      "control-secondary-icon-active",
      "control-secondary-icon-default",
      "control-secondary-icon-hover",
      "control-secondary-text-active",
      "control-secondary-text-default",
      "control-secondary-text-hover",
      "interactive-icon-active",
      "interactive-icon-hover",
      "interactive-text-hover",
      "logo-primary",
      "reaction-text-active",
      "reaction-text-hover",
      "redesign-channel-name-text",
      "switch-thumb-background-default",
      "tab-label-text-focused",
      "tablerow-icon-color-default",
      "tabs-indicator-overlay",
      "text-code",
      "text-code-variable",
      "togglebutton-icon-only-icon-active",
      "togglebutton-icon-only-icon-hover",
      "togglebutton-icon-only-icon-selected",
      "togglebutton-icon-only-icon-selected-hover",
      "togglebutton-icon-selected",
      "togglebutton-icon-selected-hover",
      "user-profile-about-me-heading-text",
   ]),
   ("#ffa09b", &[
      "border-feedback-critical",
      "control-critical-secondary-icon-active",
      "control-critical-secondary-icon-default",
      "control-critical-secondary-icon-hover",
      "control-critical-secondary-text-active",
      "control-critical-secondary-text-default",
      "control-critical-secondary-text-hover",
      "icon-feedback-critical",
      "icon-voice-disconnected",
      "input-border-error-default",
      "text-feedback-critical",
      "text-voice-disconnected",
   ]),
   ("#c5c6ca", &[
      "reaction-text-default",
      "tab-label-text-default",
      "voice-channel-user-limit-text",
   ]),
   ("#f3f3f4", &[
      "input-text-default",
      "input-text-error-default",
      "redesign-button-tertiary-text",
      "togglebutton-critical-icon-default",
      "togglebutton-critical-icon-hover",
      "togglebutton-icon-active",
      "togglebutton-icon-default",
      "togglebutton-icon-hover",
      "togglebutton-icon-only-icon-default",
   ]),
   ("#000000", &[
      "badge-inverted-text",
      "control-expressive-icon-active",
      "control-expressive-icon-default",
      "control-expressive-icon-hover",
      "control-expressive-text-active",
      "control-expressive-text-default",
      "control-expressive-text-hover",
      "status-warning-text",
   ]),
   ("#2f3035", &[
      "badge-expressive-text",
      "icon-invert",
      "switch-thumb-icon-default",
      "text-invert",
   ]),
   ("#9d9ea5", &[
      "chat-text-muted",
      "icon-status-offline",
      "spoiler-hidden-background-hover",
      "text-status-offline",
   ]),
   ("#abcfff", &[
      "text-code-attribute",
      "text-code-bullet",
      "text-code-link",
      "text-code-namespace",
   ]),
   ("#ffbdb9", &[
      "text-code-deletion",
      "text-code-error",
      "text-code-keyword",
      "text-code-section",
   ]),
   ("#7ecb94", &[
      "border-feedback-positive",
      "icon-feedback-positive",
      "text-feedback-positive",
   ]),
   ("#8ebefa", &[
      "border-feedback-info",
      "icon-feedback-info",
      "text-feedback-info",
   ]),
   ("#94a8ff", &[
      "icon-brand",
      "tabs-indicator-default",
      "text-brand",
   ]),
   ("#fcb529", &[
      "border-feedback-warning",
      "icon-feedback-warning",
      "text-feedback-warning",
   ]),
   ("#ffb6ed", &[
      "text-code-escape",
      "text-code-tag",
      "text-code-type",
   ]),
   ("#ffc252", &[
      "steam-review-text-mixed",
      "text-code-builtin",
      "text-code-decorator",
   ]),
   ("#3d9e60", &["icon-status-online", "text-status-online"]),
   ("#4f505a", &["interactive-muted", "thread-channel-spine"]),
   ("#595a63", &["slider-track-background", "spine-default"]),
   ("#73c48b", &["icon-voice-connected", "text-voice-connected"]),
   ("#76aff6", &["icon-link", "text-link"]),
   ("#8ca0fd", &[
      "control-brand-foreground",
      "control-brand-foreground-new",
   ]),
   ("#96dda9", &["text-code-regexp", "text-code-string"]),
   ("#999aa1", &["textbox-markdown-syntax"]),
   ("#fdb833", &["status-warning", "status-warning-background"]),
   ("#ffcb6e", &["icon-status-idle", "text-status-idle"]),
   ("#003873", &["notice-background-info"]),
   ("#00431e", &["notice-background-positive"]),
   ("#41424a", &["background-accent"]),
   ("#622a00", &["notice-background-warning"]),
   ("#6aa8f4", &["border-focus"]),
   ("#730e1b", &["notice-background-critical"]),
   ("#7ab2f7", &["steam-review-text-positive"]),
   ("#8edae1", &["text-code-property"]),
   ("#99e0ad", &["text-code-addition"]),
   ("#a0a9fa", &["badge-rare-text"]),
   ("#abacb2", &["redesign-channel-name-muted-text"]),
   ("#b3b3b9", &["text-code-comment"]),
   ("#babbc0", &["redesign-button-tertiary-pressed-text"]),
   ("#bccaff", &["text-code-title"]),
   ("#c1fcd1", &["notice-text-positive"]),
   ("#c9cace", &["badge-common-text"]),
   ("#ca9ef9", &["badge-epic-text"]),
   ("#cdd7ff", &["mention-foreground"]),
   ("#dfe4ff", &["reaction-text-reacted-default"]),
   ("#e5efff", &["notice-text-info"]),
   ("#efeff1", &["control-expressive-background-active"]),
   ("#fcc0a1", &["text-code-number"]),
   ("#fd8c87", &["steam-review-text-negative"]),
   ("#fe9242", &["badge-mythic-text"]),
   ("#ffcfcd", &["text-code-operator"]),
   ("#ffdedd", &["notice-text-critical"]),
   ("#ffe7cf", &["notice-text-warning"]),
   ("#ffffff14", &["input-border-readonly"]),
];

pub fn css(raised: &str) -> String {
   [(raised, RAISED)]
      .iter()
      .chain(PLAIN)
      .flat_map(|(color, names)| names.iter().map(move |name| format!(" --{name}: {color};")))
      .collect()
}

#[cfg(test)]
mod tests {
   use std::collections::HashSet;

   use super::*;

   #[test]
   fn every_name_is_set_once() {
      let css = css("#1e2029ff");
      let names: Vec<_> = css
         .split(';')
         .filter_map(|line| Some(line.split_once(':')?.0.trim()))
         .collect();
      let different: HashSet<_> = names.iter().collect();
      assert_eq!(names.len(), different.len());
      assert!(
         css.contains("--text-link: #76aff6;") && css.contains("--embed-background: #1e2029ff;")
      );
   }
}
