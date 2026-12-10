// Ensures every business profile exists and every per-business Tauri config
// is present. (Full profile validation runs in packages/core tests.)
import { existsSync } from "node:fs";
const types = ["cafe", "salon", "gym", "boutique", "clinic"];
const missing = types.flatMap((t) => [`profiles/${t}.json`, `apps/desktop/src-tauri/tauri.${t}.conf.json`]).filter((p) => !existsSync(new URL(`../${p}`, import.meta.url)));
if (missing.length) { console.error("Missing:", missing); process.exit(1); }
console.log("All 5 business profiles present.");
