mod swaps;

use std::cell::RefCell;

use exports::velacord::plugin::messages_handler::Verdict;
use swaps::Swap;
use velacord::plugin::{
   messages::{
      SendHook,
      hook_send,
   },
   types::Place,
};

const OUTGOING: u32 = 1;
const SCHEMES: [&str; 2] = ["https://", "http://"];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum TwitterMirror {
   #[choice(value = "fixupx.com", label = "fixupx.com")]
   Fixupx,
   #[choice(value = "fxtwitter.com", label = "fxtwitter.com")]
   Fxtwitter,
   #[choice(value = "vxtwitter.com", label = "vxtwitter.com")]
   Vxtwitter,
   #[choice(value = "custom", label = "custom")]
   Custom,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum InstagramMirror {
   #[choice(value = "kkinstagram.com", label = "kkinstagram.com")]
   Kkinstagram,
   #[choice(value = "kirkstagram.com", label = "kirkstagram.com")]
   Kirkstagram,
   #[choice(value = "eeinstagram.com", label = "eeinstagram.com")]
   Eeinstagram,
   #[choice(value = "vxinstagram.com", label = "vxinstagram.com")]
   Vxinstagram,
   #[choice(value = "instagramez.com", label = "instagramez.com")]
   Instagramez,
   #[choice(value = "custom", label = "custom")]
   Custom,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Choice)]
enum TiktokMirror {
   #[choice(value = "tnktok.com", label = "tnktok.com")]
   Tnktok,
   #[choice(value = "vxtiktok.com", label = "vxtiktok.com")]
   Vxtiktok,
   #[choice(value = "tfxktok.com", label = "tfxktok.com")]
   Tfxktok,
   #[choice(value = "custom", label = "custom")]
   Custom,
}

#[derive(velacord_sdk::Settings)]
struct Options {
   #[setting(
      key = "twitter",
      title = "X / Twitter",
      description = "Change links to x.com and twitter.com when you send them",
      default = true
   )]
   twitter:                 bool,
   #[setting(
      key = "twitterDomain",
      title = "X / Twitter mirror",
      description = "The site the changed link points to. Pick another one when previews stop working",
      default = TwitterMirror::Fixupx
   )]
   twitter_domain:          TwitterMirror,
   #[setting(
      key = "customTwitterDomain",
      title = "Custom X / Twitter domain",
      description = "Your own site for X links, like fixupx.com. It is used instead of the one picked above",
      default = ""
   )]
   custom_twitter_domain:   String,
   #[setting(
      key = "instagram",
      title = "Instagram",
      description = "Change links to instagram.com when you send them",
      default = true
   )]
   instagram:               bool,
   #[setting(
      key = "instagramDomain",
      title = "Instagram mirror",
      description = "The site the changed link points to. Pick another one when previews stop working",
      default = InstagramMirror::Kkinstagram
   )]
   instagram_domain:        InstagramMirror,
   #[setting(
      key = "customInstagramDomain",
      title = "Custom Instagram domain",
      description = "Your own site for Instagram links. It is used instead of the one picked above",
      default = ""
   )]
   custom_instagram_domain: String,
   #[setting(
      key = "tiktok",
      title = "TikTok",
      description = "Change links to tiktok.com when you send them",
      default = true
   )]
   tiktok:                  bool,
   #[setting(
      key = "tiktokDomain",
      title = "TikTok mirror",
      description = "The site the changed link points to. Pick another one when previews stop working",
      default = TiktokMirror::Tnktok
   )]
   tiktok_domain:           TiktokMirror,
   #[setting(
      key = "customTiktokDomain",
      title = "Custom TikTok domain",
      description = "Your own site for TikTok links. It is used instead of the one picked above",
      default = ""
   )]
   custom_tiktok_domain:    String,
   #[setting(
      key = "customRules",
      title = "Custom domain rewrites",
      description = "Other sites to change, as old=new with commas between them, like reddit.com=rxddit.com, bsky.app=bskx.app",
      default = ""
   )]
   custom_rules:            String,
}

#[derive(Default)]
struct State {
   swaps: Vec<Swap>,
   hook:  Option<SendHook>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn scheme_length(text: &str) -> Option<usize> {
   SCHEMES
      .iter()
      .map(|scheme| scheme.len())
      .find(|length| {
         text
            .get(..*length)
            .is_some_and(|start| SCHEMES.iter().any(|scheme| start.eq_ignore_ascii_case(scheme)))
      })
}

fn host_length(address: &str) -> usize {
   address
      .find(|letter: char| !letter.is_ascii_alphanumeric() && !matches!(letter, '.' | '-'))
      .unwrap_or(address.len())
}

fn leads_to_a_page(after_host: &str) -> bool {
   after_host
      .strip_prefix('/')
      .and_then(|path| path.chars().next())
      .is_some_and(|letter| letter.is_ascii_alphanumeric() || matches!(letter, '@' | '_'))
}

fn with_mirrors(text: &str, swaps: &[Swap]) -> String {
   let mut out = String::with_capacity(text.len() + 16);
   let mut rest = text;
   while let Some(at) = rest.find(['h', 'H']) {
      out.push_str(&rest[..at]);
      rest = &rest[at..];
      let Some(scheme) = scheme_length(rest) else {
         out.push_str(&rest[..1]);
         rest = &rest[1..];
         continue;
      };
      let (start, address) = rest.split_at(scheme);
      let (host, after_host) = address.split_at(host_length(address));
      let mirror = swaps
         .iter()
         .filter(|_| leads_to_a_page(after_host))
         .find_map(|swap| swap.apply(&host.to_ascii_lowercase()));
      out.push_str(start);
      out.push_str(mirror.as_deref().unwrap_or(host));
      rest = after_host;
   }
   out.push_str(rest);
   out
}

struct FixEmbeds;

#[velacord_sdk::plugin(
   settings: Options,
   grants: [http, messages],
   description: "Changes the X, Instagram and TikTok links you send, and other sites you add, so that they get a working preview",
   warning: "Changes X, Instagram and TikTok links you send to mirror sites run by others, like fixupx.com. Those sites see the link when Discord loads the preview or someone clicks it",
   version: "1.3.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FixEmbeds {
   async fn init() -> Result<(), String> {
      STATE.with_borrow_mut(|state| {
         state.swaps = swaps::from_options(&Options::load());
         state.hook = Some(hook_send(OUTGOING));
      });
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> Verdict {
      let changed = STATE.with_borrow(|state| with_mirrors(&text, &state.swaps));
      if changed == text {
         Verdict::Keep
      } else {
         Verdict::Replace(changed)
      }
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.swaps = swaps::from_options(&options));
   }
}
