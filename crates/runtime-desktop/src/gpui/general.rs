#[cfg(any(windows, target_os = "linux"))]
use std::sync::PoisonError;
use std::sync::{
   Arc,
   OnceLock,
};

use phoenix_runtime::update::{
   self,
   Channel,
};

use super::{
   Action,
   BtnSize,
   BtnVariant,
   Builder,
   ChannelStep,
   RELEASE,
   RawDiv,
};
#[cfg(any(windows, target_os = "linux"))]
use super::{
   DiscordStep,
   SELECT_FN_VTBL,
   UI_STATE,
   fraction,
   native_select,
   register_action,
};

pub(super) const SERVER_INVITE: &str = "https://velacord.dev";

pub(super) fn render_tab(b: &Builder, mut root: RawDiv) -> RawDiv {
   root = heading(
      b,
      root,
      if insider() {
         "Developer"
      } else {
         "Troubleshooting"
      },
   );
   root = b.push_div(root, developer_card(b));
   root = heading(b, root, "Startup");
   root = b.push_div(root, startup_card(b));
   #[cfg(windows)]
   {
      root = heading(b, root, "Performance");
      root = b.push_div(root, performance_card(b));
   }
   root = heading(b, root, "Uninstall");
   root = b.push_div(root, uninstall_card(b));
   root
}

fn heading(b: &Builder, mut root: RawDiv, title: &str) -> RawDiv {
   if let Some(label) = b.text_line_weighted(title, b.theme.muted, 13.0, Some(600.0)) {
      root = b.push_div(root, label);
   }
   root
}

fn insider() -> bool {
   std::env::var_os("VELACORD_DEVTOOLS").is_some()
      || phoenix_runtime::state().is_some_and(|state| state.home.join("team-access").is_file())
}

fn developer_card(b: &Builder) -> RawDiv {
   let mut dev_card = b.card(12.0, 16.0, 8.0, 0.20);
   if insider() {
      dev_card = b.push_div(
         dev_card,
         b.switch_row(
            "velacord-staff-unlock",
            "Staff Unlock",
            Some("Unlock Discord staff-only settings, experiments, and internal developer menus."),
            phoenix_runtime::staff_enabled(),
            Action::ToggleStaff,
         ),
      );
      dev_card = b.push_div(dev_card, b.divider());
      dev_card = b.push_div(
         dev_card,
         b.switch_row(
            "velacord-developer-mode",
            "Developer Mode",
            Some(
               "Unlock unsupported options such as installing any Windows Discord build from \
                manifests. You will not receive support while this is enabled.",
            ),
            crate::config::load().developer_mode,
            Action::ToggleDeveloperMode,
         ),
      );
      dev_card = b.push_div(dev_card, b.divider());
      dev_card = b.push_div(
         dev_card,
         b.action_row(
            "velacord-open-devtools",
            "Runtime Console & DevTools",
            &format!(
               "See live logs, network requests and plugins ({}).",
               phoenix_ui_desktop::DEVTOOLS_SHORTCUT
            ),
            "Open DevTools",
            BtnVariant::Secondary,
            BtnSize::Medium,
            Action::OpenDevTools,
         ),
      );
      dev_card = b.push_div(dev_card, b.divider());
   }
   let (desc, button, action) = if crate::safe_mode::features_off() {
      (
         "Discord crashed twice in a row, so Velacord is paused. It turns back on by itself with \
          its next update. Restart to try it now.",
         "Restart Normally",
         Action::RestartVelacord,
      )
   } else if crate::safe_mode::reason().is_some() {
      (
         "Plugins are off for this start. Restart to load them again.",
         "Restart Normally",
         Action::RestartVelacord,
      )
   } else {
      (
         "Restart Discord with every plugin off for one start, to find one that crashes or \
          freezes it. Your plugin choices are kept.",
         "Restart Without Plugins",
         Action::RestartWithoutPlugins,
      )
   };
   dev_card = b.push_div(
      dev_card,
      b.action_row(
         "velacord-safe-mode",
         "Safe Mode",
         desc,
         button,
         BtnVariant::Secondary,
         BtnSize::Medium,
         action,
      ),
   );
   dev_card
}

fn uninstall_card(b: &Builder) -> RawDiv {
   let card = b.card(12.0, 16.0, 8.0, 0.20);
   b.push_div(
      card,
      b.action_row(
         "velacord-uninstall",
         "Uninstall Velacord",
         "Remove Velacord from this computer. Discord and your login stay. You are asked first, \
          and you choose if your settings are deleted too.",
         "Uninstall",
         BtnVariant::Critical,
         BtnSize::Medium,
         Action::UninstallVelacord,
      ),
   )
}

#[cfg(windows)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Frames {
   InFront,
   Behind,
}

#[cfg(windows)]
pub(super) fn set_frames(which: Frames, frames: u16) {
   let change = |frames| {
      crate::config::update(|config| {
         match which {
            Frames::InFront => config.front_frames = frames,
            Frames::Behind => config.behind_frames = frames,
         }
      });
   };
   change(frames);
   if !crate::frame_limit::follow_settings() {
      change(0);
      phoenix_ui_desktop::toast("Velacord can't change how often Discord draws on this PC.");
   }
   UI_STATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .frames_open = None;
   std::thread::spawn(crate::config::save_or_report);
   crate::settings::refresh();
}

#[cfg(windows)]
fn frames_row(
   b: &Builder,
   which: Frames,
   id: &str,
   text: [&str; 2],
   now: u16,
   options: &[(&str, u16)],
) -> RawDiv {
   let chosen = options.iter().position(|&(_, frames)| frames == now);
   let names = options.iter().map(|&(name, _)| name).collect::<Vec<_>>();
   let mut row = b.h_row(16.0, true);
   b.style_div(&mut row, |s| s.pad_xy(0.0, 10.0));
   let mut about = b.push_div(b.raw_div(), b.text_block(text[0], text[1]));
   b.style_div(&mut about, |s| s.length(s.at.size[0], fraction(0.66)));
   row = b.push_div(row, about);
   let choose = register_action(Action::Choose(
      options
         .iter()
         .map(|&(_, frames)| Action::SetFrames(which, frames))
         .collect(),
   ));
   if b.sym.div_push_any.is_some()
      && let Some(mut select) = native_select(id, &names, chosen, &raw const SELECT_FN_VTBL, choose)
   {
      let mut wrap = b.raw_div();
      b.style_div(&mut wrap, |s| s.length(s.at.size[0], fraction(0.3)));
      if b.push_any(&mut wrap, &mut select) {
         return b.push_div(row, wrap);
      }
   }
   let open = UI_STATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .frames_open
      == Some(which);
   let labels = names
      .iter()
      .enumerate()
      .map(|(at, &name)| (name, Some(at) == chosen))
      .collect::<Vec<_>>();
   let shown = chosen.map_or(names[0], |at| names[at]);
   let (picker, menu) = b.dropdown(shown, open, &labels, false, |div, at| {
      b.clickable(
         div,
         at.map_or(Action::ToggleFramesMenu(which), |at| {
            Action::SetFrames(which, options[at].1)
         }),
      )
   });
   let mut stack = b.push_div(b.v_stack(8.0), row);
   stack = b.push_div(stack, picker);
   match menu {
      Some(menu) => b.push_div(stack, menu),
      None => stack,
   }
}

#[cfg(windows)]
fn performance_card(b: &Builder) -> RawDiv {
   let config = crate::config::load();
   let mut card = b.card(12.0, 16.0, 8.0, 0.20);
   card = b.push_div(
      card,
      b.switch_row(
         "velacord-low-memory",
         "Keep memory use low",
         Some(
            "Hands memory Discord isn't using back to Windows, also while Discord is open or you \
             are in a call. Nothing is lost, Windows brings it back when Discord needs it.",
         ),
         config.low_memory,
         Action::SetStartupSetting(|config, on| config.low_memory = on),
      ),
   );
   card = b.push_div(card, b.divider());
   card = b.push_div(
      card,
      frames_row(
         b,
         Frames::InFront,
         "velacord-frames-front",
         [
            "Frame rate while you use Discord",
            "How often Discord draws at most, roughly. Lower saves processor and graphics card \
             time, higher looks smoother when you scroll.",
         ],
         config.front_frames,
         &[("No limit", 0), ("60 FPS", 60), ("30 FPS", 30)],
      ),
   );
   card = b.push_div(card, b.divider());
   b.push_div(
      card,
      frames_row(
         b,
         Frames::Behind,
         "velacord-frames-behind",
         [
            "Frame rate while you use another app",
            "The same while a game or another app is in front. Streams and videos you watch on \
             the side run at this rate too.",
         ],
         config.behind_frames,
         &[
            ("Same as above", 0),
            ("60 FPS", 60),
            ("30 FPS", 30),
            ("15 FPS", 15),
         ],
      ),
   )
}

fn startup_card(b: &Builder) -> RawDiv {
   let config = crate::config::load();
   let mut start_card = b.card(12.0, 16.0, 8.0, 0.20);
   start_card = b.push_div(
      start_card,
      b.switch_row(
         "velacord-auto-start",
         "Start Velacord on login",
         Some("Open Discord with Velacord when you sign in to your computer."),
         config.auto_start,
         Action::SetStartupSetting(|config, on| config.auto_start = on),
      ),
   );
   #[cfg(windows)]
   {
      start_card = b.push_div(start_card, b.divider());
      start_card = b.push_div(
         start_card,
         b.switch_row(
            "velacord-start-minimized",
            "Start minimized on login",
            Some("Open Discord in the system tray when Velacord starts at Windows sign-in."),
            config.start_minimized,
            Action::SetStartupSetting(|config, on| config.start_minimized = on),
         ),
      );
   }
   start_card = b.push_div(start_card, b.divider());
   start_card = b.push_div(
      start_card,
      b.switch_row(
         "velacord-auto-update",
         "Auto-update Velacord",
         Some(
            "Gets the newest Velacord when the launcher starts Discord. Plugins update on their \
             own, checked every hour. If an update wants more access, it asks you first.",
         ),
         config.auto_update,
         Action::SetStartupSetting(|config, on| config.auto_update = on),
      ),
   );
   let failed = crate::health::snapshot().feature_failures();
   if !failed.is_empty() {
      let names =
         crate::health::friendly_list(&failed.iter().map(|patch| patch.name).collect::<Vec<_>>());
      start_card = b.push_div(start_card, b.divider());
      start_card = b.push_div(
         start_card,
         b.text_block(
            "Discord version check",
            &format!(
               "A few extras are not available in this Discord version yet: {names}. Everything \
                else works, and they come back on their own once Velacord supports this version."
            ),
         ),
      );
   }
   start_card
}

pub(super) fn updater_card(b: &Builder) -> RawDiv {
   let (desc, button, variant, action) = update_state();
   let mut card = b.card(10.0, 16.0, 8.0, 0.20);
   card = b.push_div(
      card,
      b.action_row(
         "velacord-updates",
         "Velacord Updates",
         &desc,
         button,
         variant,
         BtnSize::Medium,
         action,
      ),
   );
   card = b.push_div(b.push_div(card, b.divider()), channel_row(b));
   #[cfg(any(windows, target_os = "linux"))]
   {
      if !matches!(
         crate::channel_gate::gate(),
         crate::channel_gate::Gate::Staging(_)
      ) {
         card = b.push_div(b.push_div(card, b.divider()), discord_row(b));
      }
      if crate::config::load().developer_mode {
         card = b.push_div(b.push_div(card, b.divider()), discord_manifest_row(b));
      }
   }
   #[cfg(target_os = "macos")]
   if let Some(row) = discord_info_row(b) {
      card = b.push_div(b.push_div(card, b.divider()), row);
   }
   card = b.push_div(b.push_div(card, b.divider()), server_row(b));
   card
}

fn channel_row(b: &Builder) -> RawDiv {
   use crate::channel_gate::Gate;

   let chosen = crate::config::load().channel;
   let active = update::channel();
   let gate = crate::channel_gate::gate();
   let desc = match (&gate, chosen, active) {
      (Gate::Checking, ..) => "Checking which Discord build Prerelease needs...".to_owned(),
      (_, Channel::Stable, Channel::Stable) => {
         "Get Velacord builds from the prerelease branch before they reach a release. They can \
          break: if one won't start, run Velacord's installer or launcher with --channel stable."
            .to_owned()
      },
      (_, Channel::Prerelease, Channel::Prerelease) => {
         format!(
            "On the prerelease channel (build {}). Turn this off to go back to Stable.",
            update::VERSION
         )
      },
      _ => {
         format!(
            "On {} until Discord restarts, then {}.",
            active.label(),
            chosen.label()
         )
      },
   };
   let switch = b.switch_row(
      "velacord-prerelease",
      "Prerelease Channel",
      Some(&desc),
      chosen == Channel::Prerelease,
      Action::SetPrerelease,
   );
   let mut stack = b.v_stack(8.0);
   stack = b.push_div(stack, switch);
   stack = channel_prompt(b, stack, &gate);
   if chosen == active {
      return stack;
   }
   #[cfg(any(windows, target_os = "linux"))]
   let restart = if matches!(
      crate::discord_update::state(),
      crate::discord_update::State::Ready(_)
   ) {
      Action::DiscordUpdate(DiscordStep::Restart)
   } else {
      Action::RestartVelacord
   };
   #[cfg(not(any(windows, target_os = "linux")))]
   let restart = Action::RestartVelacord;
   b.push_div(
      stack,
      b.action_row(
         "velacord-channel-restart",
         "Restart Needed",
         &format!(
            "The launcher fetches Velacord from {} when it starts Discord again.",
            chosen.label()
         ),
         "Restart Discord",
         BtnVariant::Primary,
         BtnSize::Medium,
         restart,
      ),
   )
}

fn channel_prompt(b: &Builder, mut stack: RawDiv, gate: &crate::channel_gate::Gate) -> RawDiv {
   use crate::channel_gate::Gate;

   match gate {
      Gate::Offer(pin) => {
         let (title, body) = crate::channel_gate::offer_text(pin);
         stack = b.push_div(stack, b.text_block(&title, &body));
         let mut buttons = b.h_row(8.0, false);
         buttons = b.push_button(
            buttons,
            "velacord-channel-download",
            "Download",
            BtnVariant::Primary,
            BtnSize::Medium,
            Action::ChannelStep(ChannelStep::Download),
         );
         buttons = b.push_button(
            buttons,
            "velacord-channel-cancel",
            "Cancel",
            BtnVariant::Secondary,
            BtnSize::Medium,
            Action::ChannelStep(ChannelStep::Cancel),
         );
         stack = b.push_div(stack, buttons);
      },
      #[cfg(any(windows, target_os = "linux"))]
      Gate::Staging(pin) => {
         let (line, fraction) = crate::discord_update::describe(&crate::discord_update::state());
         stack = b.push_div(
            stack,
            b.action_row(
               "velacord-channel-staging",
               &format!("Downloading Discord {} for Prerelease", pin.version),
               &line,
               "Cancel",
               BtnVariant::Secondary,
               BtnSize::Medium,
               Action::ChannelStep(ChannelStep::Cancel),
            ),
         );
         stack = b.push_div(stack, b.progress_bar(fraction.unwrap_or(0.0)));
      },
      Gate::Refused(why) => {
         stack = b.push_div(stack, b.text_block("Channel not switched", why));
      },
      Gate::Note(note) => {
         stack = b.push_div(stack, b.text_block("Discord", note));
      },
      _ => {},
   }
   stack
}

pub(super) fn confirm_developer_mode() {
   use crate::modal::{
      ModalButton,
      ModalSection,
      PageModalSpec,
   };

   let page_id = Arc::new(OnceLock::<u64>::new());
   let close_id = Arc::clone(&page_id);
   let id = crate::modal::open_page(PageModalSpec {
      title:    "Enable Velacord Developer Mode?".to_owned(),
      sections: vec![
         ModalSection::Text {
            title: Some("No support while enabled".to_owned()),
            text:  "Developer Mode unlocks unsupported tools such as installing unverified or \
                    older Discord builds from manifests. Builds installed this way can break \
                    Velacord patches or crash Discord.\n\nYou will not receive support while \
                    Developer Mode is enabled."
               .to_owned(),
         },
         ModalSection::Footer(vec![ModalButton {
            label:    "Enable Developer Mode".to_owned(),
            danger:   true,
            primary:  false,
            on_press: Arc::new(move || {
               if let Some(&id) = close_id.get() {
                  crate::modal::close_page(id);
               }
               crate::config::update(|config| config.developer_mode = true);
               std::thread::spawn(crate::config::save_or_report);
               log::warn!("velacord developer mode enabled");
               crate::settings::refresh();
            }),
         }]),
      ],
   });
   let _ = page_id.set(id);
}

#[cfg(any(windows, target_os = "linux"))]
pub(super) fn run_discord_step(step: DiscordStep) {
   use crate::discord_update as discord;
   match step {
      DiscordStep::Check => discord::check(),
      DiscordStep::Download => discord::download(),
      DiscordStep::Cancel => discord::cancel(),
      DiscordStep::Restart => discord::restart(),
      DiscordStep::RefreshManifests => discord::refresh_manifests(),
      DiscordStep::SelectManifest(index) => {
         UI_STATE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .manifest_open = false;
         discord::select_manifest(index);
      },
      DiscordStep::ToggleManifestMenu => {
         let mut ui = UI_STATE.lock().unwrap_or_else(PoisonError::into_inner);
         ui.manifest_open = !ui.manifest_open;
         drop(ui);
         crate::settings::refresh();
      },
      DiscordStep::InstallSelected => discord::install_selected_manifest(),
      DiscordStep::CustomManifest => open_custom_manifest_prompt(),
   }
}

#[cfg(any(windows, target_os = "linux"))]
fn discord_manifest_row(b: &Builder) -> RawDiv {
   use crate::discord_update::{
      self as discord,
      ManifestState,
   };

   let state = discord::manifests();
   if matches!(state, ManifestState::Unchecked) {
      discord::refresh_manifests();
   }
   let busy = discord::busy();
   let mut stack = b.v_stack(10.0);

   match state {
      ManifestState::Unchecked | ManifestState::Loading => {
         b.push_div(
            stack,
            b.action_row(
               "velacord-discord-manifest-loading",
               "Discord Manifest Builds",
               "Fetching live Discord manifests (canary, development, ptb, stable) and Velacord's \
                pinned build...",
               "Loading...",
               BtnVariant::Secondary,
               BtnSize::Medium,
               Action::DiscordUpdate(DiscordStep::RefreshManifests),
            ),
         )
      },
      ManifestState::Loaded { catalog, selected } => {
         let desc = "Developer Mode: select any Discord build from live manifests (including \
                     downgrades and channel switches) or enter a custom channel and version.";
         stack = b.push_div(stack, b.text_block("Discord Manifest Builds", desc));
         let actions = discord_manifest_actions(b, !catalog.entries.is_empty(), busy);
         if catalog.entries.is_empty() {
            return b.push_div(stack, actions);
         }
         discord_manifest_picker(b, stack, &catalog.entries, selected, actions)
      },
   }
}

#[cfg(any(windows, target_os = "linux"))]
fn discord_manifest_actions(b: &Builder, has_entries: bool, busy: bool) -> RawDiv {
   let mut actions = b.h_row(8.0, true);
   if has_entries {
      let install_label = if busy { "Working..." } else { "Install" };
      actions = b.push_button(
         actions,
         "velacord-discord-manifest-install",
         install_label,
         BtnVariant::Primary,
         BtnSize::Medium,
         Action::DiscordUpdate(DiscordStep::InstallSelected),
      );
   }
   actions = b.push_button(
      actions,
      "velacord-discord-manifest-custom",
      "Custom...",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::DiscordUpdate(DiscordStep::CustomManifest),
   );
   b.push_button(
      actions,
      "velacord-discord-manifest-refresh",
      "Refresh",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::DiscordUpdate(DiscordStep::RefreshManifests),
   )
}

#[cfg(any(windows, target_os = "linux"))]
fn discord_manifest_picker(
   b: &Builder,
   mut stack: RawDiv,
   entries: &[crate::discord_update::ManifestEntry],
   selected: usize,
   actions: RawDiv,
) -> RawDiv {
   let chosen = selected.min(entries.len().saturating_sub(1));
   let names: Vec<&str> = entries.iter().map(|entry| entry.label.as_str()).collect();
   let choose = register_action(Action::Choose(
      (0..entries.len())
         .map(|idx| Action::DiscordUpdate(DiscordStep::SelectManifest(idx)))
         .collect(),
   ));

   let mut controls = b.h_row(12.0, true);
   if b.sym.div_push_any.is_some()
      && let Some(mut select) = native_select(
         "velacord-discord-manifest-select",
         &names,
         Some(chosen),
         &raw const SELECT_FN_VTBL,
         choose,
      )
   {
      let mut wrap = b.raw_div();
      b.style_div(&mut wrap, |s| s.length(s.at.size[0], fraction(0.55)));
      if b.push_any(&mut wrap, &mut select) {
         controls = b.push_div(controls, wrap);
         controls = b.push_div(controls, actions);
         return b.push_div(stack, controls);
      }
   }

   let open = UI_STATE
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .manifest_open;
   let labels: Vec<(&str, bool)> = names
      .iter()
      .enumerate()
      .map(|(idx, &label)| (label, idx == chosen))
      .collect();
   let current_label = names.get(chosen).copied().unwrap_or("Select build");
   let (picker, menu) = b.dropdown(current_label, open, &labels, false, |div, at| {
      let action = at.map_or(
         Action::DiscordUpdate(DiscordStep::ToggleManifestMenu),
         |idx| Action::DiscordUpdate(DiscordStep::SelectManifest(idx)),
      );
      b.clickable(div, action)
   });
   controls = b.push_div(controls, picker);
   controls = b.push_div(controls, actions);
   stack = b.push_div(stack, controls);
   if let Some(menu) = menu {
      stack = b.push_div(stack, menu);
   }
   stack
}

#[cfg(any(windows, target_os = "linux"))]
fn open_custom_manifest_prompt() {
   use crate::modal::Prompt;

   if crate::discord_update::busy() {
      phoenix_ui_desktop::toast("A Discord download is already in progress.");
      return;
   }
   let known = crate::discord_update::known_manifests();
   crate::modal::open_prompt(Prompt {
      title:     "Channel & version (e.g. canary 2.0.100809 or development 2.0.1)".to_owned(),
      on_submit: Arc::new(move |text| {
         match crate::discord_update::parse_custom_manifest(&text, &known) {
            Ok(entry) => crate::discord_update::install_manifest(entry),
            Err(err) => phoenix_ui_desktop::toast(&err),
         }
      }),
   });
}

#[cfg(any(windows, target_os = "linux"))]
fn discord_row(b: &Builder) -> RawDiv {
   use crate::discord_update::{
      self as discord,
      State,
   };
   let state = discord::state();
   if matches!(state, State::Unchecked) {
      discord::check();
   }
   let (line, fraction) = discord::describe(&state);
   let (label, variant, step) = match state {
      State::Unchecked | State::Checking => {
         ("Checking...", BtnVariant::Secondary, DiscordStep::Check)
      },
      State::Current => ("Check Again", BtnVariant::Secondary, DiscordStep::Check),
      #[cfg(target_os = "linux")]
      State::Unmanaged => ("Check Again", BtnVariant::Secondary, DiscordStep::Check),
      #[cfg(windows)]
      State::ChannelInstall => ("Check Again", BtnVariant::Secondary, DiscordStep::Check),
      State::Available(_) => ("Download", BtnVariant::Primary, DiscordStep::Download),
      State::Downloading { .. } => ("Cancel", BtnVariant::Secondary, DiscordStep::Cancel),
      State::Unpacking(_) => ("Working...", BtnVariant::Secondary, DiscordStep::Check),
      State::Ready(_) => ("Restart Discord", BtnVariant::Primary, DiscordStep::Restart),
      State::Failed(_) => ("Try Again", BtnVariant::Secondary, DiscordStep::Check),
   };
   let row = b.action_row(
      "velacord-discord-update",
      "Discord",
      &line,
      label,
      variant,
      BtnSize::Medium,
      Action::DiscordUpdate(step),
   );
   let Some(fraction) = fraction else {
      return row;
   };
   let mut stack = b.v_stack(8.0);
   stack = b.push_div(stack, row);
   b.push_div(stack, b.progress_bar(fraction))
}

#[cfg(target_os = "macos")]
fn discord_info_row(b: &Builder) -> Option<RawDiv> {
   static FETCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

   let Some(pins) = crate::discord_pins::last() else {
      if !FETCHING.swap(true, std::sync::atomic::Ordering::Relaxed) {
         std::thread::spawn(|| {
            if crate::discord_pins::fetch().is_ok() {
               crate::settings::refresh();
            }
         });
      }
      return None;
   };
   let line = pins.summary(crate::discord_version::installed().as_deref());
   (!line.is_empty()).then(|| b.text_block("Discord", &line))
}

fn server_row(b: &Builder) -> RawDiv {
   b.action_row(
      "velacord-join-server",
      "Velacord Discord Server",
      "Get help, report bugs, and follow new releases.",
      "Join Server",
      BtnVariant::Secondary,
      BtnSize::Medium,
      Action::JoinServer,
   )
}

fn friendly_status(status: String) -> String {
   let Some((lead, raw)) = status.split_once(" failed: ") else {
      return status;
   };
   match lead {
      "Update check" => {
         super::words::with_reason(
            "Couldn't check for updates",
            raw,
            "Check your internet connection and try again.",
         )
      },
      _ => super::words::with_reason(&format!("{lead} didn't work"), raw, "Try again later."),
   }
}

fn update_state() -> (String, &'static str, BtnVariant, Action) {
   let status = update::status().map(friendly_status);
   if update::busy() {
      return (
         status.unwrap_or_else(|| "Checking for updates...".to_owned()),
         "Working...",
         BtnVariant::Secondary,
         Action::CheckUpdates,
      );
   }
   if update::test_build() && update::found().is_some() {
      return (
         "This is a test build, so updates are off. Local plugins stay as they are.".to_owned(),
         "Check for Updates",
         BtnVariant::Secondary,
         Action::CheckUpdates,
      );
   }
   if let Some(found) = update::found() {
      if let Some(version) = &found.loader
         && crate::update_is_staged(&found)
      {
         return (
            format!("Velacord {version} is ready. Restart to apply it."),
            "Restart Velacord",
            BtnVariant::Primary,
            Action::RestartVelacord,
         );
      }
      if let Some(version) = &found.loader
         && let Some(why) = crate::managed::kept(version)
         && !crate::loader_is_installed(version)
      {
         return (
            status.unwrap_or_else(|| {
               format!(
                  "Velacord {version} was installed, but the restart did not load it: {}.",
                  why.describe()
               )
            }),
            "Apply Updates",
            BtnVariant::Primary,
            Action::ApplyUpdates,
         );
      }
      if !found.plugins.is_empty() {
         let plugins = crate::plugin_count(&found.plugins);
         let desc = found.loader.as_ref().map_or_else(
            || {
               development_note().map_or_else(
                  || format!("Updates ready for {plugins}"),
                  |note| format!("Updates ready for {plugins} · {note}"),
               )
            },
            |version| {
               let hint = if crate::loader_is_installed(version) {
                  " (restart to apply)"
               } else if crate::recovery::installs_loader() {
                  ""
               } else {
                  " (restart to update)"
               };
               format!("Updates ready for {plugins} · Velacord {version} available{hint}")
            },
         );
         return (
            desc,
            "Apply Updates",
            BtnVariant::Primary,
            Action::ApplyUpdates,
         );
      }
      if let Some(version) = found.loader {
         if crate::recovery::installs_loader() {
            return (
               status.unwrap_or_else(|| format!("Velacord {version} is available.")),
               "Apply Updates",
               BtnVariant::Primary,
               Action::ApplyUpdates,
            );
         }
         return (
            format!("Velacord {version} is available — restart Velacord to update."),
            "Check for Updates",
            BtnVariant::Secondary,
            Action::CheckUpdates,
         );
      }
   }
   (
      status.unwrap_or_else(|| {
         development_note().map_or_else(
            || {
               format!(
                  "Velacord {RELEASE} is up to date (build {}).",
                  update::VERSION
               )
            },
            |note| format!("{note}. Velacord {RELEASE} (build {}).", update::VERSION),
         )
      }),
      "Check for Updates",
      BtnVariant::Secondary,
      Action::CheckUpdates,
   )
}

fn development_note() -> Option<String> {
   crate::managed::loader().updates().development_note()
}
