# Security

## Reporting a vulnerability

Please do not open a public issue. Use GitHub's **private vulnerability
reporting** (Security tab → "Report a vulnerability"). Include steps to
reproduce. We aim to respond within 7 days.

## Status legend

- ✅ Implemented and tested (test name or check in brackets)
- 🟡 Partly implemented — remaining work and phase noted
- ⏳ Not yet implemented — scheduled phase noted (the feature it protects doesn't exist yet)

Tests: `crates/revisit-core/src/tests/mod.rs` (Rust core), `apps/desktop/src-tauri/src/lib.rs`
(shell), `apps/desktop/test/` and `packages/core/test/` (TypeScript),
`scripts/check-security-config.mjs` and `scripts/csp-browser-test.mjs` (CI checks).

## Section 9 checklist

### 9.1 Billing & money fraud
| # | Item | Status |
|---|---|---|
| 1 | Deleting/editing saved bills | ⏳ Phase 3 (immutable invoices, cancel + credit note) |
| 2 | Invoice number gaps/reuse | ⏳ Phase 3 |
| 3 | Backdating / clock tampering | ⏳ Phase 3 (monotonic last-seen time). Note: PIN lockouts already use a monotonic clock (A5). |
| 4 | Discount abuse | 🟡 No zero-price items unless the **owner** marks them free (enforced in Rust and by a DB `CHECK`) [`item_rules`, `manager_edits_catalog_but_cannot_make_free_items`]; no negative prices. Discount caps — Phase 3. |
| 5 | Offer abuse | ⏳ Phase 4 |
| 6 | Fake customers to farm offers | ⏳ Phase 3/4 |
| 7 | Price changes to old bills | 🟡 Every price and GST-rate change is audited with old and new values [`price_changes_are_audited_with_old_and_new`]; items can't be deleted, only deactivated (SQL trigger). Bill-line snapshots — Phase 3. |
| 8 | Rounding and tax errors | ⏳ Phase 3 (integer paise; profile prices already validated as integer paise) |
| 9 | Parked bills hiding sales | ⏳ Phase 3 |
| 10 | Cash drawer reconciliation | ⏳ Phase 3 |

### 9.2 Authentication & access control
| # | Item | Status |
|---|---|---|
| 11 | Weak or guessable PINs | ✅ Owner/manager: 6–12 digit PIN or 10–128 char passphrase; staff: 4+ digits (D33) [`staff_can_have_short_pins_but_managers_cannot`]; rejects common list, repeated, sequential (incl. wrap-around), repeated blocks, dates/years; Argon2id (64 MiB, t=3) with per-hash random salt [`pin_policy`, `weak_owner_pin_is_rejected_at_setup`, `hashes_are_salted_argon2id`] |
| 12 | Brute force on PIN | ✅ 5 free attempts, then 30 s lockout doubling to 1 h; held in DB and a monotonic in-memory clock; every failure and lockout audited; owner shown lockout count at next sign-in [`lockout_after_five_failures_and_owner_is_told`, `lockout_schedule`] |
| 13 | Forgotten owner PIN | ✅ Reset only with the 120-bit Recovery Key (Argon2id verifier); rate-limited; audited. No master password or backdoor exists anywhere in the code [`owner_pin_reset_only_with_recovery_key`, `recovery_attempts_are_rate_limited`] |
| 14 | Role checks only in UI | ✅ Every privileged method calls `Core::require(Permission)`; denials audited [`staff_session_is_denied_privileged_commands`, `manager_cannot_manage_users_or_security`, `signed_out_calls_are_rejected`] |
| 15 | Unattended counter | 🟡 Backend idle auto-lock (default 5 min, owner-configurable 1–60) ✅ [`idle_session_expires`]; sensitive actions re-ask PIN (5-minute window) ✅ [`owner_needs_fresh_pin_for_sensitive_actions…`]. **Remaining:** lock on Windows lock/sleep (WTS session notifications) — Phase 5. |
| 16 | Session confusion on user switch | ✅ Sign-in clears the previous session and elevation in the backend; UI remounts all screens on every sign-in/out [`switching_user_drops_previous_session_and_elevation`] |

### 9.3 Data at rest
| # | Item | Status |
|---|---|---|
| 17 | DB file copied | ✅ SQLCipher 4 (AES-256, HMAC per page) with a random 256-bit key; key protected with Windows DPAPI (current user + app entropy), never written in plaintext; startup refuses to run if SQLCipher isn't linked [`db_file_is_unreadable_without_key`, Windows CI: `dpapi_roundtrip_and_tamper_detection`] |
| 18 | Backups leaking data | 🟡 Backup key is derived from the Recovery Key (Argon2id) at setup and stored inside the encrypted DB [`backup_key_is_derived_from_recovery_key`]. Backup file format with AEAD — Phase 6. |
| 19 | Restoring malicious/wrong backup | ⏳ Phase 6 |
| 20 | Temp files and exports | ⏳ Phase 5 (no exports exist yet) |
| 21 | Logs leaking personal data | 🟡 No file logging exists; UI errors never include internals [`internal_errors_are_not_shown_to_ui`]; audit details reject personal-data keys [`audit_rejects_personal_data_keys`]. Rotated log files — Phase 7. |
| 22 | Uninstall | ⏳ Phase 6 (`KeyStore::delete` ready) |

### 9.4 Desktop app / webview attack surface
| # | Item | Status |
|---|---|---|
| 23 | Tauri capabilities | ✅ One capability, main window only, local only, granting exactly the 16 app commands and **no** Tauri core or plugin permissions (no fs, shell, http, opener, dialog). CI fails if the capability and the command list in `build.rs` differ, or if forbidden plugins appear [`check-security-config`] |
| 24 | Strict CSP | ✅ `default-src 'self'; script-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'…`; no unsafe-eval/inline. Proven in headless Chrome: inline script, inline handlers, eval and `javascript:` URLs are blocked while app files run; negative control verified [`test:csp`]. `freezePrototype` on. |
| 25 | XSS through stored data | ✅ React text rendering only; CI bans `dangerouslySetInnerHTML`, `innerHTML`, `eval`, `new Function`, `document.write` in UI code; hostile-name render test [`xss.test.tsx`]. Will be extended to every new text field in later phases. |
| 26 | Opening external links | ✅ (for now) Webview navigation guard allows only the bundled app origin [`navigation_guard_blocks_external_sites`]; no opener plugin; `window.open` banned in UI code. Validated `wa.me`/`tel:` opener command — Phase 4. |
| 27 | Path traversal | ✅ The UI never sends a file path. CSV import, logo and the CSV template use native Windows dialogs opened **in Rust**; Rust reads the chosen file with a hard size cap and passes only bytes to the core. No fs/dialog permissions are granted to the webview [`check-security-config`]. |
| 28 | Malicious import files | ✅ CSV/pasted rows: 1 MB / 2,000-row / 200-char-cell limits, strict known columns, typed parsing (integer paise, basis points), formula-looking cells rejected, every row validated with per-row reasons; bad rows are never imported, and imports are re-validated on save [`csv_bad_rows_are_reported_not_imported`, `bad_import_rows_are_reported_not_imported`, `import_limits_and_headers`]. Logo: type sniffed from content (PNG/JPEG only), 2 MB cap, decoder dimension/memory limits, resized and re-encoded to a fresh PNG (strips metadata and appended payloads) [`logo_is_sniffed_capped_and_reencoded`]. |
| 29 | CSV/Excel formula injection | 🟡 Text starting with `=`, `+`, `-`, `@`, tab or CR is refused in item names, categories and imports, so it never enters the DB. Export escaping — Phase 5. |
| 30 | PDF/print injection | ⏳ Phase 3 |
| 31 | DLL hijacking / installer | 🟡 Per-user NSIS install, no admin; downgrades disabled [`check-security-config`]. Code signing — Phase 6. |
| 32 | Single instance | ✅ Tauri single-instance plugin focuses the first window; plus an exclusive OS file lock in the data directory so the DB can never be opened twice [`second_instance_is_refused`] |

### 9.5 Database integrity
| # | Item | Status |
|---|---|---|
| 33 | SQL injection | ✅ (for current code) All queries parameterised; no dynamic SQL. Sort-key allow-lists arrive with list screens (Phase 3+). |
| 34 | Crash mid-save | 🟡 WAL + `synchronous=FULL`; each change and its audit entry share one transaction. Startup integrity check + restore prompt — Phase 6. |
| 35 | Audit log tampering | ✅ Append-only (SQL triggers block UPDATE/DELETE), SHA-256 hash chain with length-prefixed fields, plus a stored chain head to detect tail truncation; verified at startup (owner warned) and on demand in Settings [`audit_log_is_append_only`, `audit_tampering_is_detected`, `audit_tail_truncation_is_detected`] |
| 36 | Migrations | ✅ Versioned, each in its own transaction, checksums of applied migrations verified at every start, newer-schema DBs refused [`migrations_are_idempotent_and_refuse_newer_schema`]. Backup-before-migrate — Phase 6. |

### 9.6 Messaging
| # | Item | Status |
|---|---|---|
| 37–42 | Consent, caps, template injection, wrong number, token theft, clinic health info, webhooks | ⏳ Phase 4. Clinic profile already flags `noHealthDetails` and has no win-back offer; CI blocks unofficial WhatsApp libraries. |

### 9.6a Visit-count / loyalty
| # | Item | Status |
|---|---|---|
| 58–61 | Visit inflation, double milestones, friend abuse, visibility | ⏳ Phase 3 |

### 9.7 Privacy & legal (India)
| # | Item | Status |
|---|---|---|
| 43–47 | Consent records, minimisation, erasure, privacy notice, compliance notes | ⏳ Phases 3–6 |

### 9.7a GST
| # | Item | Status |
|---|---|---|
| 51–57 | Tax type, GSTIN, rate snapshots, filed periods, GST switching, export hashes | ⏳ Phase 5b |

### 9.8 Update & supply chain
| # | Item | Status |
|---|---|---|
| 48 | Malicious update | ⏳ Phase 6 (updater not included yet, so nothing can be pushed to installs) |
| 49 | Compromised dependency or CI | 🟡 Lockfiles committed and `--locked`/`npm ci` used; `cargo audit` + `npm audit --audit-level=high` in CI; CodeQL (JS/TS, Rust, Actions); every Action pinned to a full commit SHA; `permissions: contents: read` by default; `persist-credentials: false`; release publishing only in the `release` environment on `v*` tags; SBOM + SHA-256 checksums per release; Dependabot. **Remaining:** code signing and updater signing secrets — Phase 6. |
| 50 | Secrets committed | ✅ gitleaks in CI (full history) and as an optional pre-commit hook; `.gitignore` covers `.env`, keys, DBs, backups; `.env.example` has placeholders only |

## Additional loopholes found in review (Phases 1–2)

| ID | Loophole | Fix |
|---|---|---|
| A1 | If the build accidentally links plain SQLite, `PRAGMA key` is silently ignored and data is stored unencrypted | Startup checks `PRAGMA cipher_version` and refuses to run without SQLCipher |
| A2 | Lost key file → app silently creates a new key and empty DB, hiding the real data | Existing DB without a key is a hard error (`KeyMissing`) pointing to backup restore [`existing_db_without_key_is_not_silently_recreated`] |
| A3 | Deleting the newest audit rows leaves a valid-looking chain | `audit_head` row updated in the same transaction; verification compares it [`audit_tail_truncation_is_detected`] |
| A4 | Personal data ending up in the audit log | Audit API rejects keys like `phone`, `name`, `pin`, `token`, `message` |
| A5 | Moving the Windows clock forward to end a PIN lockout early | Lockouts are also tracked on a monotonic clock in memory |
| A6 | Brute-forcing the Recovery Key | 120-bit key + Argon2id verifier + rate limit after 3 tries |
| A7 | Timing reveals which user IDs exist | Unknown IDs spend the same Argon2 time on a dummy hash |
| A8 | Very long PIN/name strings over IPC to burn CPU in Argon2 | Hard length caps in the shell before any hashing; DB `CHECK` constraints |
| A9 | Webview navigated to a remote page that then calls commands | Navigation guard + capability is `local: true` with no remote URLs |
| A10 | Re-running first-run setup to take over an installed app | Setup is refused once an owner exists, re-checked inside the commit; nothing is saved until the Recovery Key is confirmed [`owner_setup_requires_recovery_confirmation_and_is_one_shot`] |
| A11 | Creating a second owner, or deactivating the owner | Blocked in code and by a unique partial index |
| A12 | Deleting a user to break audit attribution | Users can only be deactivated (SQL trigger blocks DELETE) |
| A13 | Editing a migration or opening the DB with an older app version | Migration checksums verified; newer schema refused |
| A14 | The development key store (plain file) shipping in a release | `compile_error!` on non-Windows release builds |
| A15 | Recovery Key still on screen while the owner "types it back", making the check meaningless | Key is hidden once the owner confirms they've saved it |
| A16 | Error messages leaking SQL, paths or internals to the UI | `AppError` serialises a safe message and code only |
| A17 | Changing business type by editing a settings file | Type is compiled into the binary and checked against the encrypted DB on every start [`business_type_mismatch_refuses_to_open`] |
| A18 | Prototype-pollution gadgets in the webview | `freezePrototype: true` |
| A19 | Dropping a file onto the window navigates the webview to it | Drag/drop default prevented; navigation guard |
| A20 | Sensitive data cached in browser storage | CI bans `localStorage`/`sessionStorage`/`indexedDB` in UI code |
| A21 | Guessing the PIN at an unattended, signed-in counter via the "confirm it's you" prompt | Re-entry failures count towards the same 5-try lockout; a lockout ends the session. (A single typo no longer signs the user out: see DECISIONS D34) [`a_pin_typo_when_reconfirming_does_not_sign_you_out`] |
| A22 | A deactivated staff member who is still signed in keeps working | Every privileged call re-checks the account is active and ends the session if not [`deactivated_user_loses_their_open_session`] |
| A23 | Re-opening the first-run wizard after setup to change business details or add items without signing in | Every wizard command refuses once setup is complete [`nothing_is_live_until_the_final_step`] |
| A24 | Editing the stored wizard draft directly (e.g. adding a ₹0 item) | The draft is re-validated when applied; owner, items and settings are created in one transaction, so a bad draft leaves nothing behind [`a_tampered_draft_fails_setup_atomically`] |
| A25 | Two active items with the same name, so staff pick the wrong one at the counter | Case-insensitive unique index on active item names [`names_stay_unique_among_active_items_and_items_are_never_deleted`] |
| A26 | Bill numbers longer than GST's 16-character limit | Prefix limited to 4 characters (`PREFIX/YY-YY/NNNNN` = 16) |
| A27 | Wrong GSTIN for the business's own state | GSTIN checksum validated; its state code must match the chosen state [`business_rules`, `every_single_char_typo_is_caught`] |
| A28 | A staff member opening the CSV file dialog to probe the disk | Role is checked before any dialog opens |

## Known limitations

- **Same-user malware.** Anything running as the shop's Windows user can ask
  DPAPI for the DB key. It could then rewrite the audit log and recompute the
  (unkeyed) hash chain consistently. Mitigation planned: include the chain head
  hash in backups and the weekly owner report (Phase 4/6) so rewrites become
  detectable against an external copy. Use a separate Windows account for
  staff where possible.
- **Unsigned installers** until Phase 6 (see README checksum instructions).
- **Lock on Windows lock/sleep** not yet wired (Phase 5); idle auto-lock works.
- `cargo audit` (2026-12-09): 0 vulnerabilities. 11 warnings, all transitive through Tauri: unmaintained crates (chrono, proc-macro-error, unic-*, zbus/zvariant) and one unsound API in `glib`, which is only used by the Linux webview backend and is not in Windows builds. Re-checked by Dependabot and CI.
- DPAPI and SQLCipher on Windows are compiled and tested in CI on
  `windows-latest`; development of this phase happened on Linux.
