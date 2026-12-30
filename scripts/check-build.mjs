import { execFileSync, spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { Readable } from "node:stream";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";
import { createBrotliDecompress } from "node:zlib";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const usage = `node scripts/check-build.mjs --sigscan <file> [options]

Downloads Discord's newest stable build for every platform and checks that
Velacord finds everything it needs in it.

  --sigscan <file>  the built sigscan
  --cache <dir>     keeps the downloads there
  --if-new          stops early when web/discord-checked.json already has the newest build
  --accept          records the build in web/discord.json when every platform passes`;

const TARGETS = {
   "windows-x86_64": { platform: "win", arch: "x64", binary: "files/Discord.exe" },
   "macos-x86_64": { platform: "osx", arch: "x64", binary: "files/Discord.app/Contents/MacOS/Discord" },
   "macos-aarch64": { platform: "osx", arch: "arm64", binary: "files/Discord.app/Contents/MacOS/Discord" },
   "linux-x86_64": { platform: "linux", arch: "x64", binary: "files/bin/discord-phoenix" },
};
const PINNED = ["linux-x86_64", "windows-x86_64"];
const MOST = 2 ** 30;
const NEEDED = [
   "gateway: list of events",
   "requests: way out",
   "requests: way back",
   "access: gate",
   "gpui: sizes and fields",
   "gpui: divs and texts",
   "dialog: own window",
   "mouse: kept from what's behind",
   "page: text fields",
   "settings: a section",
   "settings: rows at the side",
   "menu: messages",
   "menu: people and places",
];

const options = {};
const args = process.argv.slice(2);
for (let at = 0; at < args.length; at++) {
   const name = args[at].replace(/^--/, "");
   if (["if-new", "accept"].includes(name)) options[name] = true;
   else if (["sigscan", "cache"].includes(name) && args[at + 1]) options[name] = resolve(args[++at]);
   else {
      console.error(usage);
      process.exit(2);
   }
}

const fail = (message) => {
   console.error(message);
   process.exit(1);
};

async function newest({ platform, arch }) {
   const response = await fetch(`https://discord.com/api/updates/distributions/phoenix/manifests/latest?channel=stable&platform=${platform}&arch=${arch}`);
   if (!response.ok) fail(`Discord answered ${response.status} for ${platform} ${arch}`);
   const { full } = await response.json();
   const url = new URL(full.url);
   if (url.protocol !== "https:" || !url.hostname.endsWith(".dl2.discordapp.net") || !url.pathname.startsWith("/distro/phoenix/")) fail(`unexpected download address ${url}`);
   if (!/^[0-9a-f]{64}$/.test(full.package_sha256)) fail(`no checksum for ${platform} ${arch}`);
   return { version: full.host_version.join("."), url: url.href, sha256: full.package_sha256 };
}

async function hash(file) {
   const sum = createHash("sha256");
   await pipeline(createReadStream(file), sum);
   return sum.digest("hex");
}

async function download(build, file) {
   if (existsSync(file) && (await hash(file)) === build.sha256) return;
   const response = await fetch(build.url);
   if (!response.ok) fail(`Discord answered ${response.status} for ${build.url}`);
   if (Number(response.headers.get("content-length")) > MOST) fail(`${build.url} is too large`);
   await pipeline(Readable.fromWeb(response.body), createWriteStream(file));
   if ((await hash(file)) !== build.sha256) fail(`${build.url} does not match its checksum`);
}

async function unpack(file, dir, binary) {
   const tar = spawn("tar", ["-x", "-f", "-", binary], { cwd: dir, stdio: ["pipe", "inherit", "inherit"] });
   const done = new Promise((finish) => {
      tar.on("error", () => finish(-1));
      tar.on("close", finish);
   });
   const piped = await pipeline(createReadStream(file), createBrotliDecompress(), tar.stdin).then(
      () => undefined,
      (error) => error,
   );
   if ((await done) !== 0 || piped || !existsSync(join(dir, binary))) fail(`cannot unpack ${binary} from ${file}${piped ? `: ${piped.message}` : ""}`);
   return join(dir, binary);
}

function check(binary, optional) {
   const run = spawnSync(options.sigscan, [binary, "check"], { encoding: "utf8", maxBuffer: 2 ** 26 });
   if (run.error) fail(`${options.sigscan}: ${run.error.message}`);
   const lines = run.stdout.split(/\r?\n/);
   const misses = lines.filter((line) => line.startsWith("MISS"));
   const found = lines.filter((line) => line.startsWith("ok ")).length;
   const about = (name) => (line) => line.slice(6).startsWith(`${name} `);
   const lost = misses.filter((line) => !optional.some((name) => about(name)(line)));
   const idle = optional.filter((name) => !misses.some(about(name)));
   return { found, total: found + misses.length, lost, idle };
}

if (!options.sigscan || !existsSync(options.sigscan)) fail(usage);
const list = join(repo, "web", "discord.json");
const listed = JSON.parse(readFileSync(list, "utf8"));
const builds = Object.fromEntries(await Promise.all(Object.entries(TARGETS).map(async ([key, target]) => [key, await newest(target)])));
for (const [key, build] of Object.entries(builds)) console.log(`${key}: newest is ${build.version}`);
const system = (key) => key.split("-")[0];
const git = (...rest) => execFileSync("git", ["-C", repo, ...rest], { encoding: "utf8" }).trim();
const seen = join(repo, "web", "discord-checked.json");
const last = existsSync(seen) ? JSON.parse(readFileSync(seen, "utf8")) : { builds: {} };
if (options["if-new"] && last.locators === git("rev-parse", "HEAD:crates/sigs") && Object.entries(builds).every(([key, build]) => last.builds[key] === build.version)) {
   console.log("BUILD-ALREADY-CHECKED");
   process.exit(0);
}

const optional = JSON.parse(readFileSync(join(repo, "scripts", "optional-locators.json"), "utf8"));
for (const [key, names] of Object.entries(optional)) {
   const needed = names.filter((name) => NEEDED.includes(name));
   if (needed.length) fail(`Velacord doesn't work without ${needed.join(", ")}, take it off the optional list of ${key}`);
}
const cache = options.cache ?? mkdtempSync(join(tmpdir(), "check-build-"));
mkdirSync(cache, { recursive: true });
let broken = 0;
const sizes = {};
for (const [key, target] of Object.entries(TARGETS)) {
   const build = builds[key];
   const file = join(cache, `${key}-${build.version}.distro`);
   const dir = join(cache, `${key}-${build.version}`);
   await download(build, file);
   sizes[key] = statSync(file).size;
   mkdirSync(dir, { recursive: true });
   const { found, total, lost, idle } = check(await unpack(file, dir, target.binary), optional[key]);
   const few = total < 100;
   console.log(`${key} ${build.version}: ${found} of ${total} found, ${lost.length} lost${few ? ", too few ran" : ""}`);
   for (const line of lost) console.log(`   ${line}`);
   for (const name of idle) console.log(`   ${name} is found again, take it off the optional list`);
   if (lost.length || idle.length || few) broken++;
   if (!options.cache) rmSync(dir, { recursive: true, force: true });
}
if (!options.cache) rmSync(cache, { recursive: true, force: true });
if (broken) fail(`BUILD-BROKEN on ${broken} of ${Object.keys(TARGETS).length} platforms`);

if (options.accept) {
   if (git("status", "--porcelain", "--", "crates/sigs")) fail("commit crates/sigs first, the record names its tree");
   for (const [key, build] of Object.entries(builds)) listed.desktop[system(key)] = build.version;
   listed.distros ??= {};
   for (const key of PINNED) {
      const { version, url, sha256 } = builds[key];
      listed.distros[key] = { version, url, sha256, size: sizes[key] };
   }
   writeFileSync(list, JSON.stringify(listed, null, 2) + "\n");
   const record = { locators: git("rev-parse", "HEAD:crates/sigs"), builds: Object.fromEntries(Object.entries(builds).map(([key, build]) => [key, build.version])) };
   writeFileSync(seen, JSON.stringify(record, null, 2) + "\n");
}
console.log("BUILD-OK");
