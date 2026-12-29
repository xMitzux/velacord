mod swaps;

use std::cell::RefCell;

use swaps::Swap;
use velacord_sdk::{
   Spot,
   Verdict,
   typing::{
      self,
      Moment,
   },
};

const OUTGOING: u32 = 1;
const SCHEMES: [&str; 2] = ["https://", "http://"];

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum XSite {
   #[offer(value = "fixupx.com", label = "fixupx.com")]
   Fixupx,
   #[offer(value = "fxtwitter.com", label = "fxtwitter.com")]
   Fxtwitter,
   #[offer(value = "vxtwitter.com", label = "vxtwitter.com")]
   Vxtwitter,
   #[offer(value = "custom", label = "custom")]
   Custom,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum InstagramSite {
   #[offer(value = "kkinstagram.com", label = "kkinstagram.com")]
   Kk,
   #[offer(value = "kirkstagram.com", label = "kirkstagram.com")]
   Kirk,
   #[offer(value = "eeinstagram.com", label = "eeinstagram.com")]
   Ee,
   #[offer(value = "vxinstagram.com", label = "vxinstagram.com")]
   Vx,
   #[offer(value = "instagramez.com", label = "instagramez.com")]
   Ez,
   #[offer(value = "custom", label = "custom")]
   Custom,
}

#[derive(Clone, Copy, PartialEq, Eq, velacord_sdk::Offers)]
enum TiktokSite {
   #[offer(value = "tnktok.com", label = "tnktok.com")]
   Tnktok,
   #[offer(value = "vxtiktok.com", label = "vxtiktok.com")]
   Vxtiktok,
   #[offer(value = "tfxktok.com", label = "tfxktok.com")]
   Tfxktok,
   #[offer(value = "custom", label = "custom")]
   Custom,
}

#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "twitter",
      title = "X / Twitter",
      about = "Change links to x.com and twitter.com when you send them",
      usual = true
   )]
   twitter:                 bool,
   #[option(
      key = "twitterDomain",
      title = "X / Twitter mirror",
      about = "The site the changed link points to. Pick another one when previews stop working",
      usual = XSite::Fixupx
   )]
   twitter_domain:          XSite,
   #[option(
      key = "customTwitterDomain",
      title = "Custom X / Twitter domain",
      about = "Your own site for X links, like fixupx.com. It is used instead of the one picked above",
      usual = ""
   )]
   custom_twitter_domain:   String,
   #[option(
      key = "instagram",
      title = "Instagram",
      about = "Change links to instagram.com when you send them",
      usual = true
   )]
   instagram:               bool,
   #[option(
      key = "instagramDomain",
      title = "Instagram mirror",
      about = "The site the changed link points to. Pick another one when previews stop working",
      usual = InstagramSite::Kk
   )]
   instagram_domain:        InstagramSite,
   #[option(
      key = "customInstagramDomain",
      title = "Custom Instagram domain",
      about = "Your own site for Instagram links. It is used instead of the one picked above",
      usual = ""
   )]
   custom_instagram_domain: String,
   #[option(
      key = "tiktok",
      title = "TikTok",
      about = "Change links to tiktok.com when you send them",
      usual = true
   )]
   tiktok:                  bool,
   #[option(
      key = "tiktokDomain",
      title = "TikTok mirror",
      about = "The site the changed link points to. Pick another one when previews stop working",
      usual = TiktokSite::Tnktok
   )]
   tiktok_domain:           TiktokSite,
   #[option(
      key = "customTiktokDomain",
      title = "Custom TikTok domain",
      about = "Your own site for TikTok links. It is used instead of the one picked above",
      usual = ""
   )]
   custom_tiktok_domain:    String,
   #[option(
      key = "customRules",
      title = "Custom domain rewrites",
      about = "Other sites to change, as old=new with commas between them, like reddit.com=rxddit.com, bsky.app=bskx.app",
      usual = ""
   )]
   custom_rules:            String,
}

#[derive(Default)]
struct State {
   swaps: Vec<Swap>,
   hook:  Option<typing::Watch>,
}

thread_local! {
   static STATE: RefCell<State> = RefCell::default();
}

fn scheme_length(text: &str) -> Option<usize> {
   SCHEMES.iter().map(|scheme| scheme.len()).find(|length| {
      text.get(..*length).is_some_and(|start| {
         SCHEMES
            .iter()
            .any(|scheme| start.eq_ignore_ascii_case(scheme))
      })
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
   options: Options,
   web: true,
   description: "Changes the X, Instagram and TikTok links you send, and other sites you add, so that they get a working preview",
   warning: "Changes X, Instagram and TikTok links you send to mirror sites run by others, like fixupx.com. Those sites see the link when Discord loads the preview or someone clicks it",
   version: "1.3.3",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for FixEmbeds {
   async fn start() -> Result<(), String> {
      let hook = typing::follow(OUTGOING, Moment::Send)?;
      STATE.with_borrow_mut(|state| {
         state.swaps = swaps::from_options(&Options::load());
         state.hook = Some(hook);
      });
      Ok(())
   }

   fn before_send(_tag: u32, text: String, _place: Spot) -> Verdict {
      let changed = STATE.with_borrow(|state| with_mirrors(&text, &state.swaps));
      if changed == text {
         Verdict::Keep
      } else {
         Verdict::Swap(changed)
      }
   }

   async fn changed(_key: OptionsKey, options: Options) {
      STATE.with_borrow_mut(|state| state.swaps = swaps::from_options(&options));
   }
}
