import en from "./en.json";

export type Key = keyof typeof en;
const dict: Record<string, string> = en;

/** Look up a UI string and fill `{placeholders}`. Values are inserted as plain
 * text and rendered by React, which escapes them. */
export function t(key: Key, vars: Record<string, string | number> = {}): string {
  const s = dict[key] ?? key;
  return s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m));
}
