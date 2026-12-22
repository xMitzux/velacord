import { execFileSync } from "node:child_process";
import { createHash, createPrivateKey, createPublicKey, sign, verify } from "node:crypto";
import { copyFileSync, cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { crc32 } from "node:zlib";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const target = process.env.CARGO_TARGET_DIR ?? join(repo, "target");

const usage = `Usage: node scripts/release.mjs [options]

  --loader <file>     phoenix.dll from the release build (${join(target, "release", "phoenix.dll")})
  --launcher <file>   phoenix-inject.exe from the release build (${join(target, "release", "phoenix-inject.exe")})
  --plugins <dir>     built plugins with index.json (${join(repo, "web", "plugins")})
  --macos <dir>       folder with libphoenix-macos-arm64.dylib and/or libphoenix-macos-x86_64.dylib
  --linux <dir>       folder with libphoenix-linux-x86_64.so and/or libphoenix-linux-aarch64.so
  --out <dir>         where dist goes (${join(repo, "dist")})
  --site <dir>        velacord-site checkout, its public/_assets is replaced with the new files
  --tag <tag>         release tag of the binaries (the loader version)
  --key <file>        Ed25519 private key that signs version.json (or VELACORD_SIGNING_KEY)
`;

const options = { loader: join(target, "release", "phoenix.dll"), launcher: join(target, "release", "phoenix-inject.exe"), plugins: join(repo, "web", "plugins"), out: join(repo, "dist") };
const args = process.argv.slice(2);
for (let at = 0; at < args.length; at++) {
   const flag = args[at];
   if (flag === "--help" || flag === "-h") {
      console.log(usage);
      process.exit(0);
   }
   const name = flag.replace(/^--/, "");
   if (!["loader", "launcher", "plugins", "macos", "linux", "out", "site", "tag", "key"].includes(name) || args[at + 1] === undefined) {
      console.error(`Unknown or incomplete option ${flag}\n\n${usage}`);
      process.exit(1);
   }
   options[name] = resolve(args[++at]);
   if (name === "tag") options.tag = args[at];
}

const fail = (message) => {
   console.error(message);
   process.exit(1);
};

const need = (file, what) => {
   if (!existsSync(file)) fail(`${what} is missing: ${file}`);
   return readFileSync(file);
};

const discord = JSON.parse(need(join(repo, "web", "discord.json"), "web/discord.json").toString("utf8"));
if (!discord.desktop) fail("web/discord.json has no desktop versions");
const checked = JSON.parse(need(join(repo, "web", "discord-checked.json"), "web/discord-checked.json, run scripts/check-build.mjs --accept").toString("utf8"));
const git = (...rest) => execFileSync("git", ["-C", repo, ...rest], { encoding: "utf8" }).trim();
if (checked.locators !== git("rev-parse", "HEAD:crates/sigs") || git("status", "--porcelain", "--", "crates/sigs")) fail("crates/sigs changed since the last check, run scripts/check-build.mjs --accept");
for (const key of ["windows-x86_64", "macos-x86_64", "macos-aarch64", "linux-x86_64"]) {
   const desktop = discord.desktop[key.split("-")[0]];
   if (!desktop || desktop !== checked.builds[key]) fail(`web/discord.json names Discord ${desktop} for ${key}, checked was ${checked.builds[key]}`);
}

const places = JSON.parse(need(join(repo, "crates/runtime-desktop/located/windows-x86_64.json"), "the list of places for Windows").toString("utf8"));
if (places.discord !== checked.builds["windows-x86_64"]) fail(`the list of places is for Discord ${places.discord}, checked was ${checked.builds["windows-x86_64"]}, run scripts/ship-places.mjs`);

const keyFile = options.key ?? (process.env.VELACORD_SIGNING_KEY && resolve(process.env.VELACORD_SIGNING_KEY));
if (!keyFile || !existsSync(keyFile)) fail("no signing key, pass --key or set VELACORD_SIGNING_KEY");
const signingKey = createPrivateKey(readFileSync(keyFile));
const trusted = [...(readFileSync(join(repo, "crates/runtime/src/update.rs"), "utf8").match(/const SIGNING_KEYS[\s\S]*?\n\];/)?.[0] ?? "").matchAll(/\[\s*(0x[^\[\]]+)\]/g)]
   .map((match) => Buffer.from(match[1].split(",").map((byte) => byte.trim()).filter(Boolean).map(Number)))
   .filter((key) => key.length === 32);
if (!trusted.length) fail("no SIGNING_KEYS in crates/runtime/src/update.rs");
const ownKey = createPublicKey(signingKey).export({ format: "der", type: "spki" }).subarray(-32);
if (!trusted.some((key) => key.equals(ownKey))) fail(`${keyFile} is not one of the keys the runtime trusts`);
const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");

const LIMIT = Number(readFileSync(join(repo, "crates/runtime/src/fetch.rs"), "utf8").match(/pub const LIMIT: usize = (\d+) << 20;/)?.[1]) * 2 ** 20;
if (!(LIMIT > 0)) fail("no LIMIT in crates/runtime/src/fetch.rs");

const mask = readFileSync(join(repo, "crates/runtime/src/seal.mask"));
const lock = readFileSync(join(repo, "crates/runtime/src/seal.lock"));
if (mask.length !== 32 || lock.length !== 32) fail("seal.mask and seal.lock must hold 32 bytes each");
const key = Buffer.from(mask.map((byte, at) => byte ^ lock[at]));
const MAGIC = Buffer.from("VLC\x01", "latin1");
const WASM = Buffer.from([0x00, 0x61, 0x73, 0x6d]);

const stream = (nonce, body) => {
   for (let at = 0, block = 0n; at < body.length; at += 32, block++) {
      const counter = Buffer.alloc(8);
      counter.writeBigUInt64LE(block);
      const pad = createHash("sha256").update(key).update(nonce).update(counter).digest();
      for (let i = 0; i < 32 && at + i < body.length; i++) body[at + i] ^= pad[i];
   }
   return body;
};

const seal = (plain) => {
   if (plain.subarray(0, 4).equals(MAGIC)) {
      const opened = stream(plain.subarray(4, 20), Buffer.from(plain.subarray(20)));
      if (!opened.subarray(0, 4).equals(WASM)) fail("a sealed plugin does not open with this key");
      return plain;
   }
   if (!plain.subarray(0, 4).equals(WASM)) fail("a plugin is not WebAssembly");
   const nonce = createHash("sha256").update("velacord-seal").update(key).update(plain).digest().subarray(0, 16);
   const sealed = Buffer.concat([MAGIC, nonce, stream(nonce, Buffer.from(plain))]);
   if (!stream(nonce, Buffer.from(sealed.subarray(20))).equals(plain)) fail("sealing did not round-trip");
   return sealed;
};

const marker = (bytes, what) => {
   const found = [...bytes.toString("latin1").matchAll(/phoenix-version:([\w.-]+);/g)].map((match) => match[1]).filter((version) => !/^#+$/.test(version));
   const versions = [...new Set(found)];
   if (versions.length !== 1) fail(`${what} has ${versions.length ? `several version markers (${versions.join(", ")})` : "no version marker"}`);
   return versions[0];
};

const dll = need(options.loader, "the Windows loader");
const exe = need(options.launcher, "the Windows launcher");
if (!dll.subarray(0, 2).equals(Buffer.from("MZ"))) fail(`${options.loader} is not a Windows binary`);
if (!exe.subarray(0, 2).equals(Buffer.from("MZ"))) fail(`${options.launcher} is not a Windows binary`);
const loader = marker(dll, options.loader);
if (loader === "0") fail("the loader was built without a version (git was not found), set VELACORD_VERSION and build again");
if (loader.includes("-pre.")) fail(`${loader} is a prerelease build, unset VELACORD_PRERELEASE and build again`);
const tag = options.tag ?? loader;
if (!/^[\w.-]+$/.test(tag)) fail(`${tag} is not a usable release tag`);

const binaries = new Map([
   ["phoenix-windows-x86_64.dll", dll],
   ["velacord-windows-x86_64.exe", exe],
]);
let macos = false;
if (options.macos) {
   for (const arch of ["arm64", "x86_64"]) {
      const name = `libphoenix-macos-${arch}.dylib`;
      const file = join(options.macos, name);
      if (!existsSync(file)) continue;
      const bytes = readFileSync(file);
      if (!bytes.subarray(0, 4).equals(Buffer.from([0xcf, 0xfa, 0xed, 0xfe]))) fail(`${file} is not a 64-bit Mach-O library`);
      const version = marker(bytes, file);
      if (version !== loader) fail(`${name} is ${version}, the Windows loader is ${loader}; build both from the same commit`);
      binaries.set(name, bytes);
      macos = true;
   }
   if (!macos) fail(`${options.macos} holds no libphoenix-macos-*.dylib`);
}
let linux = false;
if (options.linux) {
   for (const arch of ["x86_64", "aarch64"]) {
      const name = `libphoenix-linux-${arch}.so`;
      const file = join(options.linux, name);
      if (!existsSync(file)) continue;
      const bytes = readFileSync(file);
      if (!bytes.subarray(0, 5).equals(Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2]))) fail(`${file} is not a 64-bit ELF library`);
      const version = marker(bytes, file);
      if (version !== loader) fail(`${name} is ${version}, the Windows loader is ${loader}; build both from the same commit`);
      binaries.set(name, bytes);
      linux = true;
   }
   if (!linux) fail(`${options.linux} holds no libphoenix-linux-*.so`);
}
for (const [name, bytes] of binaries) {
   if (bytes.length > LIMIT) fail(`${name} is ${bytes.length} bytes, over the ${LIMIT} byte download limit`);
}

const index = JSON.parse(need(join(options.plugins, "index.json"), "plugins/index.json").toString("utf8"));
if (!Array.isArray(index) || index.length === 0) fail("plugins/index.json lists no plugins");

const out = options.out;
rmSync(out, { recursive: true, force: true });
const site = join(out, "site");
mkdirSync(join(site, "plugins"), { recursive: true });
mkdirSync(join(out, "binaries"), { recursive: true });

const plugins = {};
const wasm_plugins = {};
const sha256 = {};
const listed = [];
for (const entry of index) {
   if (typeof entry?.name !== "string" || !/^[a-z0-9_-]+$/i.test(entry.name)) fail(`index.json has an invalid entry ${JSON.stringify(entry)}`);
   if (entry.format === "wasm") {
      const sealed = seal(need(join(options.plugins, `${entry.name}.wasm`), `${entry.name}.wasm`));
      writeFileSync(join(site, "plugins", `${entry.name}.wasm`), sealed);
      wasm_plugins[entry.name] = crc32(sealed);
      sha256[`${entry.name}.wasm`] = sha(sealed);
   } else {
      const source = need(join(options.plugins, `${entry.name}.js`), `${entry.name}.js`);
      writeFileSync(join(site, "plugins", `${entry.name}.js`), source);
      plugins[entry.name] = crc32(source);
      sha256[`${entry.name}.js`] = sha(source);
   }
   listed.push(entry);
}
writeFileSync(join(site, "plugins", "index.json"), JSON.stringify(listed, null, 2) + "\n");

const launcher_crcs = { "velacord-windows-x86_64.exe": crc32(exe) };
sha256["velacord-windows-x86_64.exe"] = sha(exe);
const scripts = [...(macos ? ["velacord-macos.sh"] : []), ...(linux ? ["velacord-linux.sh", "install-discord.sh"] : [])];
for (const name of scripts) {
   const script = need(join(repo, "scripts", name), name);
   if (script.includes(13)) fail(`${name} has Windows line endings, no shell would run it`);
   writeFileSync(join(site, "plugins", name), script);
   launcher_crcs[name] = crc32(script);
   sha256[name] = sha(script);
}

const loader_crcs = {};
for (const [name, bytes] of binaries) {
   writeFileSync(join(out, "binaries", name), bytes);
   if (/\.(?:dll|dylib|so)$/.test(name)) loader_crcs[name] = crc32(bytes);
   sha256[name] = sha(bytes);
}
writeFileSync(join(out, "binaries", "SHA256SUMS.txt"), [...binaries].map(([name, bytes]) => `${sha(bytes)}  ${name}\n`).join(""));

if (Object.keys(discord.loaders ?? {}).length) console.warn("web/discord.json maps Discord builds to older loaders, which this release does not carry; they are left out of version.json");
copyFileSync(join(repo, "web", "discord.json"), join(site, "discord.json"));

const version = { loader, loader_crcs, launcher_crcs, plugins, wasm_plugins, discord_loaders: {}, sha256 };
const manifest = Buffer.from(JSON.stringify(version, null, 2) + "\n");
const signature = sign(null, manifest, signingKey);
if (!verify(null, manifest, createPublicKey(signingKey), signature)) fail("the version.json signature does not verify");
writeFileSync(join(site, "version.json"), manifest);
writeFileSync(join(site, "version.sig"), signature.toString("base64") + "\n");
writeFileSync(join(site, "release.json"), JSON.stringify({ tag, files: [...binaries.keys()].sort() }, null, 2) + "\n");

if (options.site) {
   if (!existsSync(join(options.site, "wrangler.jsonc"))) fail(`${options.site} is not the velacord-site checkout`);
   const assets = join(options.site, "public", "_assets");
   rmSync(assets, { recursive: true, force: true });
   cpSync(site, assets, { recursive: true });
   console.log(`copied the site files into ${assets}`);
}

const size = (dir) => readdirSync(dir, { withFileTypes: true }).reduce((sum, item) => sum + (item.isDirectory() ? size(join(dir, item.name)) : statSync(join(dir, item.name)).size), 0);
const mb = (bytes) => `${(bytes / 2 ** 20).toFixed(1)} MB`;
console.log(`Velacord ${loader}, release tag ${tag}`);
console.log(`${Object.keys(wasm_plugins).length} sealed plugins, ${Object.keys(plugins).length} script plugins, site files ${mb(size(site))} in ${site}`);
for (const [name, bytes] of binaries) console.log(`  ${basename(name)}  ${mb(bytes.length)}  crc ${crc32(bytes)}`);
console.log(`version.json signed, ${Object.keys(sha256).length} SHA-256 hashes`);
console.log(`Upload everything in ${join(out, "binaries")} to the ${tag} release of xMitzux/velacord-releases.`);
