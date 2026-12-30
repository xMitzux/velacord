velacord_sdk::options! {
   friend_requests = switch(on, tweak HideFriendRequestCount),
      "No number for friend requests",
      "Leaves open friend requests out of the numbers on Home, on Friends and in the inbox";

   message_requests = switch(on, tweak HideMessageRequestCount),
      "No number for message requests",
      "Leaves message requests out of the number on Home and on their own row. The row itself stays";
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
