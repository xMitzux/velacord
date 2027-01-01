<div align="center">

<img src=".github/assets/banner.png" alt="Velacord: plugins for the new Discord" width="100%">

**Plugins for Discord Phoenix, the new native Discord app.**

[![Release](https://img.shields.io/github/v/release/xMitzux/velacord-releases?label=release&color=5865F2)](https://github.com/xMitzux/velacord-releases/releases/latest)
[![Platforms](https://img.shields.io/badge/platforms-Windows%20%7C%20macOS%20%7C%20Linux%20(experimental)-5865F2)](https://velacord.dev/#download)
[![Discord](https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white)](https://discord.gg/rpdjNWG8Wj)
[![License](https://img.shields.io/badge/license-EUPL--1.2-5865F2)](LICENSE)

[Download](https://velacord.dev/#download) · [velacord.dev](https://velacord.dev) · [Plugins](https://velacord.dev/plugins/) · [Write a plugin](https://velacord.dev/write-a-plugin/) · [Changelog](CHANGELOG.md) · [Discord](https://discord.gg/rpdjNWG8Wj)

</div>

---

Phoenix is Discord's rewrite in Rust. It is fast and light, and there is no web page left to inject into. Velacord brings plugins back: it loads next to Phoenix, hooks into it and gives plugins a safe way to change what you see and what gets sent.

> Velacord is currently in beta. Expect bugs, and please report them on the [Discord server](https://discord.gg/rpdjNWG8Wj).

## Features

- **416 plugins** for security, privacy and quality of life. Each one has its own page with what it does and which permissions it needs: [velacord.dev/plugins](https://velacord.dev/plugins/).
- **Shield:** warnings for scam messages, phishing links, fake invites and dangerous files, right in your chats.
- **Privacy tools:** Discord Lock (locks Discord behind your PIN, Windows), QuickBlur (blur anything on screen with one key), Secret Leak Guard (asks before you send a password, token, email address or PayPal account), StreamProof, Hidden Chats, FakeLive and more.
- **Theme Studio:** your own colors, pictures and font. Drag the server bar, lists, panel and chat where you want them, also to the bottom or the middle. Type /theme, every change shows right away. Your pictures and themes stay on your PC until you save a theme as a file and send it to someone.
- **Glass UI:** Discord made of glass, with your desktop, your wallpaper, your own picture or your Discord theme shining through (Windows). Type /glass to open it.
- **Fonts and emojis:** add any font from Google Fonts with its name or link (Font Changer), and show Discord's emojis in the Apple style (Emoji Style). Both download only when you ask, straight from Google Fonts or jsDelivr, and keep the files on your PC. Windows only for now.
- **Less memory:** on Windows, Velacord hands memory Discord isn't using back to Windows, also during a call. If you like, limit how often Discord draws, for example to 30 FPS while a game is in front. Both are in Velacord's settings under "Performance".
- **Sandboxed plugins:** plugins are compiled to WebAssembly and only get the permissions they ask for, and the note in the catalog tells you what a plugin sends or keeps before you install it.
- **Open source:** the core, the plugin interface, the kit for writing plugins and all 416 plugins are in this repository.
- **Write your own:** plugins are written in Rust. See [Write a plugin](https://velacord.dev/write-a-plugin/).
- **Discord stays untouched:** Phoenix itself is never modified. Start Discord normally and you get plain Phoenix, start it through Velacord and you get the plugins. What Velacord changes in Windows is in the [FAQ](#faq).
- **Automatic updates:** press "What's new" under **Updater** in Discord's settings to read what an update changes before you install it. Every downloaded file is checked against a published checksum before it is used. Inside Discord and in the Windows launcher, Velacord also checks the signature of the update list. The start scripts for macOS and Linux don't check the signature yet.

## Download

| Platform | How |
|---|---|
| Windows | Download the installer from [velacord.dev](https://velacord.dev/#download) |
| macOS | `curl -fsSL https://assets.velacord.dev/plugins/velacord-macos.sh \| sh` |
| Linux (experimental) | `curl -fsSL https://assets.velacord.dev/plugins/velacord-linux.sh \| sh` |

Linux needs an x86-64 PC and the new Discord app. It was tested signed in on Ubuntu 24.04 with X11. The first start takes about half a minute until Discord's window shows up.

All release files are on [velacord-releases](https://github.com/xMitzux/velacord-releases/releases/latest), together with what Velacord installs, where, and how to remove it.

## FAQ

**Is Velacord safe?**
The code is right here. Plugins run in a sandbox with the permissions listed on their page. Velacord itself does not send your messages, your token or your files anywhere. Some plugins use another service to do their job, for example Translate sends the text you translate to Google or Kagi. [PLUGIN-DATA.md](PLUGIN-DATA.md) lists what each plugin sends, downloads or keeps. Get Past Voice Blocks, if you turn it on, sends two tiny empty packets to the Discord voice server each time a call starts, so calls get past some provider blocks. Voice Replay, if you turn it on, keeps the last seconds of your calls in memory and writes them to your PC only when you save. The others in the call are not told, so ask them first. Font Changer and Emoji Style download fonts or emoji pictures only when you ask them to, straight from Google Fonts or jsDelivr. Those services see your IP address, Velacord does not.

**What about the Velacord badge?**
It comes with the Global Badges plugin and is off until you turn it on. Velacord asks you once, and your ID is only sent after you say yes. If you turn on "Velacord User badge" in its settings, velacord.dev keeps your Discord ID until 7 days after you last used Velacord and a short hash of your IP address for one day. Turning the setting off deletes your ID there. While Global Badges is on, the IDs of people on your screen are looked up on velacord.dev to show their badges.

**Can I get banned for using it?**
Using any client mod is against Discord's Terms of Service. No bans for using Velacord have been reported so far, but use it at your own risk. Plugins with a higher risk, like Quest Completer, say so in red in the catalog and on their page.

**Why does my antivirus warn me?**
The files are not code-signed yet, so Windows SmartScreen or an antivirus may flag them. You can build Velacord yourself from this repository.

**Where are my plugins and settings stored?**
On Windows in `%LOCALAPPDATA%\VelacordData`, one folder for Discord, PTB and Canary. It stays on your computer. If you used an older version, Velacord moves your old folder there once and removes the old one after the next start. It also notes how long its last 20 starts took in `start-times.txt` there, only on your computer.

**What does it change in Windows?**
Discord's own files stay as they are. Velacord adds its own shortcuts to your desktop and Start menu, and it takes over two entries that belong to Discord, so Discord opens with Velacord there too:

- **Start with Windows:** if Discord starts with Windows, it starts through Velacord. If you turned on "Open with your computer", Discord's own entry is removed, so Discord doesn't start twice.
- **Links:** `discord://` links, like invites you open from your browser, go through Velacord.

If your Discord is too old for Velacord, you get a "Download" button. Press it and Velacord gets the newer version from Discord's own servers and puts it into Discord's folder at the next restart. It doesn't change anything in it.

If you have the older Discord Phoenix app, its shortcuts open Velacord too. Uninstalling gives the entries back to Discord. Only an entry that was removed doesn't come back by itself, turn it on again in Discord's settings.

**How do I remove a plugin?**
Open Discord's settings, go to **Plugins**, press the gear or the "i" on the plugin and then **Uninstall**. Only this plugin is removed. Your settings for it stay on your computer, and you can get it back from the Plugin Catalog any time.

**How do I uninstall Velacord?**
Open Discord's settings, go to **Velacord** and press **Uninstall** at the bottom. You are asked first, and you choose if your Velacord settings are deleted too. Discord closes, and Discord itself and your login stay. If you delete your settings, fonts you added with Font Changer are removed from Windows too.

Three things to do first:

- If you use **Show Hidden Channels**, turn it off and wait about 10 seconds, otherwise the hidden channels can stay in your channel list.
- If you have a Velacord badge, turn it off, otherwise your ID stays on velacord.dev for up to 7 days.
- If you saved profile extras with **Fake Nitro**, remove them in the same window, otherwise they stay in your bio as invisible characters.

If Discord doesn't open anymore, you can do it without it. On Windows, quit Discord and run `%LOCALAPPDATA%\Velacord\velacord.exe --uninstall`. On macOS, run `curl -fsSL https://assets.velacord.dev/plugins/velacord-macos.sh | sh -s -- --uninstall`. On Linux, run `curl -fsSL https://assets.velacord.dev/plugins/velacord-linux.sh | sh -s -- --uninstall`. This keeps your Velacord settings.

## Building

On Windows you need:

- Rust 1.97 or newer with the `stable-x86_64-pc-windows-gnu` toolchain
- [llvm-mingw](https://github.com/mstorsjo/llvm-mingw/releases) (the `ucrt-x86_64` zip) with its `bin` folder on your `PATH`

llvm-mingw has no `libgcc`, so make a folder with two copies in it: `lib/clang/<version>/lib/windows/libclang_rt.builtins-x86_64.a` as `libgcc.a` and `x86_64-w64-mingw32/lib/libunwind.a` as `libgcc_eh.a`. Then point Rust at it and build:

```sh
export RUSTFLAGS="-L path/to/that/folder"
cargo +stable-x86_64-pc-windows-gnu build --release -p phoenix-loader -p phoenix-inject
```

That gives you `phoenix.dll` and the launcher `phoenix-inject.exe` in `target/release/`. The first build takes around ten minutes.

Plugins live in [`plugins/`](plugins) and are bundled with `node web/tools/bundle-plugins.ts`. What a plugin can do is described in [`api/`](api), and the Rust kit for it is in [`crates/sdk`](crates/sdk).

## License

Velacord is licensed under the EUPL-1.2, see [LICENSE](LICENSE) and [NOTICE](NOTICE).
