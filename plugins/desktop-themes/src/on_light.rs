const TEXT: &[&str] = &[
   "app-message-embed-secondary-text",
   "chat-input-action-icon-active-tint",
   "input-text-default",
   "input-text-error-default",
   "reaction-text-active",
   "reaction-text-default",
   "reaction-text-hover",
   "reaction-text-reacted-default",
   "redesign-button-tertiary-pressed-text",
   "redesign-button-tertiary-text",
   "tablerow-icon-color-default",
   "text-code",
   "text-code-variable",
   "togglebutton-critical-icon-default",
   "togglebutton-critical-icon-hover",
   "togglebutton-icon-active",
   "togglebutton-icon-default",
   "togglebutton-icon-hover",
   "togglebutton-icon-only-icon-active",
   "togglebutton-icon-only-icon-default",
   "togglebutton-icon-only-icon-hover",
   "togglebutton-icon-only-icon-selected",
   "togglebutton-icon-only-icon-selected-hover",
   "togglebutton-icon-selected",
   "togglebutton-icon-selected-hover",
   "user-profile-about-me-heading-text",
];
const QUIET: &[&str] = &[
   "channel-icon",
   "channel-text-area-placeholder",
   "chat-input-action-button-icon-default-tint",
   "chat-input-icon-default-tint",
   "chat-text-muted",
   "control-icon-only-icon-default",
   "input-icon-default",
   "interactive-icon-default",
   "messages-item-channel-text-default",
   "redesign-channel-name-muted-text",
   "tab-label-text-default",
   "text-code-comment",
   "text-status-offline",
   "textbox-markdown-syntax",
   "voice-channel-user-limit-icon",
   "voice-channel-user-limit-text",
];
const RED: &[&str] = &[
   "control-critical-secondary-icon-active",
   "control-critical-secondary-icon-default",
   "control-critical-secondary-icon-hover",
   "control-critical-secondary-text-active",
   "control-critical-secondary-text-default",
   "control-critical-secondary-text-hover",
   "icon-feedback-critical",
   "icon-voice-disconnected",
   "icon-voice-muted",
   "text-code-deletion",
   "text-code-error",
   "text-code-keyword",
   "text-code-operator",
   "text-code-section",
   "text-feedback-critical",
   "text-status-dnd",
   "text-voice-disconnected",
   "togglebutton-critical-icon-active",
   "togglebutton-critical-icon-selected",
   "togglebutton-critical-icon-selected-hover",
];
const GREEN: &[&str] = &[
   "icon-feedback-positive",
   "icon-voice-connected",
   "icon-voice-speaking",
   "text-code-addition",
   "text-code-regexp",
   "text-code-string",
   "text-feedback-positive",
   "text-status-online",
   "text-voice-connected",
   "text-voice-speaking",
];
const BROWN: &[&str] = &[
   "icon-feedback-warning",
   "text-code-builtin",
   "text-code-decorator",
   "text-code-number",
   "text-feedback-warning",
   "text-status-idle",
];
const BLUE: &[&str] = &[
   "icon-feedback-info",
   "text-code-attribute",
   "text-code-bullet",
   "text-code-link",
   "text-code-namespace",
   "text-code-property",
   "text-code-title",
   "text-feedback-info",
];
const PINK: &[&str] = &["text-code-escape", "text-code-tag", "text-code-type"];
const PAGE: &[&str] = &[
   "channel-background-default",
   "chat-background",
   "panel-bg",
   "scrollbar-auto-scrollbar-color-track",
   "standalone-channel-content-background",
   "tab-bar-background",
];
const RAISED: &[&str] = &[
   "background-accent",
   "card-primary-pressed-bg",
   "card-secondary-pressed-bg",
   "chat-banner-bg",
   "custom-status-bubble-bg",
   "embed-background",
   "embed-background-alternate",
   "polls-normal-image-background",
   "redesign-input-control-active-bg",
   "share-chat-input-background",
   "voice-channel-user-limit-background",
];
const RED_ON_LIGHT: &str = "#ae0c2f";
const GREEN_ON_LIGHT: &str = "#27621a";
const BROWN_ON_LIGHT: &str = "#794d10";
const BLUE_ON_LIGHT: &str = "#094bcd";
const PINK_ON_LIGHT: &str = "#9f187b";
const FAINT_BOXES: &[(&str, &str)] = &[
   ("background-feedback-critical", RED_ON_LIGHT),
   ("background-feedback-info", BLUE_ON_LIGHT),
   ("background-feedback-positive", GREEN_ON_LIGHT),
];
const FAINT: &str = "1f";

pub struct OnLight<'color> {
   pub text:   &'color str,
   pub quiet:  &'color str,
   pub page:   &'color str,
   pub raised: &'color str,
}

impl OnLight<'_> {
   pub fn css(&self) -> String {
      let solid = [
         (TEXT, self.text),
         (QUIET, self.quiet),
         (PAGE, self.page),
         (RAISED, self.raised),
         (RED, RED_ON_LIGHT),
         (GREEN, GREEN_ON_LIGHT),
         (BROWN, BROWN_ON_LIGHT),
         (BLUE, BLUE_ON_LIGHT),
         (PINK, PINK_ON_LIGHT),
      ]
      .into_iter()
      .flat_map(|(names, color)| names.iter().map(move |name| format!(" --{name}: {color};")));
      let faint = FAINT_BOXES
         .iter()
         .map(|(name, color)| format!(" --{name}: {color}{FAINT};"));
      solid.chain(faint).collect()
   }
}
