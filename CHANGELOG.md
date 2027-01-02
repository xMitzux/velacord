# Changelog

All notable changes to Velacord. Versions are named after their build date.

## Beta, Update 43, screen sharing on macOS

January 2, 2027. Only macOS changed. Velacord itself is still version 1.25.2, so there is nothing new to install on Windows and Linux.

- **Sharing your screen on a Mac:** Discord said it wasn't allowed to record your screen, even with the switch for it turned on. This happened if you had allowed it before for Discord without Velacord, or for a Velacord from before Update 42. macOS kept the old permission under Discord's name, and it didn't fit Velacord. Velacord has its own name there now, so the two no longer get in each other's way.
- **How you get it:** quit Discord and open Velacord again, it updates itself. When you share your screen, macOS asks for the permission once more. Turn on "Velacord" in System Settings, under Privacy & Security and "Screen & System Audio Recording", then open Velacord again. If macOS also asks whether Velacord may bypass the window picker, press "Allow".
- **macOS asks for a few things once more** because the name is new: your microphone, your camera and notifications. It can also ask for your Mac password to open "Discord sign-in" in your keychain, like after a Discord update. Press "Always Allow" there. If you deny it, Discord asks you to log in again.

## Beta, Update 43 (1.25.2)

January 2, 2027. Glass UI stays out of the in-game overlay.

- **Glass UI and the in-game overlay:** with Glass UI on, panes of glass in the shape of the server list and the channel list covered a corner of your game. Now the overlay looks the way Discord draws it.

## Beta, Update 43 (1.25.1)

January 1, 2027. Glass UI can use your Discord theme.

- **Glass UI 1.1.0, your Discord theme behind the glass:** there is a new choice under "Background" in the Glass UI window. It takes the theme you picked in Discord under Appearance, also a Nitro color theme or your own gradient, and lays the glass on top. When you change the theme in Discord, the glass changes with it. Bright themes are darkened, so that text stays readable.
- **No new permissions for it:** Velacord gives the plugin only the colors of your theme. Glass UI can't read your messages and sends nothing.
- **If you write plugins:** `theme-in-use` in `glass` tells a plugin the theme picked in Discord, and `on-theme` tells it about every change. Both work without a permission.

## Beta, Update 43 (1.25.0)

January 1, 2027. Two new plugins, Glass UI and Discord Lock, and a fix for plugins that showed no friends.

### New plugins
- **Glass UI (Windows):** turns Discord into glass, like on a phone. The areas float with round corners and bright edges, and your desktop shines through. If you prefer, put your wallpaper, your own picture or colors behind the glass, then its edges bend the picture like real glass. Pick one of six looks or set everything yourself: open it with the button next to the settings gear or with `/glass`. Every change shows right away, and Undo takes the last one back. If transparency effects are off in Windows, the see-through look is dark instead.
- **Discord Lock (Windows):** puts Discord behind a PIN, a word or a sentence. Discord starts locked and stays that way until you type it. Lock it with the small lock in your panel, with Control+0, with `/lock` or by leaving it alone for a while. The lock screen shows the night sky of Velacord or your own picture. It keeps curious people out while you are away. It doesn't encrypt your files, and desktop notifications still show new messages.

### Friends
- **Free Friends and Now Playing:** `/free` and `/nowplaying` often said that no friend was online, even when that wasn't true. Since Update 42, the friend list of these plugins was empty after Discord started. It only filled up if you turned the plugin off and on again. Now they know your friends right after the start.
- **The same bug** was in five more plugins. Activity Log and Status History wrote nothing down, Music Feed stayed empty, Play Together Alert said nothing, and Game Quiet also kept messages from friends quiet.
- **Server List Indicators 1.0.4:** if you turned it on while two accounts were signed in, the number under Home could leave out your own online friends. Now it counts the friends of the account you are using.
- **More than one account:** a second account that signs in no longer replaces the friends or the voice channels of the one you are using. After you switch accounts, plugins that use your friend list load the one of the new account.

### Plugins
- **Voice Replay 1.0.1:** if you said no to "Turn on Voice Replay?", it asked again at every start. Now it asks once and remembers your answer.
- **Theme Studio 0.3.2:** works next to Glass UI. The look you changed last is shown.
- **Windows of plugins:** if you opened one from the message box, for example with `/lock`, and typed right away, the text went into the chat behind it. Now the chat gets nothing while a window is open. Close it, and you can go on writing there.

### If you write plugins
- `lock-screen` is new: a plugin can cover Discord with a lock screen, even before Discord shows its first chat.
- `glass` is new: a plugin can show the desktop through Discord, and draw bent and bright glass edges.

## Beta, Update 42.1 (1.24.2)

December 31, 2026. Fixes for Better Folders, Hidden Chats and Copy Tools.

### Server list
- **Better Folders:** servers in the second bar couldn't be moved. You could drag them, but nothing happened when you let go. Now you can sort them inside a folder, move them to another folder, take them out to the left bar or put them into a folder, like in Discord itself.

### Plugins
- **Hidden Chats:** your PIN stayed readable while you typed it. Now it turns into dots, and after a wrong PIN the field is empty again.
- **Copy Tools 1.0.1:** "Copy channel mention" is gone from the menu of group chats, because a group can't be mentioned.
- **If you write plugins:** `fill-in` now also changes a text field that is already on the screen. Before, the new text only showed up after the window was opened again.

## Beta, Update 42 (1.24.1)

December 31, 2026. Fixes for bugs that came up after Update 42.

### Server list
- **The red "NEW" at the bottom of the server list** could flash for a moment if you used Better Folders and had an unread mention in an open folder. With RAM Saver on, that happened every few seconds. The servers in the second bar were counted as if they were further down in the server list. Now "NEW" only shows up when there really is something out of sight.

### Reply Marks
- **Reply Marks 1.0.1:** since Update 42, replies that pinged you were marked even with "Also mark replies that pinged you" off. The setting works again, for the mark and for the tinted text.

### Group chats
- **DM Categories and Hidden Chats:** when you right-clicked a group chat, their entries were missing. Now you can sort groups into categories and hide them, like any other chat.
- **More entries on group chats:** Jump To, Speed Dial, Channel Notes, Auto Delete Sent, Bypass Status and Message Logger also show theirs there now.
- **Channel Audience 1.0.3, Permissions Viewer 1.4.2 and Voice Chat Utilities 1.0.2** leave their entries out on group chats, because roles and permissions only exist on servers.

### Messages with links
- **Spoiler Mode 1.4.3:** a message that ended with a link was sent without the spoiler. Now it is covered like every other message.
- **Content Warning 1.0.3:** a message with one of your trigger words stayed visible when it ended with a link. Now it is covered. If a trigger word is part of a link, the whole link is covered.
- **Blur NSFW 0.3.4:** pictures, videos and GIFs posted as a link stayed visible in age-restricted channels. Now they are covered too.
- **Stranger Link Lock 1.0.3:** links from people who aren't your friends stayed clickable. Now they are locked again, and "Unlock links" gives them back. "Always trust their links" also stays after a restart.
- **Hide Media and Reveal All Spoilers:** "Show media" and "Reveal all spoilers" did nothing when the message had a link to another website. Now they work there too.

## Beta, Quest Completer 0.2.1

December 30, 2026. Only Quest Completer changed. Velacord itself and the other plugins are the same as in Update 42.

- **In the order you accepted them:** before, the plugin mixed the quests up, so one you accepted later could be done first. Now they are done one after the other. Only a quest with less than 3 hours left goes before the others.
- **You see what is waiting:** /questcomplete now says "being done now" or "waiting for its turn" on every quest. Before, a video behind a 15 minute game just stayed at 0%, which looked like it didn't work.
- **Stuck at 99%:** when a game quest was interrupted, Discord's own display kept counting up to 99%, although much less was really counted. The plugin now tells Discord when it stops, so the number stays right.
- **"Quest completed"** only comes when Discord has really counted the quest.
- **New "Look now" button:** for quests you accepted on your phone. Without it, the plugin looks for new ones about every 5 minutes when it has nothing to do. Before, that could take 30 minutes.
- **Console quests** now say that you have to play them yourself. Discord checks the linked Xbox or PlayStation account directly, so the plugin can't do them.

## Beta, Update 42

More of the rewrite, no more missing server after a start, a "What's new" button, your own picture for your stream, and fixes for macOS.

### More of the rewrite
- Update 41 left some places that were still built like before. Almost all of them are rewritten now, in the core and in the plugins.
- You shouldn't notice any of it. Start time and memory use are about the same as before. If something behaves differently than you're used to, post it in #bug-reports.

### What's new, right in Discord
- **Settings, Velacord, Updater** has a "What's new" button next to "Apply Updates". It shows what the update changes before you install it, and you can open it any time later too.
- **After an update** Velacord tells you once, with the same button. Nothing opens by itself.
- The text comes from the same place as the updates, and it is only loaded when you press the button.

### New plugin: Quest Completer
- It does the Discord quests you accepted, one after the other: videos, activities and games. /questcomplete shows the progress and has a button to stop it.
- **Discord doesn't allow this.** It can take quests away from an account or suspend it, so don't use the plugin on an account you want to keep.
- You still accept quests and claim the rewards yourself. It only works on the account you started it with, also when you switch accounts.
- It's off until you turn it on.

### Your own picture for your stream
- **Stream Panel** lets you pick the picture people see before they join your stream. Discord shows it instead of its own preview, from the first second on. Every profile can have its own picture.
- Take a JPG, PNG or WebP from your PC, or a link to a JPG or PNG. Big pictures are made smaller on your PC, because Discord doesn't take more than 200 kB.
- Whoever joins still sees your stream. If you change the picture while you stream, it can take up to 5 minutes until Discord shows the new one.
- Stream Panel now sends that picture to Discord and loads the links you give it. If you already have it, Velacord asks you once if you allow that. With "Not Now" you keep the version you have. Like before, it only works on Windows.

### Uninstall single plugins
- **Every plugin's page has an "Uninstall" button now.** It removes only that plugin. Before, only plugins you added yourself had this button, all others could just be turned off.
- Your settings for it stay on your PC. If you want the plugin back, get it from the Plugin Catalog.

### Risky plugins say so in red
- A plugin that can get your account into trouble now has a red "Use at your own risk" in the catalog, and a red box on its page that says what can happen.

### A server was missing after Discord started
- With Fake Nitro on, the server you had open last could be gone from the server list after a start. After a reload it was back, and another one was gone instead. All servers stay in the list now.
- You never left that server, Discord just didn't show it. It's back the next time Discord starts with this update.

### macOS
All of these came in as reports. If one of them still shows up after this update, post it in #bug-reports.
- **Plugin catalog:** the search field was missing on Macs with an Apple chip. It should be back.
- **Plugin windows and settings:** they didn't open on Macs with an Apple chip, and a "Patch Error" showed up instead. They should open now.
- **Plugins in the menus** on people, channels and servers were missing on Macs with an Apple chip, and some plugins like Bigger Stream Preview didn't start because of that. Now they get their menu entry there too.
- **Velacord's own windows** let hovering and scrolling through to what's behind them. They shouldn't anymore.
- **Screen recording:** macOS asked for the permission again after every Discord update, even if it was already on. It should ask one more time after this update, and then keep it.
- If a plugin needs something your system doesn't have, it now says so in a full sentence.

### Smaller changes
- **Search:** in Plugins and in the Plugin Catalog, plugins with your words in their name come first now.
- **Platform Indicators** has new device icons with smooth edges. They're the same height everywhere and sit closer together if someone uses two devices. The gap between a badge and a device icon next to a name is smaller too. In chats and lists they no longer have to be downloaded, only the badges on profiles still come from velacord.dev.
- **More than one account:** if you turned on a plugin while Discord was running, it only knew the friends of the account that connected last. Now it knows those of all your accounts.
- **Theme Studio:** if "Edit with the mouse" can't open, it says why now. Most of the time, Discord's settings are still open and have to be closed first.
- **Safe mode:** if Discord ran fine for half an hour and its window froze later, that counted together with an older crash. Now it doesn't.
- **New wording:** many buttons, settings and messages say it in other words now, for example "Others don't see you type" at the message box. What they do is the same, and your settings stay as they are.
- **Emoji Spam** starts with other emojis and words in its lists. If you changed the lists yourself, yours stay.

## Beta, Update 41

The last part of the big rewrite. Velacord should look and feel like before, and your plugins, settings and saved data stay as they are. If something behaves differently than you're used to, post it in #bug-reports.

### The rewrite
- **The interface between Velacord and its plugins** is new. Every plugin in the catalog has been moved to it.
- **Hooking into Discord:** this used an outside library with more than 20,000 lines of C code. Velacord has its own for that now, and it is much smaller.
- **That was the last big part.** The core, the plugin interface, the installers and the plugins have been rewritten over the last three updates. Some places are still built like before, and the next updates change those too.
- The downloads on GitHub come with the license, the NOTICE file and a list of the open source libraries in Velacord.

### Your plugins get their new version by themselves
- Plugins need a new version for the new interface. Velacord gets it for the plugins you have when Discord starts. What's on stays on, and your settings and saved data stay too.
- If you turned off automatic updates, Velacord shows you which plugins need their new version and gets them when you press the button.
- **You wrote a plugin yourself, or have one from somewhere else?** It has to be built again with the new kit. Until then it doesn't run, and Velacord tells you once which ones that are. The guide on velacord.dev shows the new kit.

### Faster
- **Plugins read data faster:** going through the data of 20,000 members takes about half as long as before. Loading a saved list takes about a fifth of the time.
- **Hooking into Discord** at the start takes about a quarter less time. That is only a few hundredths of a second, so the whole start takes as long as before. Memory use is the same too.
- **A bit smaller:** Velacord's main file for Windows went from 32.2 to 31.3 MB.

### Fixed along the way
- **GIF picker:** the buttons of plugins like GIF Shuffle and GIF Provider Switcher didn't show up. They are back, on the right next to the tabs.
- **RAM Saver** also counted programs you opened from Discord. If a link started your browser, the browser's memory was added to the number. Now it only counts Discord.
- **Message Vault:** if you sent a message on a server and deleted it right after, it was saved even if you hadn't picked that server. Now it isn't. All of it was on your PC only. What it saved before stays until you delete it.
- **Fix Images Quality** works for pinned messages too.

### If you write plugins
- The interface is described in the `api` folder, and the Rust kit for it is in `crates/sdk`.
- You don't list permissions anymore. Velacord reads from the finished file what a plugin uses and shows that before it gets installed.

## Beta, Update 40

The second half of the big rewrite. Like Update 39, this is mostly work on the inside: Velacord should look and feel like before, and your plugins, settings and saved data stay as they are. If something behaves differently than you're used to, post it in #bug-reports.

### The rewrite
- After Update 39, two big parts of the core still came from Sunbird, the project Velacord is built on: the one that finds the right places inside Discord, and the one that puts things into Discord's window. Both are now written again from scratch.
- The installers for macOS and Linux are new too.
- A small part is still from Sunbird, mostly the interface between Velacord and its plugins. The README and the NOTICE file say so, like before.

### macOS and Linux
- **macOS:** the install command from the website stopped right away with "syntax error near unexpected token". The script used something that the older shell on a Mac can't read. The new one runs in that shell.
- **macOS:** Velacord.app has Velacord's logo now instead of a sun.
- **Linux:** if Discord runs as an AppImage and you restarted it from Velacord, it closed and didn't come back. It does now.

### Fixed along the way
- **Message Vault** also saved your own deleted messages from servers you hadn't picked. Now it only saves those from the servers you picked and from your direct messages. What it saved before stays until you delete it. All of it is on your PC only.
- **Message Logger together with Message Vault:** a message you deleted could disappear for a few seconds, come back in red and sometimes end up at the very bottom of the chat. It stays in its place now.
- **Remove Deleted Message** takes the message out of the chat right away. Before, it stayed there until something else happened in Discord.
- **Message Logger:** in the earlier versions of an edited message, Arabic and Hebrew text got mixed up with "edited" and the time. Those have their own line now.
- **Platform Indicators with two accounts signed in:** after a start, the devices of your other account could show up next to your own name.
- **DM Categories:** Esc closes the menu of a category.
- **Better Folders:** with "Folder icon" on "Never", the second bar has rounded corners at the top too.

### Security
- **Pictures in a plugin's own window:** Velacord saves them in its picture folder, but it didn't check the end of the file name strictly enough. A harmful plugin could have used that to create a new file in another folder without asking you. It couldn't overwrite or read files that way. Velacord checks the name now. No plugin in the catalog did this. The gap was there since December 14.

### Small changes
- **Light themes (Latte in Desktop Themes, Paper in Theme Studio):** code, reactions, buttons and icons have dark text now. Before, some of it was white on a light background.
- **Desktop Themes:** type /themes-folder to open the folder for your own themes.
- **Theme Studio** says next to "Font" that a new font shows after you restart Discord. Until then, some text keeps the old one.
- **If you write plugins:** `set-folder-icon`, which puts a picture on a server folder, works now. Before, it could crash Discord. No plugin in the catalog uses it.

## Beta, new Windows installer

December 27, 2026. Only the Windows launcher changed. Velacord itself and the plugins are the same as in Update 39.

- **A window for the first install:** it shows which Discord Velacord goes into and what changes in Windows. Nothing is installed until you press Install. If you have more than one Discord, you pick one there.
- **Download progress:** you see the percentage and the megabytes while Velacord downloads.
- **Discord is still open?** The window asks before it restarts Discord, because that ends a call.
- **If the download stops,** the window tells you why, and you can try again.
- **You already have Velacord?** Then you won't see this window. The launcher updates itself, and your settings and plugins stay as they are.

## Beta, Update 39

This update is mostly work on the inside. Velacord should look and feel like before, and your plugins, settings and saved data stay as they are. If something behaves differently than you're used to, tell us in #bug-reports.

### A big rewrite
- **Plugins:** a good part of our plugins came with Sunbird, the project Velacord is built on. We have written 68 of them again from scratch. The other 18 from there had already become our own work bit by bit.
- **The core:** we also rewrote how Velacord starts, how it runs, installs and updates plugins, the themes, the tray icon, the DevTools page and the Windows launcher.
- Two big parts of the core still come from Sunbird: the one that finds the right places inside Discord, and the one that puts things into Discord's window. That is written in the README and in the NOTICE file, like before.

### Own plugins written in JavaScript no longer run
- Velacord only runs plugins as .wasm files now. Every plugin in our catalog already was one, so this only matters if you wrote or installed a .js plugin yourself. Our guide on velacord.dev showed how to write one; it covers Rust only now.
- Your .js files stay in the plugins folder. Velacord just doesn't start them anymore.
- The JavaScript console on the DevTools page and the "Edit code" button for such plugins are gone too.

### Fixed along the way
- **Fix Embeds** changes the links you send now. It was missing the permission it needs for that, so the links went out unchanged. Velacord asks you once to allow it.
- **Spoiler Mode:** a long message with umlauts, accents or emojis could go out without the spoiler, although it was short enough for Discord.
- **Message Logger with several accounts:** after you switched accounts, the logs of the first account also ended up in those of the second. Now every account has its own. Everything stays on your PC, like before.
- **Message Logger:** "Removed" and a file name could be listed again each time the same message changed.
- **Message Logger:** when you deleted your own messages, some of them disappeared from the chat instead of staying there in red. They stay now.
- **Message Logger with a long saved history:** with "Keep history across restarts" on, saving could take so long that Velacord stopped the plugin. Saving is much faster now.
- **Global Badges:** if the list of community badges couldn't be loaded at the start, they were missing until you restarted Discord. Now the plugin tries again by itself and waits a little longer each time. It also loads the list again every 6 hours while Discord is open.
- **Clear URLs:** one Amazon link with "/ref=" in it was enough, and no link in the whole message was shortened. Now the others are, and the Amazon link loses everything behind the "?". The "/ref=" part itself stays.
- **Link Destination:** if a link led to an address with a second address at its end, like `/login?next=https://...`, the plugin stopped with "the link can't be checked". It follows such links now.
- **Slash commands with a list to pick from:** Velacord looked up your choice twice. If the value behind it was also the name of another choice, the plugin got that one. Now it looks once.
- **When a plugin crashes for good,** Velacord now also ends its sounds and its recording and puts back the volume and the zoom of pictures it had changed.
- **Installing a plugin:** if its file couldn't be saved, the plugin ran anyway and was gone after the next restart. Now you get the error, and it doesn't start.

### Small changes
- We also rewrote small parts of 127 more plugins, for example how they work out dates. Nothing should look different there.
- **Game Activity Toggle** has a new icon: a small handheld console instead of the gamepad. It is still in the panel at the bottom left.
- **Emoji Style:** the buttons after a change are now called "Restart now" and "Not now".
- **Permissions Viewer:** the small card says "All permissions" and, for the owner of a server, "Server owner: can do everything here".
- **Questify:** if there are new quests and finished ones at the same time, the headline is now "Quests: 3 new, 1 to claim".
- **Fake Nitro:** people without the plugin see a picture of your emoji under the message, and its name as a link in the text. You can now leave the name out: right-click an emoji or a sticker in the picker and click "Show others only the picture". The name stays until you change it.
- **Fake Nitro** no longer touches emoji names inside code.
- **Anonymise File Names** also renames files in the first message of a forum post and files you send with a slash command. **Spoiler Mode** also covers the first message of a forum post.
- **Relationship Notifier:** if a lot disappeared at once, you get five notifications and then one that sums up the rest.
- **Clear URLs** also cleans links from Twitch, Steam, Etsy, IMDb and Netflix.
- **Silent Message Toggle** and **Spoiler Mode** need one permission less.
- **Themes** understand all 148 color names from CSS. Before, it was 51.
- Pointing at the tray icon on Windows says "Velacord: click to open DevTools".

## Beta, Update 38

### Less memory while you use Discord
- **Velacord hands unused memory back to Windows sooner:** once you haven't used Discord for a minute, and at most every 5 minutes. Before, it waited 2 minutes and did it at most every 15, so Discord could stay large for a long time after you had looked through a few servers. It still only does so when Discord has grown by about 50 MB. While you use Discord, the memory still goes up, because Discord needs that data then. Windows only.
- **Less work in the background:** a few plugins, like Role Color Everywhere, Mention Avatars and Stranger Info, ask twice a second which channel is open. Velacord read Discord's saved data from the disk each time. Now it only does that after something changed.
- **Show Hidden Channels** no longer saves its whole list again when nothing about the channels has changed.

### Message Logger
- **Pick how deleted messages look:** color the background, like before, or only the text. You can also choose the color and hide the line with the time. Earlier versions of edited messages can have a color of their own.
  - Press "Style and preview" in the plugin's settings, or right-click a deleted or edited message and click "Message Logger Style". You see both styles next to each other before you pick one.
  - Nothing changes until you pick something else.
- **See each version of an edited message on its own:** right-click it and click "Edit History". Every version has its own tab with its time, and you can copy it. In the same window you can turn off the earlier versions in the chat.
- **Earlier versions can go above the message:** the old text comes first and the newest one is at the bottom. Below the message, like before, stays the normal place. You switch it in the same "Message Logger Style" window, which shows both next to each other. On a Mac with an Apple chip they stay below.

### Role Color Everywhere
- Mentions now get a light background in the role color too, not only the name. Not on Macs with an Apple chip.

### Show Hidden Channels
- **Clicking a locked voice channel opens its page:** you see who is in it, and next to it which roles and members have access. You don't join anything.
- If you are already in a voice channel, Discord still asks whether you want to switch. Before, nothing happened when you confirmed. Now the page opens and you stay in your call.
- The plugin asks for one more permission for this: opening channels in Discord.

### Quick Delete
Added right after the update, with 1.20.1.
- **The trash button is on every message you are allowed to delete now,** not only on your own. If you can manage messages in a channel, point at any message there and click the trash can. It is gone right away, without a question.
- If you can't manage messages, nothing changes for you: you only see it on your own messages.
- "Delete Message" in the right-click menu still asks first. The trash button is Windows only, like before.

### Fixes
- **Right-click menu of a message:** rows of plugins could be missing if you right-clicked the same message again right after it was edited or deleted.

## Beta, Update 37

### Discord uses much less memory
- **Velacord now keeps Discord's memory low by itself**, for everyone on Windows. You don't need RAM Saver for it anymore, and it also works in a call or while you stream.
  - Discord holds on to a lot of data it doesn't touch for a long time. Velacord hands that back to Windows once, about half a minute after the start. After that it does so at most every 15 minutes, and only when you haven't used Discord for 2 minutes and it has grown by about 50 MB.
  - Measured on one Windows PC with 98 plugins, the Discord window only: about 60 MB instead of 145 a minute after the start, and about 120 instead of 185 after going through several servers. In a call with a 1440p stream it went from 137 to 53 MB and was at 76 three minutes later. The stream kept running without a stutter.
  - This lowers what Discord itself uses. The part that handles voice and video is a program of its own, Velacord leaves that one alone.
  - An earlier version did this too often and we took it out. This time we counted: while switching servers, the longest stutter was about 0.1 seconds, with and without the cleanup. All stutters together went up a little, from 0.65 to 0.75 seconds over nine switches. If your PC's memory is almost full, the first click can take longer.
  - Nothing is lost. Windows keeps the data compressed or in its swap file and brings it back when Discord needs it.
  - Don't want it? Open Velacord's settings and turn off "Keep memory use low" under "Performance".
- **The RAM button could show far too much.** Windows gives the number of a closed program to a new one, and so the button sometimes counted a program that has nothing to do with Discord. Fixed.
- **Plugins need less memory:**
  - Shield keeps its list of scam sites in a much smaller form, about 2 MB instead of 8. Global Badges needs about 2 MB instead of 5.
  - After a plugin update, Discord held on to extra memory until you restarted it. That no longer happens.
  - The saved data of your plugins no longer stays in memory all the time. After five minutes without use Velacord lets go of it and reads it again when a plugin needs it. This works on every system.
  - Plugin windows with text fields no longer take a little more memory each time they change.

### Discord can draw less often
- Discord draws every movement as often as your display can show it. In Velacord's settings, under "Performance", you can now pick how often it does that at most: one choice while you use Discord, and one while a game or another app is in front. Windows only, and there is no limit until you pick one.
  - Measured on one Windows PC with a 720p video playing in the chat: 42 % of one processor core without a limit, 16 % at 30 FPS. The graphics card had about 40 % less to do.
  - Lower looks less smooth when you scroll. Streams and videos inside Discord run at the rate you picked too.
  - The rate is a rough one, because it depends on your display. On a 144 Hz display, 60 FPS become about 72.
  - If Discord is completely covered or minimized, it draws nothing anyway, so the limit changes nothing there.

### Shield
- If you use two accounts: after switching, Shield now checks messages again that were your own before.

### New plugins
- **Voice Replay:** keeps the last seconds of your voice call in memory. When something good happens, press "Save now" in its window or Control+Alt+R, also in a game, and you get a sound file.
  - You choose how much it keeps, from 15 seconds to 5 minutes. 30 seconds take about 6 MB of memory, 5 minutes about 60.
  - Your own voice is in it while you aren't muted. With push to talk it is always left out. You can also turn it off with "My own voice too".
  - Files go to Music\Velacord, or to a folder you pick with "Choose folder".
  - It asks you once before it keeps anything. Leaving the call clears the memory, and "Turn off" in the same window stops it. Nothing is sent anywhere.
  - **Nobody in the call is told.** In many countries you need their okay first, so please ask.
- **Stream Panel:** start and stop your stream from a button beside Mute. Pick a screen or a window and the video codec Discord should use: AV1, H.265, H.264, VP9 or VP8, and a second one if the first isn't possible. Save it all as profiles, for example one for games and one for films.
  - The stream starts right away, without Discord's preview.
  - The codec also counts for your camera and for streams you start the normal way. People whose Discord can't play it may not see your stream.
- Both work on Windows only and stay off until you turn them on.
- Plugins that record sound or start streams now need a permission of their own. You see it on the plugin's page on velacord.dev.

### RAM Saver
- "Clean up now" and the RAM button now leave Discord's program code in memory, so Discord is quicker again afterwards. Windows only.

### Fake Live
- Turning it off now ends the stream the same way Discord's own button does.

### Permissions Viewer
- **Open someone's profile from a role:** in the "View Permissions" window of a server, go to "Members" and click a person. Discord's small profile card opens next to the list, the same one you get when you click a name in the chat. Press Esc or click somewhere else to close it.
- If someone isn't loaded on your device yet, the click also fills in their name.
- We could only try this on Windows. If the card doesn't open on Linux or a Mac, please tell us.

## Beta, Update 36

### Your own activity
- **Your game and your activity show up together:** since Update 35, Custom RPC and RPC Rotation kept pushing your activity in front of your game. Discord shows only one activity that says "Playing", so your profile jumped back and forth between the two. Now your activity says "Competing in" while a game runs, and both stay: yours in front, the game right behind it, and one below the other in your full profile. About 20 seconds after you close the game it says "Playing" again.
- The setting is now called "Show it next to your games". With it off, Discord shows only one of the two, the one that changed last. The types "Listening to", "Watching" and "Competing in" always show up together with a game, they stay as they are.

### Discord updates
- **Stuck on an older Discord:** on Windows, Velacord offered a new Discord version only if Discord's own updater was installed next to it. Everyone else just saw "Discord is older than Velacord supports", without a button. When starting, Velacord also held back its own updates until Discord was new enough. Now you get a "Download" button. The next restart installs the new version.
- This also works if Discord is on another drive than Windows.
- If Velacord isn't allowed to change the folder Discord is in, you still only get the notice.

### Names in Arabic and Hebrew
- **The time no longer covers the name:** with a name that reads from right to left, Discord put badges and the time on top of the name instead of next to it. That happens in Discord without Velacord too. Now everything stands next to each other.
- Works on Windows, Linux and Macs with an Intel chip. On Macs with an Apple chip it stays the way Discord draws it.

### Less memory
- **Big servers take less memory:** plugins get a copy of every member list you open, and Velacord kept those copies unpacked. Now they stay packed until a plugin needs them. Measured on one Windows PC with 24 plugins, after scrolling through 8 servers: about 200 MB, before it was about 230.
- If you barely open member lists, you won't notice a difference.
- Plugin files are read one after another at startup instead of all at once.

### Theme Studio
- **No more line in the middle of the chat:** with your own width for the channel list and a see-through chat, a thin line showed up in the chat when you moved the mouse over it. It was Discord's handle for resizing the channel list, in the wrong place. It is now hidden as long as your layout sets the width.

### Permissions Viewer
- **See the roles of a whole server:** right-click a server's icon or name and click "View Permissions". On the left are all roles, on the right what the picked role can do. A gray check mark means the permission comes from @everyone.
- **See who has a role:** click "Members", or right-click the role and pick "View members". Discord gives out up to 100 people per role. If someone isn't loaded on your device yet, click the row to show the name.
- Right-click a role to copy its color or ID, or use the two buttons next to "Members". Macs with an Apple chip only have the buttons.
- For the member list, the plugin now needs to read from your Discord account. If you already have it, Velacord asks you before it updates.

### Show Hidden Channels
- **Hidden channels can look like muted ones:** "Show hidden channels in gray" fades their name and icon. "Mark hidden channels with a crossed-out eye" puts an eye where the invite button would be. Channels you can open keep their buttons.
- Both are off until you turn them on. Right-click a hidden channel and open "Hidden channels" to switch gray, eye and lock without going to the settings.
- **Hide a single channel:** right-click a hidden channel and click "Hide this channel". To bring it back, right-click the server and click "Show the channels you hid".
- "Stop showing hidden channels" is in the server's right-click menu too.
- **Clicking a hidden voice channel no longer tries to join it.** Before, Discord kept waiting for a voice chat that never came. Now it says right away that you don't have access.
- Turning the plugin off and on again within a few seconds no longer leaves some hidden channels out.
- On Macs with an Apple chip, hidden voice channels still show the chat and invite buttons when you point at them.

### Channel list
- **Notes from plugins are back in the channel list:** Discord draws text channels in a new way, so plugins like Read-Only Marks and Quiet Channels no longer showed anything there.

### Plugins
- The window about plugins that didn't load now says so. Before, it always said their files were gone, even when that wasn't true.

## Beta, Update 35

### Works with the new Discord
- **Discord 2.0.102170** is supported. On Windows, the first start on it takes about 2 seconds instead of 16.
- **"3 extras not available in this Discord version":** nothing was broken there. The Velacord page also counted small things that never worked on this Discord, like the favorite star on videos. The line now only shows up when something that normally works is off.

### New plugin
- **Follow User:** right-click someone and click "Follow into voice". When they enter a voice channel you're allowed to join, you join it too, until you click "Stop following". You can follow one person at a time, and a box above your name shows who it is. It only takes you out of a call if you were in it with that person or alone. Windows only, off until you turn it on.

### Smoother with plugins
- **Only what you see gets redrawn:** when a plugin changed something small, like the name color or the status icon of one person, Velacord often redrew the whole Discord window, even if that person was nowhere on your screen. Now it redraws only the part that is visible, and only if it looks different.
- Plugin buttons that didn't change no longer cause a redraw.
- **Before and now**, measured on one Windows PC with 53 plugins on:
  - Opening another server: 1.2 seconds of CPU time in Update 34, 0.27 now. Discord without Velacord needs 0.18.
  - The first 5 seconds after the start: Velacord asked for 702 redraws of the whole window, now it's 6.
  - Clicking a folder with Better Folders: 6 to 9 short stutters per click, now none.
  - Scrolling and typing are the same as before.

### Opening another server
- **Roles, tags and role colors are there right away:** Show Roles In Chat, Role Color Everywhere, Mention Avatars, More User Tags and Stranger Info checked only every half second which server is open. The role next to a name showed up late and pushed the line around. Now they know at once.
- The same goes for the marks from New Member Marks and Quiet Channels, which took up to two seconds, and the button of Auto Delete Sent.
- Velacord asks plugins again only about the people on your screen, not about everyone you have seen since you started Discord.

### Better Folders
- **Folders open and close smoothly:** before, every click on a folder redrew the whole window five or six times in a row, and that stuttered. Folders now fold open and shut inside the second bar.
- With "Keep the small server icons" off, all servers of a folder flashed up for a moment when you closed it. Fixed.
- With "Slide the second bar" off, the second bar stayed empty for a moment before it disappeared. Fixed.
- Turning the second bar back on could leave a gap in the server list. Fixed.

### Your own activity
- **It stays on after a restart:** Custom RPC and Game Idler tried only once, before Discord was ready. After a restart nothing showed up until you turned the plugin off and on. Now every activity a plugin shows comes back by itself, also after you switch accounts.
- **It stays in front of your games:** Discord shows the game you started last first, so your own activity seemed to be gone while you played. Custom RPC and RPC Rotation now bring it back to the front within a few seconds. The game stays listed behind it. Turn off "Show it before your games" if you want the game first.
- **The time goes on:** with Custom RPC, RPC Rotation and Game Idler, the time no longer starts at zero after a restart if Discord is back within 15 minutes. Turning the plugin off and on starts it again.
- **You see your own buttons:** Discord hides the buttons of your activity from you, only others saw them. With Custom RPC you now see them too, on your card and in your profile, and you can click them to check the links. Windows only for now.

### Voice Spy
- "Show voice history" in the voice panel looks like a button now.

### Theme Studio
- **Discord button without the blue square:** under "Server bar" you can now turn off the background of the Discord button, the plus button and the compass button, each one on its own. Only the icon stays.
- **No more dark bands in a call:** with "Calls" set to see-through, black stripes stayed at the top and bottom of the call. They now follow the color and the "Solid" slider of "Calls".
- With the search field in the server bar turned on, "Find or start a conversation" showed up twice next to your direct messages. The one in the server bar now only shows where Discord's own is missing, and your servers use the free space.
- **Server bar at the top or bottom:** open folders stuck to each other, and the folder icon took up more room than a server. Now everything has the same distance, with a small gap between two open folders.
- The soundboard stays solid in a small window too and keeps its round corners.
- The tile of an activity in a call keeps its own black.
- If you colored only the chat or only the server list, a gray rest stayed next to the message box and at the bottom of the server list. Fixed.

## Beta, Update 34

### New plugin
- **Better Folders:** the servers of your open folders get their own bar next to the server list. It can also open and close folders for you, for example only one open folder at a time. Right-click a folder to change it. Windows only, off until you turn it on.

### Fake Nitro
- **Profile extras:** pick profile colors, a name style, an avatar decoration, a nameplate, a profile effect, a frame, an avatar and a banner in one window. Right-click yourself and click "Choose your profile extras". They are saved as invisible characters at the end of your real bio, and you can remove them there again. Only people with a plugin that reads them see your extras, everyone else sees your normal profile. In chats and lists they show up once someone has opened your profile.
- **Custom avatars and banners** load from Imgur, which sees your IP address. That's why you don't see other people's until you turn on "Show custom avatars and banners".
- **Hide someone's extras:** right-click the person and click "Hide profile extras".
- **Send as image file:** emojis and stickers can go out as an image instead of a link. Right-click an emoji or a server sticker in the picker to change it.
- **Soundboard sounds:** /sound sends a soundboard sound as a file.
- **Themes:** without Nitro, a Nitro theme you pick now stays on this PC. Before, the plugin sent your choice to Discord.
- **Your own stream size:** set the height, frames per second and bitrate of your streams right in Discord's stream menus: behind the gear before you go live, and under Stream Quality while you stream. "Discord's choice" leaves it to Discord. Discord can still limit it on its side.
- **Sharper streams:** other people's streams look sharper when you watch them bigger than they were sent. Right-click the stream and pick any graphics card or NVIDIA RTX, or use the same stream menus. Only you see it. Off until you turn it on.
- **Your own camera background:** choose a picture in Discord's camera menu, then pick any video background without a play symbol in Discord, and your picture shows instead. The picture stays on this PC, others only see it in your video.
- Stream size, sharper streams and the camera background don't work on Macs with an Apple chip yet.

### Questify
- **Update list:** a new button in /quests gets your quests from Discord right away. Before, the list only changed when Discord loaded it, for example on its quests page.
- **New quests by themselves:** with "Update by itself" in the same window, Questify asks Discord every 6 hours or once a day and tells you about new ones. Off until you turn it on.
- **Open in browser:** every quest has a button that shows it on discord.com. You still accept and claim quests yourself, Questify never does that for you.

### Theme Studio
- **Soundboard:** it has its own color and its own "Solid" slider now. Pick Soundboard under "What do you want to color?". Before, it took over how see-through your calls are, so with calls at 0 it had no background and you could barely read it. Until you change it, it takes the color of your calls and stays solid. A theme code with your own soundboard look needs this update on the other side too.

### Server list
- **Hide Servers, Hide Muted Servers and Focus Servers:** they said a server was hidden, but it stayed in the list. Hidden servers are gone now, inside folders too, and a folder with only hidden servers disappears with them. The red number on a folder still counts pings from servers you hid in it. Fixed on Windows, on Linux and macOS servers can still stay visible.

### Sticker picker
- **Server pictures:** the bar on the left and the title of each pack show your servers' pictures now. They were missing because of a bug in Discord itself, with or without Velacord. This works on its own, there is nothing to turn on. Tested on Windows so far.

### Windows launcher
- **Saved logins:** the launcher no longer looks through the logins saved in Windows. It did that only to keep you signed in when it brought the old separate Phoenix app to a newer Discord. If you still use that app, you may have to sign in once after such an update.
- The same code now always gives exactly the same file.

### Plugin settings
- A plugin's window now opens at the top. Before, it could open halfway down the page.

### Plugins
- **USRBG, GitHub Repos, Online Patterns, Say It Too, Hidden Chats and Shield:** their entries in the right-click menu have a fitting icon instead of a puzzle piece.
- **USRBG, GitHub Repos and Online Patterns:** the description now says where to find them on a computer: right-click a message.
- **Fake Presence, Status Presets, Status Schedule, Status While Active and Auto Dnd While Playing:** when they changed your status, your custom status was deleted and activity sharing was turned back on if you had it off. Now they only change what they should. If you use one of them, check once in Discord's settings whether activity sharing is still the way you want it.
- **The same five plugins:** if Discord asks for a short break, they wait and try again. Before, you could stay on Do Not Disturb after a call or a game.
- **Fake Presence:** with "Clear activities" on, your custom status is taken away while others see your fake status and put back afterwards.
- **Status Presets:** /statuspreset list shows one message instead of two.
- **Status While Active:** the first call after you turn the plugin on now counts too. Before, it was skipped.
- **Screenshare Alert:** missed the first stream or camera of people who were already in the call when you opened Discord or turned the plugin on. It knows them now.
- **LeakAudit:** if you turned it on during a call, it said "not connected" until something in the call changed. It shows your call right away now.
- **Voice plugins you turn on later** now know who is in which voice channel at that moment. Before, some of them only knew it as it was when you opened Discord.
- **Reaction Cleaner and Reaction Tools:** they remove your super reactions too. Before, those stayed on the message.
- **Reaction Stats:** it also counts reactions that Discord sends in groups, as it can do when many people react at once.
- **No Profile Themes:** name styles, avatar decorations and nameplates are gone in your friends list and your DMs too. Restart Discord after you turn it on.
- **Platform Indicators:** the icon next to your own name disappears when you go invisible.

## Beta, Update 33

### Security
- **Windows launcher:** it now checks that the update list is signed by us and that every file it downloads matches that list. Before, it only compared a checksum from the same website, so someone who took over the website could have sent you a changed file. We know of no case where that happened. If a check fails, nothing is installed and Discord starts with the version you have.
- **Windows launcher:** it no longer goes back to an older release when the website lists one.

### Plugins
- **Message Logger:** you can clear the logs of a single chat. Right-click the channel, or the person for a DM, go to "Message logger" and click "Clear logs in this channel" or "Clear logs in your DM". Other chats keep their logs, and what Message Vault saved stays too.
- **Markdown Tables:** when you edited your own message with a table, everyone got the drawn table instead of the one you wrote. Now your table is sent the way you wrote it, with your changes.
- **Blur NSFW:** when you edited your own message with a covered link, the spoiler marks around it were sent along, so everyone saw them. They now stay in your Discord.
- **Secret Leak Guard:** when it held back a reply and you pressed Enter again, the message went out as a normal message. It is a reply again now. The same goes for every plugin that holds back a message. Files you attached are not sent on the second try, so attach them again.

## Beta, Update 32

### Start
- **First start after an update:** about 3 seconds instead of 28 in our test on Windows. Velacord often had to search all of Discord again after an update. It now brings the places it needs along, for the Discord version it was checked with. If Discord updates before Velacord does, and on PTB, Canary, macOS and Linux, Velacord still searches once.
- **Every start:** about half a second faster in our test on Windows. One search ran on every start, now its result is kept. Plugin files are read at the same time instead of one after another.

### Updates
- **Plugin updates** are downloaded eight at a time instead of one after another. This helps when an update changes many of your plugins.

## Beta, Update 31

### Data folder
- **One fixed folder on Windows:** Velacord now keeps your plugins and settings in `%LOCALAPPDATA%\VelacordData`, the same folder for Discord, PTB and Canary. Before, it looked for Discord's data folder on every start. Your old folder is copied there once and checked before Velacord switches to it. If you used more than one, the one you used last counts and the others fill in what's missing. The old folder is removed after the next start that went fine.

### Start
- **Faster first start after an update:** Velacord searches Discord once for the places it needs. That took about 16 seconds in our test, before it was 26 to 38. Starts after that skip it. Before it starts Discord, the launcher now waits at most 1.5 seconds for the update check. The last 20 start times are noted in `start-times.txt` in the data folder, only on your PC.
- **Start with Windows:** Discord's own startup entry, which goes through Discord's updater, started Discord without Velacord. When Velacord starts with Windows itself, that entry is now removed. Otherwise it is pointed at Velacord.
- **Safe mode by mistake:** an error that Discord catches and keeps running after could put Velacord into safe mode. It no longer counts as a crash.

### Member list and role colors
- **Member list:** since Discord 2.0.101989, changes to platform icons, badges and colored role headers only showed after you scrolled. They show right away again. Discord had moved the place where it keeps these rows. Velacord now looks it up instead of using a fixed one.
- **Role Color Everywhere, wrong server:** on pages without a message box, like Members, names in voice channels got their colors from the server you had open before, or none at all. Plugins now go by the server whose channel list you see.
- **Role Color Everywhere, switching accounts:** names and role headers stayed gray after you switched accounts. They now get their colors right away.
- **Role Color Everywhere, voice channels:** names could turn gray after you changed servers or a setting, and stayed gray. They now get their color back by themselves.

### New plugin
- **Emoji Style:** show Discord's emojis in the Apple style, in chat, in the text box and in the emoji picker. Pick Apple in its settings. The pictures (about 20 MB) are downloaded once, straight from jsDelivr, and kept on your PC. jsDelivr sees your IP address, Velacord does not. Emojis already on screen change after a restart. A few of the newest emojis have no Apple picture yet and keep Discord's look. Windows only for now. It turns on when installed and changes nothing until you pick Apple.

### Plugins
- **Font Changer:** add any font from Google Fonts. Type its name, like Ubuntu, or paste its link in "Add a font from a link". A link to a .ttf or .otf file works too. The font is downloaded once, straight from Google Fonts or that link, kept on your PC and added to your Windows fonts for your account, so other programs can use it too. They see your IP address, Velacord does not. Then you pick where Discord uses it. Discord shows it after a restart. Windows only for now.
- **Font Changer** now needs web access to add a font, so it asks you once after the update. If you press Not Now, you keep the version you have. No plugin can load a font from a link without that permission.
- **Font Changer:** in safe mode it showed the Android settings. It now shows the normal ones and says that fonts can't be changed right now.

### Uninstall
- If you delete your Velacord settings when you uninstall, fonts you added with Font Changer are removed from Windows too.

## Beta, Update 30

### Updates
- **When a plugin update asks for more:** the window now shows the plugin's name instead of its file name, lists each new permission on its own line and says what the plugin does with it, taken from its note in the catalog.

### Two accounts
- **The account on screen:** with two accounts signed in, plugins kept making their Discord requests as the account Discord first started with, even after you switched. They now use the account you have open.
- **Only its messages:** plugins also heard messages and other events of the account in the background. They now only hear the account on screen.
- Both work on Windows and Linux. On Mac plugins still use the account Discord started with.

### Plugins
- **Fake Nitro:** stickers you can't use without Nitro stayed locked in Discord's sticker picker. Click any sticker and it is sent right away, then the picker closes. The locks, the Nitro banner and the colored background of locked packs are gone. On Mac the picker still looks and acts like before. Fake emojis sometimes showed up as GIFs instead of emojis, they now show as emojis. The plugin itself stays off until you turn it on. Inside it, "Include your own messages" is now on unless you turned it off, so your own messages show fake emojis and stickers as real ones too.
- **Expression Manager:** use the message menu to clone an emoji or sticker into one of your servers, under its name or one you pick. On Windows you can also right-click it in the emoji or sticker picker. Only servers where you're allowed to add emojis or stickers are listed. The emoji or sticker is downloaded from Discord and uploaded only to the server you pick.
- **Message Vault:** with Message Logger on, deleted messages never reached the vault. Every plugin now hears about a deleted message, so both keep it.
- **Session Notifier:** a new login could show up hours late. It now shows after about 5 seconds, with when that device was last active. For that it now also listens for Discord's note that a new login happened, and then asks Discord for your device list right away, besides the usual check every 20 minutes. After the update it asks you once whether it may do that.
- **Join Then DM Alert:** it could warn about people you had already talked to. Before it warns you, it now asks Discord for the message before the new one in that chat. If there is one, it stays quiet. After the update it asks you once whether it may read messages from Discord for that.
- **Permissions Viewer:** right-clicking a channel no longer showed View Permissions. It's back, and each role now has a plain gray card that lists what it's allowed first and what it's denied below.
- **No Reply Mention:** where Velacord can't change the reply bar, it showed @ON even though replies never ping there. It now tells you once.
- **Get Past Voice Blocks:** could be installed on Mac and Linux, where it does nothing. It is now offered on Windows only.

## Beta, Update 29

### New plugin
- **Get Past Voice Blocks:** for places where Discord works but calls never connect, because the internet provider blocks Discord voice. When a call starts, it first sends two tiny empty packets to the Discord voice server you're joining, which gets past some of these blocks. Nothing is saved and nothing goes anywhere else. Windows only for now, and off until you turn it on.

## Beta, Update 28

### Updates
- **Plugin updates come by themselves:** Velacord used to look for plugin updates only when Discord started, and then waited for you to click Apply. With Auto-update on, it now looks every hour and installs plugin updates on its own. You see a short "Plugins updated" note. If an update wants more access than before, it still asks you first.
- **Reload all:** after a plugin file changed on disk, Reload all restarted the old copy. It now loads the changed file.

### Plugins
- **Role Color Everywhere:** in voice channels, names with their own font and a gradient role stayed one color, and roles that start with the same color showed the wrong gradient. Those names now show their gradient, in the normal font. Mentions of people in chat now show their role gradient too, the same way Discord already draws it on role mentions. Macs with Intel chips keep one color there for now.
- **Mention Avatars:** right after you joined a server, mentions showed the Discord logo instead of the avatar or role icon, and kept it. Avatars and role icons now load once Discord has them.
- **Shield:** older messages in a server could be checked as if they were DMs. Someone with the same name as one of your friends was then marked as a likely scam, and "Not on your friends list" showed up in servers. Shield now knows the server of every message. In group DMs a matching name is no longer a warning either.
- **Show Hidden Channels:** while Discord loaded a big server, the plugin held it up for a moment. It now reads that data without making Discord wait.
- **Clear URLs:** a link with text or an emoji right after it, without a space, kept its tracking part. It is now cleaned too.

### Logs
- A warning about a slow plugin now says where in Velacord it came from, which makes it easier to find the cause.

## Beta, Update 27

### Plugins
- **Role Color Everywhere:** names in voice channels lost their role color. Discord now draws those names in a different place, and Velacord follows it there. Names in voice show their role color again, including gradient roles and while you hover them.
- **User Messages Pronouns:** in servers, people who only set pronouns for that server showed nothing, bots used up the lookups, and a failed lookup hid someone's pronouns for a whole day. Pronouns in a server now come from that server first, bots are skipped, and a failed lookup is tried again after an hour. Pronouns show in lowercase, or the way they were written if you pick that in the settings.
- **Plugins from Update 26:** the plugins of Update 26 did not reach you, so DM Categories was missing and the other changes stayed on the old version. They now arrive with the next update check.

## Beta, Update 26

### New plugin
- **DM Categories:** sort your DMs into categories you can collapse. Right-click a DM to add it to a category or move it to another one, right-click a category to rename it, pick any color, move it up or down or delete it. Your categories are saved on this PC and stay after a restart. Windows only for now, and off until you turn it on.

### Plugins
- **No Reply Mention:** this used to remove the ping from every reply, even when you switched the @ on. Replies now just start with the ping off. Click the @ in the reply bar to ping, or hold Shift when you click Reply. You can pick people with a right-click and roles from a server icon who always get pinged, or turn it around so everyone except them does. Type /noreply to see your list. Where Velacord can't change the reply bar, for example on Macs with Apple chips, replies never ping, like before.
- **Quick Delete:** adds a trash button to the bar that shows when you hover your own message. One click deletes it, without a confirmation. Delete Message in the right-click menu still asks first. Where the button works, the Quick Delete entry in the right-click menu is gone. Where Velacord can't add the button, for example on Macs, Linux and mobile, the menu entry stays like before.
- **Game Activity Toggle:** the button and its window now say that only others don't see your activity. You still see it yourself, which looked like hiding didn't work.
- **Platform Indicators:** the web icon was hard to make out at small sizes. It is now a simpler, bolder globe.
- **Right-click menus:** an entry a plugin adds to Discord's menu could disappear when you stopped the mouse on it for a moment and moved it again. It now stays until the menu closes.
- **Smaller pick windows:** a window that only asks you to pick one of a few buttons is now small instead of taking half the screen.

### Theme Studio
- **See-through call:** the Call color can now be made see-through like the other parts, all the way down to 0%. Theme codes you share keep it, but people on an older Velacord can't load a code with a see-through call.
- **Soundboard:** the soundboard you open in a call or from the voice panel now takes the Call color too, including its left strip and buttons.

## Beta, Update 25

### Windows
- **No more error sound in a call:** when you were in a call, minimized Discord and clicked it in the taskbar, Windows played its error sound and Discord sometimes stayed down. This also happens in Discord without Velacord. While Discord asks Windows whether the microphone or camera may be used, Windows throws away your click and beeps instead. Velacord now keeps the click, so Discord opens normally once the check is done.
- **The window keeps its size:** the fix from Update 24 is no longer needed and has been removed. It could make a maximized Discord come back smaller.
- **Faster start:** on PCs where Discord keeps its data in the old folder, Velacord waited 15 seconds at every start before it loaded the plugins. It now sees right away which folder Discord uses.
- **Opening Velacord while Discord runs:** if Discord is already open with Velacord, opening Velacord again now brings the open window to the front instead of starting Discord a second time.
- **Discord updates for every install:** some Discord installs never get updates from Discord, for example a build added by hand next to your normal Discord. Velacord said "Update Discord." there, but there was no way to do it. Velacord now downloads the Discord version it supports and puts it next to your current one. Restart once and Discord runs the new version.

### Theme Studio
- **Panel on top:** with the user panel at the top, joining a call makes the panel taller. The server name and banner stayed in place and ended up under the panel. Parts below the panel now move down with it, and in a narrow window parts next to the panel move aside instead of reaching under it.
- **Server bar at the bottom:** the green "you were in a voice channel" notice pushed the chat down over the server bar, so half of the server icons were hidden. The server bar now stays on top.
- **Resizing the window:** dragging the edge of the window with a custom layout was choppy. The layout followed one step behind the window and redrew the whole window again and again while you dragged. It now uses the new size right away and redraws once when you let go, so resizing is much smoother.

## Beta, Update 24

### Windows
- **Discord still stayed minimized:** after Update 23 a click on Discord in the taskbar could still show the long focus line while the window stayed down, with the Windows error sound. Discord sometimes drops the "show the window" message when it arrives in the middle of drawing a frame. Velacord asked Discord to redraw even while it was minimized, which made this much more likely. It no longer does that. When Discord gets focus but stays minimized, Velacord now shows it right away and redraws it, instead of waiting up to half a second.

## Beta, Update 23

### Windows and calls
- **Discord stayed minimized:** during a call with a stream, clicking Discord in the taskbar could bring it to the front without showing it. Windows played its error sound, and you had to click a few more times. Velacord now notices when Discord is in front but still minimized, and shows the window.

### Faster and smaller
- **Old plugin code is cleaned up:** Velacord keeps a ready-to-run copy of every plugin so they start fast. Copies of older plugin versions were never removed and could add up to more than 100 MB. They are now removed in the background at start.
- **Safe mode note:** on a fresh install the log could say "unclean-starts: path not found". The data folder is now created first.

### Plugins
- **Shield:** Discord's own notes in a chat, for example "you were alone in the call and got disconnected" from Clyde, are no longer flagged as a scam.
- **Fake Deafen:** "Deafened only (headphones crossed)" now really shows only the headphones crossed out. Before, it looked the same as the first choice.
- **DeArrow:** titles with letters like ä, ö, ü, é or Japanese were shown broken. A lookup that failed is tried again later instead of being kept until a restart.
- **Slowmode Marks:** the mark is now a snail, like the description says.

## Beta, Update 22

### Fixed
- **Patch Error at the first start:** if Discord started minimized or in the tray, Velacord could show "modal: hook installed but did not render" and offer an update. Nothing was broken. Velacord checked its welcome page while Discord drew nothing. It now waits until Discord is shown.

## Beta, Update 21

### Safer when Discord changes
- **Discord keeps working:** if a new Discord version makes Discord crash twice in a row, Velacord now pauses itself and Discord runs as usual. Before, only plugins turned off, and a crash that came a few minutes after the start was not noticed at all.
- Velacord turns back on by itself with its next update, or when you press Restart Normally in User Settings -> Velacord.

### Voice and calls
- **Moved by a server:** when a server moved you to another voice channel, for example from a waiting room into support, Discord could pull you straight back. Velacord passed broken values into Discord's voice join. Fixed.
- **Streams in calls:** with Double Click Voice Channel on, clicking a stream in your call could do nothing, so the stream view got stuck. Joins into the channel you are already in, and moves by a server, now always go through, whatever plugin filters joins.

### Plugins after the data move
- **Missing plugins come back:** if plugins are turned on but their files are gone, Velacord asks once and installs them again from the plugin catalog. Your settings stay.
- **Old folder:** plugins and settings left in the old data folder are now brought over once, even if the new folder already had a few plugins.
- **Restart now** only shows up after the plugin update is done.

### Fixes
- **Fake Presence:** the menu opens again on the current Discord version.
- **Made by:** the team pictures on plugin pages load again when Discord has not seen that person yet.
- **Game Activity Toggle:** custom status is shown by default. Discord may clear your custom status when you hide it, so set it again after.

## Beta, Update 20

### Fixed
- **Plugins gone after Update 19:** with the new version, Discord moves its data to a new folder on Windows. Velacord then looked in the new, empty folder, so your plugins and settings seemed gone. They were never deleted. On the next start, Velacord brings your plugins, their settings and saved data over from the old folder by itself. The old folder stays as it is.

## Beta, Update 19

### Works with the new Discord
- **Discord 2.0.101989:** Discord changed a lot of small things inside, and with the new version Discord could close right at the start or when you opened a channel. Velacord finds its way around the new version again on Windows, macOS and Linux.
- Settings, menus, commands, the user panel, Theme Studio, voice volume and the image viewer all work on the new version again.

### Faster start
- **Slow start after turning on the PC:** when the network wasn't ready yet, Discord could wait up to 20 seconds for Velacord's update check. Now it waits at most 3 seconds and then starts.

### Theme Studio
- **Calls in DMs:** the call area at the top of a DM stayed black. It now uses your call color, like calls on a server.

### Fixed
- **Show Hidden Channels:** a server could vanish from your server list, or open with no channels at all. The plugin no longer changes the data Discord loads a whole server with. It opens the locked channels one by one afterwards, so the server always loads.
- **Hide Muted Servers:** if Discord sends a mute end time Velacord can't read, the server now stays in your list instead of staying hidden for good.

### Known gaps
- On Macs with an Apple chip, zooming in the image viewer and moving the bars with Theme Studio are off for now.
- Pressing an item in the GIF menu passes only the link, not the whole GIF.

## Beta, Update 18

### Message Vault
- **Pick your servers:** the list of servers stayed empty after a Discord change. It shows all your servers again, with a search and a switch for each one.
- **Easier to find:** open Message Vault and press Choose servers. The line next to it says what is being saved right now.
- The switches now move when you click them.
- If you pressed All or None while the list was empty, your choice was cleared. Please check it once.
- Messages from servers show the server name next to the channel again.

### Show Hidden Channels
- **Cleans up after itself:** when you turn the plugin off, remove it or start in safe mode, Velacord hides the channels again, also after a restart. Before, thousands of them could stay in your channel list.
- It saves less often, because it skips channels that didn't really change.

### Theme Studio
- **Forum posts:** the bar at the top of a post now shows your picture or color. Messages no longer shine through it.
- **Free areas:** an area you placed over another one now shows your picture behind it instead of a flat color.
- **Friends page:** the Active Now cards are now as see-through as the chat, and only get a little darker when you move the mouse over them.

### Fixed
- **Spotify Controls:** the progress bar redraws only its own part of the window, twice a second instead of five times.
- **Voice Timeline:** server names show up again.
- **Join Then DM Alert:** the message now says more clearly that someone wrote to you for the first time, and when they joined.

### Known gaps
- The fix for the bar in forum posts doesn't work on Macs with an Apple chip yet.

## Beta, Update 17

### Uninstall Velacord inside Discord
- **New button:** open Discord's settings, go to Velacord and press Uninstall at the bottom. You are asked first.
- You choose if your Velacord settings are kept or deleted. That means your plugin choices, themes and everything plugins saved.
- Discord itself and your login stay. On Windows, the Discord shortcuts, autostart and Discord links that Velacord had taken over open normal Discord again.
- Nothing is sent anywhere.

### Known gaps
- If you use Show Hidden Channels, turn it off and wait about 10 seconds before you uninstall. Otherwise the hidden channels can stay in your channel list.
- If you have a Velacord badge, turn it off first. Otherwise your ID stays on velacord.dev for up to 7 days.
- On Windows, a small copy of the uninstaller stays in your Temp folder. You can delete it.

## Beta, Update 16

### Faster messages
- **Plugins no longer hold up Discord:** some plugins look at chats and messages while they load. Discord had to wait for them, and a slow plugin could slow down other things too. Now only the part a plugin is looking at waits, and everything else keeps loading.
- Plugins that check a loading chat or DM now go first, before other plugin work in the background.
- **Spotify Controls:** when the Spotify login ran out, it asked Discord for a new one about every second. Now it gets the new one right away. If Spotify doesn't answer, it waits 30 seconds and then longer each time.
- **User Messages Pronouns:** it loaded a profile every 1.5 seconds in busy chats. Now it loads at most 40 an hour, starts with the newest people, and remembers them for a day while Discord is running.

- **RAM Saver:** it also cleaned up while Discord was still visible, for example on a second screen next to a game. Discord then had to load everything again and felt slow. Now it only cleans up and restarts while Discord is minimized or in the tray.
- **More User Tags:** it searched all loaded messages again for every person in a chat. Now it does that once.

### New plugin: Lag Check
- Messages slow or DMs not opening? Type /lag and press Check now. It tells you if it is Discord, your internet or a Velacord plugin, and names the plugin.
- The check opens discord.com and discordstatus.com without your account. Both see your IP address, like with every website.
- The times stay in memory only and are gone when you close Discord. Nothing is saved or sent to Velacord.

### Fixed
- **Message Logger:** a deleted message no longer turns into a solid red bar when you move the mouse over it. You can read it again.
- **Spotify Controls and Spotify Share Commands:** after switching accounts they kept using the Spotify of the old account.
- **Version number:** Velacord always showed 1.0.0 in the settings. It now shows the real version and the day it was built.

### Known gaps
- If your connection to Discord drops, messages still arrive late until Discord has reconnected. Velacord can't change that, but Lag Check shows it.

## Beta, Update 15

### Show Hidden Channels
- **See who can get in:** open a locked channel to see the roles and members with access. Click a name to open the profile.
- **What Discord still tells us:** for most hidden channels Discord no longer says who was let in, for example who opened a ticket. You then see the owner and everyone with Administrator, because they can open every channel. If Discord sends the full list, you see all of it.
- The members come from what your Discord has already loaded. Nothing is sent to Discord for this.

### Image Zoom
- **The lens is back:** it stopped showing up after a Discord update. Velacord now finds the right place by itself, so the next Discord update is less likely to break it.
- **Hold or click:** hold the left mouse button on an opened picture to see the lens. A short click zooms like Discord always does.
- Letting go of the lens no longer zooms or closes the picture.
- The lens starts at 250 pixels instead of 100. If you changed the size before, yours stays.
- It is now listed for Windows only, because the lens never worked on Linux and macOS.

### RAM Saver
- It is now listed for Windows and Linux only, because it can't free memory on macOS.

## Beta, Update 14

### Velacord badge
- **Easier question:** Velacord asks once if you want to show your Velacord badge. The text is shorter and says in plain words what happens if you say yes or no. Your Discord ID is only saved on velacord.dev after you say yes.
- **7 days instead of 60:** if you stop using Velacord, your ID is deleted from velacord.dev after 7 days. If you come back later and your badge is still turned on, it shows again by itself.
- **Turning it off works for everyone:** when you turn your badge off, your ID is deleted right away, like before. Other people now stop seeing the badge within a few minutes. Before, they could see it until they restarted Discord.

### Known gaps
- If you uninstall Velacord without turning the badge off first, your ID stays on velacord.dev for up to 7 days.

## Beta, Update 13

### Linux after signing in
- We signed in on Linux and went through the plugins there, with more than 330 of them turned on at the same time. Most of them work as they do on Windows.
- **Everything shows right away:** colors, badges and buttons from plugins now appear as soon as you change them. On X11 they often waited until you moved the mouse.
- **More plugins do their job on Linux:** faces on reactions, plugin rows in the menu of a role, styled names in voice channels, pictures in mentions, server names in a server bar at the top or bottom, plugin panels above your name and blurred messages.
- **Sounds and speech:** Custom Sounds, Read Aloud, Voice Narrator and the other plugins that play or say something now do so on Linux and macOS. On Linux speech needs Speech Dispatcher or eSpeak, which most desktops already have. If it is missing, the plugin tells you.
- **Copy and paste:** plugins use Discord's own clipboard on Linux, so you no longer need wl-copy, xclip or xsel. Clean Paste, Paste Guard and the other paste plugins now work there.
- **Jumps:** plugins that take you to a message, channel or person work on Linux and macOS.
- **Custom RPC** and the other plugins that show an activity work on Linux and macOS.
- **RAM Saver** frees memory on Linux. Restarting Discord in the background stays Windows only.
- **Typing Indicator** is no longer limited to Windows.
- **Hidden Chats:** the hotkeys work on Linux and macOS while Discord is open in front of you.

### Fixed
- **Server List Indicators** showed "? on" on every system. It now counts your online friends and servers again, and the number changes by itself.
- **Permissions Viewer** and **Channel History** stopped reading channels after Discord changed where it keeps them. Both work again.
- **Who Reacted** showed no or wrong faces on the current Discord version.
- **Member list:** names no longer disappear behind badges and tags. The tags get shorter instead.
- **Plugins you turn on later** now know your own status and who is online at that moment. Before, some of them only worked after a restart.
- **Bypass Status** lost track of your status after a Discord update. It works again and needs one permission less.
- **Member Count** writes big numbers the way your language does again, like 6.492 in German. It now only needs to read from Discord, not write.
- **Server Tooltip Details:** long lines no longer run out of the box. They break into several lines.
- **Location Guard, Mass Ping Guard and Message Signature** did not know which server you were writing in, so they stayed quiet on servers. They now work there too.
- **Hide Media, Hide on this device and Reveal All Spoilers** did nothing if Discord was quiet for a minute. The change now waits until Discord passes it on.
- **Message Logger** no longer brings back pictures you hid with Hide Media.
- **Favorite Anything:** the star on pictures is back. Videos have none on a computer, and the description now says so.
- **Role Color Everywhere:** mentions in chat have the person's role color again. A mention you are still typing keeps its normal color.
- **Text Statistics** no longer counts dots in links and numbers as sentences.
- **Hidden Chats:** a new hotkey works right after you change it, without a restart.
- The question to restart Discord shows the plugin's real name.
- **Voice Server Info:** /voiceserver shows its answer once, not twice.
- **Server Activity, Voice Rush Hours and Online Patterns:** every bar now has its label. Before, you saw bars without knowing which day or hour they stood for.
- **Server Staff** shows names instead of "Unknown member".
- **Theme Studio:** when you open the layout editor, the member list has its frame right away.

### Known gaps
- Linux was tested on Ubuntu 24.04 with X11. Other distributions and Wayland after signing in are not tested yet.
- **Fake Live** and **StreamProof** only work on Windows. Fake Live now says so instead of blaming the Discord version.
- After "Hide on this device", "Hide media" or "Reveal all spoilers" the message only changes with the next thing that happens on Discord, such as a new message. On a quiet account that can take a while.
- **Hidden Chats:** the decoy screen, "Lock when minimized" and "Capture protection" only work on Windows. The settings now say so. The panic hotkey still hides your chats on Linux.
- This update was not tried on a Mac.
- Custom RPC and the other activity plugins are built for Linux now, but we have not seen them running there while signed in.

## Game Activity Toggle 1.1.0

- **New in the catalog:** a gamepad button in your panel. It opens a small menu where you pick what others should not see: games, music, videos, streams, your custom status or everything else. Press "Hide now" and it is gone for others, press "Show again" and it comes back.
- It stays hidden after a restart until you press "Show again" or turn the plugin off.
- It only covers Discord on this PC. Your phone or console can still show a game.
- It changes no setting of your account. It leaves your activities out of what this PC sends.
- Only this plugin changed, so there is no new version of Velacord itself.

## Beta, Update 12

### Theme Studio: build your own layout
- **Edit with the mouse:** open /theme and press "Edit with the mouse". Drag the title bar, server bar, channel list, member list, your panel, chat and message box where you want them. Dock them to an edge, put them in the middle, leave them floating or hide them, and pull the handles to change their size. Undo, Redo and Reset all are right there, and nothing is kept until you press Done.
- **Server bar at the top or bottom:** it becomes a horizontal row. The mouse wheel scrolls it sideways, the white marks sit below the icons, and the search field can move into the bar. Icons can be round, bigger or smaller, with more or less space between them.
- **Pictures:** one picture can run behind the whole window, title bar and server bar included. Each area can also have its own picture.
- **Share it as a file:** "Save as file" writes your whole theme into one file, with your layout and your pictures. A friend opens it with "Open a file". The short code still works and holds the layout too, but no pictures.
- **New design "Bottom Bar":** server bar at the bottom, your panel on top, made for your own picture.
- **Every setting only changes itself:** change one color and the rest stays Discord's own. Move an area and your colors, pictures and sizes stay as they are. Picking another design changes the colors and keeps your layout, pictures and font. Only "Bottom Bar" brings its own server bar.
- Themes and codes from Update 11 keep working. Theme Studio still sends nothing.

### Fixed
- **Show Hidden Channels:** the locked channels are gone right away when you turn the plugin off or remove it. Before, they stayed in the list.
- **Forum posts:** with a Theme Studio design, messages no longer show through the bar at the top of the post.
- **Velacord windows:** the bar at the top of a forum post no longer shows on top of them, and clicks no longer go through to it.
- **Gradient themes:** your own color for menus, settings, profile card or calls only changes that part. The gradient stays everywhere else.
- **Role Color Everywhere:** names in voice channels change color right away when someone gets or loses a role, or when a role is changed or deleted. Before, the old color often stayed until you switched servers, and some people had no color at all.
- **Accent color and corners** now reach reactions and other parts inside messages too.
- **Show Hidden Channels:** with two signed-in accounts, the channels of one account no longer end up in the other.

### Known gaps
- Update 12 was tested on Windows. The Mac and Linux versions are built from the same code, but nobody has tried the new layout there yet.
- On Apple Silicon Macs and Linux, Discord keeps a background picture you replaced in memory until you restart it.
- In a server bar at the top or bottom, the server name shows above the icon only on Windows.
- On Macs, your accent color and corners don't reach reactions and other parts inside messages yet.
- With a picture behind the chat, messages show through the bar at the top of a forum post.
- **Role Color Everywhere:** mentions in chat don't get the role color on the current Discord version. Voice channels only work on Windows, role headers in the member list on Windows and Linux. On Macs the plugin does nothing yet. The plugin's description now says so too.
- The older Discord version 2.0.101321 was not tested with Update 12. There, the bar of a forum post can still show on top of Velacord's windows.

## Security Sounds 1.0.3

- The harsh beeps are now soft chimes.
- The volume starts at 5 instead of 70. If you picked a volume yourself, it stays. You can change it in the plugin's settings and listen to it with "Play test sound".
- Only this plugin changed, so there is no new version of Velacord itself.

## Beta, Update 11

### New: Theme Studio
- **Theme Studio** is our own theme plugin. Type /theme and change Discord while you look at it. Every change shows right away, no restart needed.
- **Colors:** server bar, channel list, chat, member list, your panel, message box, menus, settings, profile card, calls, accent and text each have their own color. The areas of the main window can also be see-through.
- **Your own background picture**, with visibility, blur, zoom and position. A copy stays on your PC and is never part of a theme code you share.
- **Move things:** server bar, channel list and member list go left or right, your panel goes to the top or the bottom. You can also put space between the areas, round their corners and make the channel list wider or narrower.
- **Font:** pick any font that is installed on your PC.
- **19 designs to start from.** Seven are ours. Twelve use the colors of themes made by other people, each with the name of its author. Their licenses are listed in [DESIGNS.md](plugins/theme-studio/DESIGNS.md).
- Save your own themes, share them as a short code, undo a change, or turn everything off and Discord looks like before.
- The plugin starts after you install it, but Discord looks the same until you pick a design or change something. It sends nothing.

### New: Linux, experimental
- Velacord can now be installed on Linux. We tested that Discord starts with it and reaches the login screen, on X11 and on Wayland. We have **not** tested it after signing in, so please tell us what works and what doesn't.
- The first start takes about half a minute until Discord's window shows up, because Velacord has to look through the new Discord file once. The starts after that take a few seconds.
- Install it with `curl -fsSL https://assets.velacord.dev/plugins/velacord-linux.sh | sh`. It needs an x86-64 PC and the new Discord app. If Discord is missing, the script tells you how to get it.

### Improved
- **Questify** has its own window now: type /quests to see each quest with its reward, your progress and the time left. It can remind you before a quest ends or a reward runs out. It only reads what Discord loads and never finishes a quest for you.
- **Show roles in chat:** the role and its icon now stay together in front of the server tag.
- **Secret Leak Guard** recognizes much more before a message goes out: passwords written like pw:, pw= or "my password is …", PINs, backup codes, more kinds of tokens and keys, and now also email addresses and PayPal accounts. It still only asks, pressing Enter again sends the message. The check runs on your PC, nothing is saved or sent. Email and PayPal are on after the update and can be turned off in its settings.
- **Personal Info Guard** finds the same email addresses and PayPal accounts.
- **RAM Saver:** the button above the server list is narrower.
- The Velacord shortcut has its own icon now instead of Discord's.

### Fixed
- **Spotify Controls:** the panel also shows up when you are not in a call, and a new song shows up faster after you skip.
- Status dots were grey with any theme turned on.
- Buttons that plugins add to the message box and to your panel were hard to see in light themes. They now have the same color as Discord's own buttons.
- The green update icon kept coming back on Windows. Discord offered an older version as an update.

### Known gaps
- Theme Studio was tested on Windows. The Mac and Linux versions are built from the same code, but nobody has tried them on a real Mac or after signing in on Linux yet.
- In a forum post, Discord's bar for reacting and following can show on top of Velacord's windows.
- The older Discord version 2.0.101321 can't move the bars and the member list on Macs and Linux.

## Beta, Update 10

### Works with the new Discord
- Velacord now supports Discord 2.0.101652 on Windows and macOS. Discord updates itself to that version, and many plugins stopped working there.
- Every new Discord version is now checked automatically, and an update only goes out after that check has passed.

### Fixed
- A plugin you install or turn on now shows up right away. Before, the plugin page kept showing the old state until something else refreshed it, for example a check for updates.
- If the plugin list does not load the first time, Velacord tries again by itself. The Refresh button now really loads the list again.
- **Global Badges:** if you turn on your own Velacord badge, velacord.dev knows right away instead of up to a minute later. The badge is still off until you turn it on.
- **VolumeBooster:** the volume you set for a person stays where you put it. Before, the slider jumped back when you opened the menu again and the person could suddenly be far too loud.
- **VolumeBooster:** the slider in the menu shows the real percentage and simply goes further. It now goes up to 300% by default, and up to 1000% if you change it in the plugin's settings. 300% is really three times as loud, before it was louder than it said.
- **VolumeBooster** now remembers boosted volumes after a restart, and a quieter volume always wins over a remembered louder one.
- Keyboard shortcuts and plugin dropdowns without a selection no longer pass a broken value to Discord.

- On Windows the new Discord moves its data to another folder. Velacord now follows it, so your plugins and settings stay.

- **ShowHiddenChannels:** channels you are allowed to open are no longer locked. This happened when two accounts were signed in, even on your own server. Channels that were locked by mistake are repaired when Discord starts.
- **StatusWhileActive** no longer guesses your status when Discord gives no answer. It could show you as online while you were invisible. **AutoDndWhilePlaying** got the same fix, and both no longer mix up two signed-in accounts.
- **JumpToDate**, **RpcStats** and **SecuritySounds** use your time zone correctly.
- **LinkDestination** now really follows short links step by step and stops before known IP loggers.
- **ReadingList** can now open links to other websites.
- **Translate** no longer writes the text or your Kagi token into the log when the connection fails.

### Privacy
- Every plugin was read line by line. Each one that uses the web, or keeps data about you or others, now has a note in the catalog that says so before you install it. [PLUGIN-DATA.md](PLUGIN-DATA.md) lists them all.
- The plugin pages on velacord.dev now show what each plugin is allowed to do.
- **Global Badges:** your own badge is off until you turn it on, also if you had it on before by default. Velacord asks you once, and "No thanks" deletes your Discord ID from velacord.dev.
- **Global Badges:** turning your badge or the plugin off deletes your Discord ID from velacord.dev right away. IDs that are not used anymore are deleted after 60 days.
- The short hash of your IP address is now mixed with a random value that is thrown away every day, so it can't be matched from one day to the next.

### Corrected descriptions
- **FakeDeafen** does not mute your microphone. Others can still hear you, the old description said they can't.
- **VoiceSpy** only sees servers you share with someone, not every server.
- **Shield** is not an antivirus. It looks for warning signs in files, links and messages, so keep your own antivirus.
- **QuickBlur:** a blur outside of messages stays at its place on the screen, so it can cover something else after you scroll or switch channels.
- **StreamQuiet** and **StreamSafeServers** only work while you go live on Discord, not with other screen sharing.
- **Snooze** silences message notifications. Calls and friend requests still come through.
- **ClientSideBlock** hides messages and typing of a person, not everything.
- **HiddenChats:** the PIN only locks the screen, it does not protect your files.
- **SilentEdit** loses attachments, reactions and pins of the old message.
- About 70 more plugins got a clearer description, or a note about what they save on your PC.

### Removed
- **ReviewDB** is no longer in the catalog. It shows public reviews about people, written by strangers, on a service we don't run. It also signed in to that service with another app's name instead of Velacord, which was wrong. If you have it installed it stays, but it gets no more updates. You can uninstall it in the plugin list.
- **ThemeLibrary** is no longer in the catalog. It loaded its themes from the theme site of another project, used a lot of memory, and could only use the colors and corners of a theme, so most themes did not look like their picture. We are working on our own theme support. Until then, DesktopThemes has built-in themes and takes your own theme files.
- **FixEmbeds:** one mirror for X links was removed because of its offensive name.
- **QuickBlur:** Auto mode was removed. It only faded message texts and did not hide avatars, and six of its switches did nothing. Press F8 and click what you want blurred, that is a real blur. **HideComposerButtons** and **NoAccidentalCalls** each lost a switch that only worked on phones.

### Not working on Discord 2.0.101652 yet
- **Everywhere:** colored mention text in chat, some plugin commands, AvatarViewer, and favorites for media.
- **macOS:** the Mac version was checked against the new Discord file, but not on a real Mac. These are missing there: role colors in the member list headers and in the message box, voice name colors, WhoReacted, BetterRoleContext, and FakeLive. On Macs with Apple chips, VolumeBooster and mention avatars are missing too.
- If something else is broken for you, please tell us on our Discord.

### Improved
- **VolumeBooster** now also works on Intel Macs.
- Unused code was removed from more than 130 plugins.

## Global Badges 0.8.3

- The "Velacord User badge" setting is now off by default. Before, installing the plugin sent your Discord ID to velacord.dev without asking. That was a mistake.
- Turning the setting off deletes your ID on velacord.dev.
- While the setting is on, your ID is sent at start and then every 12 hours. Before, it was sent every minute because the time was never saved.
- velacord.dev no longer stores IDs sent by older versions of the plugin.

## Beta, Update 9

### Safer
- Plugins from outside the official catalog (a file, a link or another repository) no longer start right away. Velacord first shows where the plugin comes from and what it is allowed to do, and only installs it if you say yes.
- Every plugin now has a memory limit of 256 MB. A plugin that goes over it is stopped and restarted, and Discord keeps running.

### Improved
- Each plugin's page shows how much memory it has used since Discord started.

### Clearer
- **Global Badges** now says exactly what velacord.dev keeps: your Discord ID until 60 days after you last used Velacord, and a short hash of your IP address for one day to stop abuse. It also says that the IDs of people on your screen are looked up there to show their badges.

## Beta, Update 6 (2026.12.14.1605)

### New
- **WhoReacted:** shows the avatars of the people who reacted, right under the reactions.
- **VolumeBooster:** turn the user and stream volume up past 200%. The volume is remembered for every person.
- **BetterRoleContext:** right click a role to copy its color or look at its icon.

### Improved
- Plugin panels like Spotify Controls and the account buttons now sit inside the user panel, under the voice buttons, or above your profile when you are not in a call.
- **Spotify Controls:** play, pause, shuffle and repeat react the moment you click, and the progress bar moves smoothly.
- **Message Vault** and **DM Stats** have a cleaner look. Saved images in Message Vault load much faster and open with a click.
- Plugins use less memory. With all plugins on, Discord needs about 100 MB less.
- Pictures in plugins have rounded corners everywhere.

### Removed
- **CallTimer:** Discord already shows how long you are in a call.

## Beta, Update 5 (2026.12.14.0835)

### New
- **RoleColorEverywhere:** mentions in chat and in the message box show the person's role color, and role headers in the member list show the role color.
- **MentionAvatars:** user mentions show the person's avatar, and role mentions show the role icon.
- **ImageZoom:** hold the left mouse button on an image in the media viewer to look at it through a zoom lens. Scroll to zoom, hold Shift while scrolling to change the lens size.

### Fixed
- **FakePresence:** others now see the status you picked, while you keep your real status yourself. For example, Do Not Disturb still mutes your notifications while others see you as invisible.

## Beta, Update 4 (2026.12.13.1928)

### New
- **GifPaste:** picking a GIF puts its link into the message box instead of sending it right away.
- **KeepCurrentChannel:** Discord opens the channel you were in when you closed it, instead of the friends list.

### Fixed
- Messages a plugin holds back (like GifPaste or Forward Guard) no longer show a "could not be delivered" message.
- Shield no longer flags Discord's own system messages as a scam.

## Beta, Update 3 (2026.12.13.1853)

### New
- **Velacord badge:** on start, Velacord asks once whether others may see that you use Velacord. You can change it any time in Global Badges.

### Improved
- **Privacy:** velacord.dev no longer publishes a list of all Velacord users. Global Badges only asks about the person whose profile you open.

## Beta, Update 2 (2026.12.13.1639)

### Improved
- **Updates:** after a Velacord update, Discord restarts by itself so the new version runs right away. If you are in a call, it waits until the call ends.
- **Update notice** in Settings shows how many plugins have updates instead of a long list of names.

### Fixed
- Dragging the account buttons no longer drags channels along.

## Beta, Update 1 (2026.12.13.1447)

### New
- **QuickBlur:** press F8 and click anything to blur it: messages, DMs, servers, whole areas. The blur is a real blur, not a solid box. A frame shows what you are about to blur (blue) or unblur (red). Esc finishes, Del clears everything. Clicks don't open chats while you are picking.
- **Account buttons** can be dragged to a spot of your own.

### Improved
- **FakeDeafen, FakePresence, FakeActivity and Ignore Activities** apply right away when you toggle them, without a channel switch or a rejoin.
- **Member list:** voice icons appear and disappear live, and only the changed rows are redrawn instead of the whole list.
- **Voice Timeline:** the side panel shows participants and activity like the original, and clock times line up.
- **Call timer** is one compact line, and the account buttons sit in the channel column.
- **Sticker Blocker** shows a sticker again right away when you unblock it.
- **Update notice** shows how many plugins were updated instead of listing every name.

### Fixed
- **FakeLive** streams its text card instead of the whole Discord window.
- The member list no longer loses voice icons when a plugin starts late.
- The installer shows one entry per Discord install, with Canary, PTB and Development named.

## Beta 1 (2026.12.13.1136)

First public beta.
