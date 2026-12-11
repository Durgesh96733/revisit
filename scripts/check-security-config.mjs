// Static checks for config-level security rules (SECURITY.md 9.4 #23/#24/#31,
// 9.8 #49). Runs in CI on every PR. Exits non-zero on any violation.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// fileURLToPath, not .pathname: on Windows .pathname is "/D:/..." and breaks paths.
const root = fileURLToPath(new URL("..", import.meta.url));
const read = (p) => readFileSync(join(root, p), "utf8");
const errors = [];
const fail = (m) => errors.push(m);

// --- Tauri config
const conf = JSON.parse(read("apps/desktop/src-tauri/tauri.conf.json"));
const sec = conf.app.security;
for (const [name, csp] of [["csp", sec.csp], ["devCsp", sec.devCsp]]) {
  if (typeof csp !== "object") { fail(`${name} must be an object`); continue; }
  if (csp["default-src"] !== "'self'") fail(`${name}: default-src must be 'self'`);
  if (csp["script-src"] !== "'self'") fail(`${name}: script-src must be exactly 'self'`);
  if (csp["object-src"] !== "'none'") fail(`${name}: object-src must be 'none'`);
  for (const [dir, val] of Object.entries(csp)) {
    if (/unsafe-eval|wasm-unsafe-eval/.test(val)) fail(`${name}: ${dir} allows eval`);
    if (/https?:\/\/(?!ipc\.localhost)/.test(val) && !(name === "devCsp" && dir === "connect-src")) fail(`${name}: ${dir} allows a remote origin`);
    if (/(^|\s)\*(\s|$)|(^|\s)https?:(\s|$)/.test(val)) fail(`${name}: ${dir} uses a wildcard`);
  }
  if (name === "csp" && /unsafe-inline/.test(JSON.stringify(csp))) fail("csp: 'unsafe-inline' is not allowed in production");
}
if (conf.app.withGlobalTauri !== false) fail("withGlobalTauri must be false");
if (sec.freezePrototype !== true) fail("freezePrototype must be true");
if (sec.dangerousDisableAssetCspModification) fail("dangerousDisableAssetCspModification must be off");
if (JSON.stringify(conf).includes("dangerousRemoteDomainIpcAccess")) fail("remote IPC access is forbidden");
if (JSON.stringify(sec.capabilities) !== '["main"]') fail('only the "main" capability may be enabled');
if (conf.bundle.windows?.nsis?.installMode !== "currentUser") fail("NSIS must install per-user (no admin)");
if (conf.bundle.windows?.allowDowngrades !== false) fail("downgrades must be disabled");

// --- Capability: exactly the commands registered in build.rs, nothing else
const cap = JSON.parse(read("apps/desktop/src-tauri/capabilities/main.json"));
const buildRs = read("apps/desktop/src-tauri/build.rs");
const commands = [...buildRs.match(/const COMMANDS[^;]+;/s)[0].matchAll(/"([a-z_]+)"/g)].map((m) => `allow-${m[1].replaceAll("_", "-")}`);
const perms = cap.permissions.map((p) => (typeof p === "string" ? p : p.identifier));
for (const p of perms) if (!commands.includes(p)) fail(`capability grants ${p}, which is not an app command (no core:/plugin permissions allowed)`);
for (const c of commands) if (!perms.includes(c)) fail(`command ${c} is registered but not granted (remove it from build.rs or grant it)`);
if (JSON.stringify(cap.windows) !== '["main"]') fail("capability must apply only to the main window");
if (cap.remote) fail("capability must not allow remote URLs");

// --- Forbidden plugins / crates
const cargo = read("apps/desktop/src-tauri/Cargo.toml");
for (const bad of ["tauri-plugin-shell", "tauri-plugin-fs", "tauri-plugin-http", "tauri-plugin-opener", "tauri-plugin-process", "whatsapp", "baileys"]) {
  if (cargo.includes(bad)) fail(`forbidden dependency: ${bad}`);
}
const pkgs = read("package-lock.json");
for (const bad of ["whatsapp-web.js", "@whiskeysockets/baileys", "puppeteer", "selenium-webdriver", "@tauri-apps/plugin-shell"]) {
  if (pkgs.includes(`"node_modules/${bad}"`)) fail(`forbidden npm package: ${bad}`);
}

// --- Outbound links and network: only through the audited choke points
const shellDir = "apps/desktop/src-tauri/src";
for (const f of readdirSync(join(root, shellDir))) {
  const src = read(`${shellDir}/${f}`);
  if (f !== "cloud.rs" && /\bopen::|ureq::/.test(src)) fail(`${f}: opening links / HTTP is only allowed in cloud.rs`);
}
const cloudSrc = read(`${shellDir}/cloud.rs`);
if (!cloudSrc.includes("is_allowed_link(url)")) fail("cloud.rs must check is_allowed_link before opening a link");
if (!cloudSrc.includes(".https_only(true)") || !cloudSrc.includes("GRAPH_HOST")) fail("cloud.rs: HTTPS-only to the fixed Graph host");
for (const f of readdirSync(join(root, "crates/revisit-core/src"))) {
  if (!f.endsWith(".rs")) continue;
  const src = read(`crates/revisit-core/src/${f}`);
  if (/ureq|reqwest|std::net::/.test(src)) fail(`core/${f}: the core must not do network I/O`);
}

// --- Per-business configs
for (const t of ["cafe", "salon", "gym", "boutique", "clinic"]) {
  const c = JSON.parse(read(`apps/desktop/src-tauri/tauri.${t}.conf.json`));
  if (c.identifier !== `in.revisit.${t}`) fail(`tauri.${t}.conf.json: identifier must be in.revisit.${t}`);
  if (c.app?.security || c.bundle) fail(`tauri.${t}.conf.json must not override security or bundle settings`);
}

// --- UI source: no raw HTML / eval
function walk(dir) {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
}
for (const f of walk(join(root, "apps/desktop/src")).filter((f) => /\.(tsx?|jsx?)$/.test(f))) {
  const src = readFileSync(f, "utf8");
  for (const [re, what] of [
    [/dangerouslySetInnerHTML/, "dangerouslySetInnerHTML"],
    [/\beval\s*\(/, "eval()"],
    [/new\s+Function\s*\(/, "new Function()"],
    [/\.innerHTML\s*=/, "innerHTML assignment"],
    [/\.outerHTML\s*=/, "outerHTML assignment"],
    [/insertAdjacentHTML/, "insertAdjacentHTML"],
    [/document\.write/, "document.write"],
    [/window\.open\s*\(/, "window.open (use a validated Rust command)"],
    [/localStorage|sessionStorage|indexedDB/, "browser storage (all data lives in the encrypted DB)"],
    [/\bhref\s*=/, "links (external links go through a validated Rust command)"],
    [/\bsrcDoc\b|<iframe|<object|<embed/, "embedded documents"],
  ]) {
    if (re.test(src)) fail(`${f.replace(root, "")}: uses ${what}`);
  }
  // Images only from the logo, which Rust re-encodes and returns as a data: URL.
  for (const m of src.matchAll(/\bsrc=\{([^}]*)\}/g)) {
    if (!/^\s*(r\.)?logo\s*$/.test(m[1])) fail(`${f.replace(root, "")}: image source ${m[1].trim()} (only the processed logo may be shown)`);
  }
}

if (errors.length) {
  console.error("Security config check FAILED:\n- " + errors.join("\n- "));
  process.exit(1);
}
console.log("Security config check passed.");
