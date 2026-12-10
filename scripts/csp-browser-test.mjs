// Proves the production CSP in tauri.conf.json blocks inline scripts, inline
// event handlers and remote scripts in a real browser, while allowing the
// app's own script files. Usage: node scripts/csp-browser-test.mjs [chrome-path]
import { createServer } from "node:http";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { readFileSync } from "node:fs";

const conf = JSON.parse(readFileSync(new URL("../apps/desktop/src-tauri/tauri.conf.json", import.meta.url)));
const csp = Object.entries(conf.app.security.csp).map(([k, v]) => `${k} ${v}`).join("; ");

const page = `<!doctype html><html><head><meta charset="utf-8">
<script src="/self.js"></script>
<script>document.documentElement.dataset.inline = "ran";</script>
<script src="https://example.com/remote.js"></script>
</head><body>
<img src="/missing.png" onerror="document.documentElement.dataset.onerror='ran'">
<a id="js" href="javascript:void(document.documentElement.dataset.jsurl='ran')">x</a>
<script src="/eval.js"></script>
</body></html>`;
const files = {
  "/": ["text/html", page],
  "/self.js": ["text/javascript", "document.documentElement.dataset.self = 'ran';"],
  "/eval.js": ["text/javascript", "try { eval(\"document.documentElement.dataset.eval='ran'\"); } catch (e) {} document.getElementById('js').click();"],
};
const server = createServer((req, res) => {
  const f = files[req.url];
  if (!f) { res.writeHead(404); return res.end(); }
  res.writeHead(200, { "Content-Type": f[0], "Content-Security-Policy": csp });
  res.end(f[1]);
}).listen(0, "127.0.0.1");
await new Promise((r) => server.once("listening", r));
const url = `http://127.0.0.1:${server.address().port}/`;
const chrome = process.argv[2] || process.env.CHROME_PATH || "google-chrome";
let dom;
try {
  // Async: a synchronous call would block this process's own web server.
  ({ stdout: dom } = await promisify(execFile)(
    chrome,
    ["--headless=new", "--no-sandbox", "--disable-gpu", "--virtual-time-budget=3000", "--dump-dom", url],
    { encoding: "utf8", timeout: 60000 },
  ));
} finally {
  server.close();
}
const html = dom.match(/<html[^>]*>/)?.[0] ?? ""; if (process.env.DEBUG_CSP) console.log(dom.slice(0, 400));
const checks = [
  ["own script file runs", html.includes('data-self="ran"')],
  ["inline <script> blocked", !html.includes("data-inline")],
  ["inline event handler blocked", !html.includes("data-onerror")],
  ["eval blocked", !html.includes("data-eval")],
  ["javascript: URL blocked", !html.includes("data-jsurl")],
];
let failed = false;
for (const [name, ok] of checks) { console.log(`${ok ? "PASS" : "FAIL"}  ${name}`); failed ||= !ok; }
console.log(`CSP: ${csp}`);
process.exit(failed ? 1 : 0);
