use self::Evidence::{
   RefTwin,
   Role,
   ValueTwin,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Evidence {
   ValueTwin,
   RefTwin,
   Role,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alias {
   pub from:     &'static str,
   pub to:       &'static [&'static str],
   pub evidence: Evidence,
}

const fn row(from: &'static str, evidence: Evidence, to: &'static [&'static str]) -> Alias {
   Alias { from, to, evidence }
}

pub static ALIASES: &[Alias] = &[
   row("text_normal", RefTwin, &["text_default"]),
   row("text_primary", RefTwin, &["text_default"]),
   row("header_primary", RefTwin, &[
      "mobile_text_heading_primary",
      "redesign_channel_name_text",
   ]),
   row("header_secondary", RefTwin, &["text_subtle"]),
   row("channels_default", Role, &[
      "redesign_channel_name_muted_text",
   ]),
   row("channel_icon", Role, &["redesign_channel_name_muted_text"]),
   row("interactive_normal", RefTwin, &[
      "interactive_text_default",
      "interactive_icon_default",
   ]),
   row("interactive_hover", RefTwin, &[
      "interactive_text_hover",
      "interactive_icon_hover",
   ]),
   row("interactive_active", RefTwin, &[
      "interactive_text_active",
      "interactive_icon_active",
   ]),
   row("interactive_text_muted", Role, &["interactive_muted"]),
   row("chat_background_default", Role, &[
      "channel_background_default",
      "standalone_channel_content_background",
   ]),
   row("background_primary", RefTwin, &[
      "background_base_low",
      "channel_background_default",
   ]),
   row("bg_base_primary", RefTwin, &["background_base_low"]),
   row("background_mobile_primary", Role, &[
      "channel_background_default",
   ]),
   row("chat_background", Role, &["channel_background_default"]),
   row("home_background", Role, &["background_base_low"]),
   row("background_secondary", RefTwin, &["background_base_lower"]),
   row("bg_base_secondary", RefTwin, &["background_base_lower"]),
   row("background_mobile_secondary", Role, &[
      "background_base_lower",
   ]),
   row("background_tertiary", Role, &["background_base_lowest"]),
   row("bg_base_tertiary", RefTwin, &["background_base_lowest"]),
   row("background_floating", RefTwin, &["background_surface_high"]),
   row("bg_surface_overlay", Role, &["background_surface_high"]),
   row("background_nested_floating", Role, &[
      "background_surface_highest",
   ]),
   row("background_surface_higher", Role, &[
      "background_surface_highest",
   ]),
   row("bg_backdrop", RefTwin, &["background_scrim"]),
   row("android_ripple", RefTwin, &[
      "mobile_android_button_background_ripple",
   ]),
   row("background_modifier_hover", RefTwin, &[
      "interactive_background_hover",
   ]),
   row("background_modifier_active", RefTwin, &[
      "interactive_background_active",
   ]),
   row("background_modifier_selected", RefTwin, &[
      "interactive_background_selected",
      "mobile_channel_item_background_selected",
   ]),
   row("background_message_hover", RefTwin, &[
      "message_background_hover",
   ]),
   row("background_mentioned", RefTwin, &[
      "message_mentioned_background_default",
   ]),
   row("background_mentioned_hover", RefTwin, &[
      "message_mentioned_background_hover",
   ]),
   row("background_modifier_accent", Role, &["border_subtle"]),
   row("app_border_frame", Role, &["app_frame_border"]),
   row("border_faint", Role, &["border_muted"]),
   row("focus_primary", Role, &["border_focus"]),
   row("channeltextarea_background", RefTwin, &[
      "chat_input_background",
      "mobile_chatinput_background_default",
      "mobile_chatinput_background_active",
   ]),
   row("chat_input_container_background", Role, &[
      "chat_input_background",
      "mobile_chatinput_background_default",
      "mobile_chatinput_background_active",
   ]),
   row("redesign_chat_input_background", RefTwin, &[
      "chat_input_background",
      "mobile_chatinput_background_default",
      "mobile_chatinput_background_active",
   ]),
   row("card_primary_bg", RefTwin, &["card_background_default"]),
   row("redesign_button_secondary_background", RefTwin, &[
      "control_secondary_background_default",
   ]),
   row("redesign_button_secondary_border", RefTwin, &[
      "control_secondary_border_default",
   ]),
   row("brand_500", Role, &["background_brand"]),
   row("brand_experiment", Role, &["background_brand"]),
   row("brand_600", Role, &["control_primary_background_active"]),
   row("button_filled_brand_background", Role, &[
      "control_primary_background_default",
   ]),
   row("button_filled_brand_background_active", Role, &[
      "control_primary_background_active",
   ]),
   row("button_filled_brand_text", Role, &[
      "control_primary_text_default",
   ]),
   row("background_base_low", ValueTwin, &[
      "mobile_command_bar_background",
      "mobile_floatingbar_background_scrim",
   ]),
   row("background_base_lower", ValueTwin, &[
      "channel_background_default",
      "standalone_channel_content_background",
      "mobile_keyboard_gap_background",
      "mobile_searchbar_gradient_background",
      "mobile_typing_indicator_background_default",
      "panel_bg",
   ]),
   row("background_base_lowest", ValueTwin, &[
      "mobile_voice_panel_background",
   ]),
   row("background_base_lowest", Role, &[
      "android_navigation_bar_background",
   ]),
   row("background_surface_high", ValueTwin, &[
      "mobile_actionsheet_background",
      "mobile_actionsheet_gradient_background_default",
      "mobile_alert_background_default",
      "mobile_coachmark_background_default",
      "mobile_command_categories_background",
      "mobile_expression_picker_background_default",
      "mobile_floatingbar_background",
      "mobile_keyboard_panel_background",
      "mobile_voice_message_recording_lock_background_default",
   ]),
   row("background_surface_highest", Role, &[
      "mobile_floatingbar_background_higher",
      "mobile_floatingbar_background_nameplate",
      "mobile_toast_background_default",
   ]),
   row("card_background_default", ValueTwin, &[
      "embed_background",
      "embed_background_alternate",
      "mobile_embed_background_default",
      "mobile_thread_embed_background",
      "chat_banner_bg",
   ]),
   row("input_background_default", ValueTwin, &[
      "chat_input_background",
   ]),
   row("input_background_default", Role, &[
      "mobile_chatinput_background_default",
      "mobile_chatinput_background_active",
   ]),
   row("background_mod_subtle", ValueTwin, &[
      "interactive_background_hover",
      "message_background_hover",
      "card_secondary_background_default",
      "control_secondary_background_default",
      "guild_folder_background",
      "mobile_emoji_button_background",
      "mobile_guildbar_icon_background_default",
      "mobile_segmented_control_background",
      "reaction_background_default",
   ]),
   row("background_mod_normal", ValueTwin, &[
      "interactive_background_active",
      "badge_secondary_background",
   ]),
   row("background_mod_strong", ValueTwin, &[
      "interactive_background_selected",
      "mobile_channel_item_background_selected",
      "mobile_segmented_control_indicator_background",
      "control_secondary_background_active",
      "card_secondary_background_active",
      "redesign_button_tertiary_pressed_background",
   ]),
   row("background_brand", ValueTwin, &[
      "activity_timebar_progress_background",
      "badge_primary_background",
      "badge_primary_border",
      "chat_input_send_button_active_background",
      "checkbox_background_selected_default",
      "input_border_active",
      "interactive_accent_background_selected",
      "mobile_voice_message_recording_lock_background_active",
      "progressbar_indicator_background",
      "reaction_border_reacted_default",
      "redesign_input_control_selected",
      "slider_indicator_background",
      "switch_background_selected_default",
      "togglebutton_border_selected",
   ]),
   row("control_primary_background_active", ValueTwin, &[
      "interactive_accent_background_active",
   ]),
   row("control_primary_text_default", ValueTwin, &[
      "badge_primary_text",
      "chat_input_send_button_icon_active_tint",
      "checkbox_icon_active",
      "switch_thumb_background_selected_default",
   ]),
   row("mention_background", ValueTwin, &[
      "reaction_background_reacted_default",
   ]),
   row("text_strong", ValueTwin, &[
      "mobile_text_heading_primary",
      "mobile_header_icon_default",
      "chat_input_action_icon_active_tint",
      "tablerow_icon_color_default",
      "user_profile_about_me_heading_text",
   ]),
   row("text_default", ValueTwin, &[
      "input_text_default",
      "redesign_button_tertiary_text",
      "togglebutton_icon_default",
      "togglebutton_icon_only_icon_default",
   ]),
   row("text_muted", ValueTwin, &[
      "redesign_channel_name_muted_text",
   ]),
   row("text_subtle", ValueTwin, &[
      "chat_input_action_button_icon_default_tint",
      "chat_input_icon_default_tint",
      "input_icon_default",
      "mobile_guildbar_icon_default",
      "mobile_unreadbar_text_default",
      "reaction_text_default",
   ]),
   row("interactive_text_default", ValueTwin, &[
      "interactive_icon_default",
      "control_icon_only_icon_default",
   ]),
   row("border_subtle", ValueTwin, &[
      "app_frame_border",
      "card_border_default",
      "chat_border",
      "mobile_chatinput_border_active",
      "mobile_coachmark_border_default",
      "reaction_border_default",
      "standalone_channel_header_border",
   ]),
   row("border_subtle", Role, &[
      "mobile_chatinput_border_default",
      "mobile_command_bar_divider",
   ]),
   row("border_strong", ValueTwin, &["mobile_header_border"]),
];
