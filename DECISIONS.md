# Decisions

Where the spec was ambiguous, the safer option was chosen and recorded here.

## Phase 1 — Foundation (2026-12-09)

**D1. Backend core in its own crate (`crates/revisit-core`).** Not in the spec's
layout. All security rules live there with no UI dependency, so they are
unit-tested on any OS and Tauri commands stay thin wrappers. Added `/crates`
and `/scripts` to the repo layout.

**D2. DPAPI-protected key file rather than Credential Manager.** The spec allows
either. `CryptProtectData` (current-user scope, `CRYPTPROTECT_UI_FORBIDDEN`,
app-specific entropy) with the blob stored next to the DB avoids Credential
Manager's roaming/size quirks. The plaintext key never touches disk.

**D3. Raw 256-bit SQLCipher key.** The key is random, so SQLCipher's passphrase
KDF adds nothing; the raw-key form is used.

**D4. Backup key derived once at setup.** Backups must run automatically without
asking for the Recovery Key, so at setup `backup_key = Argon2id(recovery_key,
random salt)` is computed and stored inside the encrypted DB. A restore on a new
PC re-derives it from the Recovery Key and the salt (the salt will be stored in
the backup header, Phase 6). The machine-bound DPAPI key is never used for backups.

**D5. Recovery Key format.** 24 Crockford base32 symbols (no I/L/O/U) = 120
bits, shown as six groups of four. Input accepts lower case, spaces and
look-alike letters. The owner must type back one random group, and the key is
hidden from the screen at that point (otherwise the check is meaningless).

**D6. PIN policy.** 6–12 digits, or a 10–128 character passphrase. Rejected:
a common-PIN list, all-same digits, ascending/descending runs (with
wrap-around), repeated blocks (121212, 12341234), and anything that parses as a
date or year pair (DDMMYY, MMDDYY, YYMMDD, DDMMYYYY, YYYYMMDD, YYYYYYYY). This
rejects ~4% of random 6-digit PINs, which is acceptable.

**D7. Argon2id cost.** 64 MiB, 3 passes, 1 lane (~0.3–0.7 s on a low-end PC).
Tests use a cheap profile; verification always reads parameters from the hash,
so costs can be raised later without breaking stored PINs. `argon2`/`blake2`
are optimised even in debug builds so development stays usable.

**D8. Lockout schedule.** 5 free attempts, then 30 s doubling up to 1 hour.
Recovery Key attempts: 3 free, then the same schedule. Failed attempts reset on
success.

**D9. Re-authentication.** Sensitive actions (users, security, exports, erase,
tax, backups) require the PIN again within the last 2 minutes. A failed
re-entry signs the user out — the safe outcome at an unattended counter.

**D10. Owner setup before the wizard exists.** Phase 1 ships "Secure it"
(wizard step 5) on its own. Phase 2 puts steps 1–4 before it. The pending owner
(name, PIN hash, Recovery Key) is kept only in memory for up to 30 minutes and
nothing is written until the Recovery Key is confirmed.

**D11. One UI build for all five businesses.** The business profile JSON is
compiled into the Rust binary (selected by `REVISIT_BUSINESS_TYPE`) and served
to the UI through a command. This keeps one frontend bundle and makes the
business type tamper-proof.

**D12. Per-business app identity.** Each installer has its own identifier
(`in.revisit.<type>`), so data directories never collide. The installer file
uses an ASCII product name ("Revisit Cafe"); the UI shows "Revisit Café".

**D13. Non-Windows development.** A plain-file key store exists only in debug
builds on macOS/Linux so developers can run the UI. Release builds on
non-Windows fail to compile.

**D14. Versions in use.** Tauri 2.11, React 19, Vite 8, Tailwind CSS 4,
TypeScript 7, Vitest 5, rusqlite 0.43 with bundled SQLCipher and vendored
OpenSSL (so Windows builds don't depend on a system OpenSSL).

**D15. WebView2.** The spec says "bundle WebView2 bootstrapper"; the NSIS
installer uses the silent download-bootstrapper mode (smallest installer).
Switch to `embedBootstrapper` if offline installation turns out to matter.

**D16. User names on the lock screen.** Quick user switching shows active
users' names and roles before sign-in (normal for POS). No other data is
visible before sign-in.

**D17. Idle timing is decided in Rust.** The UI sends a throttled activity
heartbeat (at most every 30 s) and polls status; the backend alone decides
when a session has expired.

**D18. GST rates in profiles are defaults only.** Café 5%, salon 18%, gym 18%,
boutique 5%, clinic 0% (exempt). They must be verified against current GST
notifications in Phase 5b (apparel rates depend on price; café rate depends on
the type of establishment). HSN/SAC codes are added in Phase 5b.

**D19. Release pipeline split.** The build job (matrix of five, on Windows) has
no secrets. Publishing runs in a separate job bound to the `release`
environment with `contents: write`. Code signing and updater signing will run
only in that environment (Phase 6).

**D20. Licence.** `LICENSE` is "all rights reserved" until the owner chooses a
licence. Changing to an open-source licence later is easy; the reverse isn't.

**D21. Line endings.** `.gitattributes` forces LF for all text files, and
migration checksums ignore CR, so a Windows checkout can never produce a build
that rejects existing data with "migration checksum mismatch".

**D22. Icons generated from SVG.** Only `icons/icon.svg` is committed; PNG/ICO
files are generated with `npm run icons` locally and in CI.
