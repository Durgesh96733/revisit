// Writes one update feed per business type (latest-<type>.json) for the
// signed installers in a release folder. Run in the release job after
// `tauri signer sign`. Usage: node scripts/updater-manifest.mjs <tag> <dir>
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { join } from "node:path";

const [tag, dir] = process.argv.slice(2);
if (!/^v\d+\.\d+\.\d+$/.test(tag ?? "") || !dir) {
  console.error("usage: updater-manifest.mjs vX.Y.Z <dir>");
  process.exit(1);
}
const version = tag.slice(1);
const repo = "Durgesh96733/revisit";
const types = ["cafe", "salon", "gym", "boutique", "clinic"];
for (const type of types) {
  const title = type[0].toUpperCase() + type.slice(1);
  const exe = `Revisit-${title}-Setup-${version}.exe`;
  const sigPath = join(dir, `${exe}.sig`);
  if (!existsSync(sigPath)) {
    console.error(`missing signature: ${sigPath}`);
    process.exit(1);
  }
  const signature = readFileSync(sigPath, "utf8").trim();
  const decoded = Buffer.from(signature, "base64").toString("utf8");
  if (!decoded.includes(`version:${version}`)) {
    console.error(`${exe}: signature is not bound to version ${version}`);
    process.exit(1);
  }
  const feed = {
    version,
    notes: `Revisit ${version}. See https://github.com/${repo}/releases/tag/${tag}`,
    pub_date: new Date().toISOString(),
    platforms: {
      "windows-x86_64": {
        signature,
        url: `https://github.com/${repo}/releases/download/${tag}/${exe}`,
      },
    },
  };
  writeFileSync(join(dir, `latest-${type}.json`), JSON.stringify(feed, null, 2) + "\n");
  console.log(`latest-${type}.json -> ${exe}`);
}
