#[derive(velacord_sdk::Options)]
struct Options {
   #[option(
      key = "friendRequests",
      tweak = HideFriendRequestCount,
      usual = true,
      title = "Hide friend requests count",
      about = "Leaves open friend requests out of the numbers on Home, on Friends and in the inbox"
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   friend_requests:  bool,
   #[option(
      key = "messageRequests",
      tweak = HideMessageRequestCount,
      usual = true,
      title = "Hide message requests count",
      about = "Leaves message requests out of the number on Home and on their own row. The row itself stays"
   )]
   #[expect(dead_code, reason = "the switch itself holds the change")]
   message_requests: bool,
}

struct NoPendingCount;

#[velacord_sdk::plugin(
   platform: "desktop",
   options: Options,
   description: "Removes the red numbers for friend requests and message requests that wait for an answer (Desktop)",
   version: "0.2.1",
   author: "Velacord",
   enabled: false,
)]
impl Plugin for NoPendingCount {}
