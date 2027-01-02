#!/bin/sh
# Installs Velacord on a Mac without Discord, with a stand-in for Discord and
# for Velacord's library, starts it, updates it and removes it again.
#
#   sh scripts/check-macos-installer.sh
set -eu

apps=/Applications
home="$HOME/Library/Application Support/Velacord"
here=$(cd "$(dirname "$0")" && pwd)

fail() {
   echo "FAILED: $1" >&2
   exit 1
}

passed() { echo "ok: $1"; }

[ "$(uname -s)" = Darwin ] || fail "this check needs macOS"
for taken in "$apps/Discord.app" "$apps/Velacord.app" "$home"; do
   [ ! -e "$taken" ] || fail "$taken is already there, and this check would replace it"
done

work=$(mktemp -d)
site=$work/site
arch=$(uname -m)
file=libphoenix-macos-$arch.dylib
server=
clean() {
   [ -z "$server" ] || kill "$server" 2>/dev/null || :
   rm -rf "$work" "$apps/Discord.app" "$apps/Velacord.app" "$home"
}
trap clean EXIT

crc_of() { gzip -c <"$1" | tail -c 8 | od -An -N4 -tu4 | tr -d ' \n'; }

publish() {
   cat >"$work/library.c" <<LIBRARY
#include <stdio.h>
__attribute__((constructor)) static void loaded(void) {
   FILE *proof = fopen("$work/loaded", "w");
   if (proof) { fputs("$1", proof); fclose(proof); }
}
LIBRARY
   cc -dynamiclib -arch "$arch" -o "$site/plugins/$file" "$work/library.c"
   codesign --force --sign - "$site/plugins/$file" 2>/dev/null
   cat >"$site/version.json" <<VERSION
{
  "loader": "$1",
  "loader_crcs": { "$file": $(crc_of "$site/plugins/$file") },
  "launcher_crcs": { "velacord-macos.sh": $(crc_of "$site/plugins/velacord-macos.sh") },
  "discord_loaders": {}
}
VERSION
}

start_and_expect() {
   rm -f "$work/loaded"
   "$apps/Velacord.app/Contents/MacOS/velacord"
   tries=60
   while [ ! -s "$work/loaded" ] && [ $tries -gt 0 ]; do
      sleep 0.5
      tries=$((tries - 1))
   done
   [ "$(cat "$work/loaded" 2>/dev/null)" = "$1" ] || fail "Discord's copy didn't load Velacord $1"
   pkill -f "$home/Velacord.app" || :
   sleep 1
}

mkdir -p "$site/plugins" "$apps/Discord.app/Contents/MacOS" "$apps/Discord.app/Contents/Resources"
stand_in() {
   printf '#include <unistd.h>\nint main(void) { sleep(%s); return 0; }\n' "$1" >"$work/discord.c"
   cc -arch "$arch" -o "$apps/Discord.app/Contents/MacOS/Discord" "$work/discord.c"
}

sign_stand_in() { codesign --force --sign - "$apps/Discord.app" 2>/dev/null; }

requirement_of() { codesign -d -r- "$1" 2>/dev/null | sed -n 's/^#* *designated => //p'; }

hash_of() { codesign -dvvv "$1" 2>&1 | sed -n 's/^CDHash=//p'; }

stand_in 20
cat >"$apps/Discord.app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.hnc.Discord</string>
<key>CFBundleExecutable</key><string>Discord</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>2.0</string>
<key>CFBundleVersion</key><string>102170</string>
</dict></plist>
PLIST
sign_stand_in

cp "$here/velacord-macos.sh" "$site/plugins/"
publish 1.0-first
port=$((20000 + $$ % 20000))
python3 -m http.server --bind 127.0.0.1 --directory "$site" "$port" >/dev/null 2>&1 &
server=$!
export VELACORD_SITE="http://127.0.0.1:$port"
curl -fsS --retry 10 --retry-connrefused --retry-delay 1 -o /dev/null "$VELACORD_SITE/version.json"

sh --version | head -n 1
curl -fsSL "$VELACORD_SITE/plugins/velacord-macos.sh" | sh
[ "$(cat "$home/version")" = 1.0-first ] || fail "Velacord wasn't downloaded"
codesign --verify "$apps/Velacord.app" || fail "Velacord.app isn't signed"
plutil -lint "$apps/Velacord.app/Contents/Info.plist"
[ -s "$apps/Velacord.app/Contents/Resources/Velacord.icns" ] || fail "Velacord.app has no icon"
passed "the command from the README installs Velacord"

start_and_expect 1.0-first
passed "Velacord starts Discord's copy with itself in it"

name_of() { plutil -extract CFBundleIdentifier raw "$1/Contents/Info.plist"; }
signed_as() { codesign -dv "$1" 2>&1 | sed -n 's/^Identifier=//p'; }
[ "$(name_of "$apps/Discord.app")" = com.hnc.Discord ] || fail "Discord's own app got another identifier"
[ "$(name_of "$home/Velacord.app")" = tools.velacord.discord ] || fail "the copy still goes by $(name_of "$home/Velacord.app")"
[ "$(signed_as "$home/Velacord.app")" = tools.velacord.discord ] || fail "the copy is signed as $(signed_as "$home/Velacord.app")"
passed "macOS tells the copy and Discord apart, so what one is allowed doesn't block the other"

publish 1.1-second
start_and_expect 1.1-second
passed "Velacord updates itself at the next start"

granted=$(requirement_of "$home/Velacord.app")
first=$(hash_of "$home/Velacord.app")
[ -n "$granted" ] && [ -n "$first" ] || fail "the copy says nothing about its signature"
sleep 1
stand_in 21
sign_stand_in
start_and_expect 1.1-second
[ "$(hash_of "$home/Velacord.app")" != "$first" ] || fail "the copy wasn't made anew after Discord changed"
codesign --verify -R="$granted" "$home/Velacord.app" || fail "macOS would ask for every permission again, it knows the copy as: $granted"
passed "what macOS allowed the copy also holds after Discord changed"
before=$(crc_of "$apps/Discord.app/Contents/MacOS/Discord")

curl -fsSL "$VELACORD_SITE/plugins/velacord-macos.sh" | sh -s -- --uninstall
[ ! -e "$apps/Velacord.app" ] && [ ! -e "$home" ] || fail "something of Velacord is left"
[ "$(crc_of "$apps/Discord.app/Contents/MacOS/Discord")" = "$before" ] || fail "Discord's app was changed"
passed "uninstalling removes Velacord and leaves Discord as it was"
