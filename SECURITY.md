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
| 1 | Deleting/editing saved bills | ✅ Bills, lines and payments are immutable (SQL triggers). The only change allowed is final → cancelled, and only when a credit note for it exists. Every bill is hash-chained over its header, lines and payments; Day end and Settings → Security show a broken chain [`saved_bills_cannot_be_edited_or_deleted_and_tampering_is_detected`, `cancel_issues_a_credit_note_and_only_managers_can_do_it`] |
| 2 | Invoice number gaps/reuse | ✅ One counter per series and financial year, advanced inside the saving transaction, so a crash rolls the number back too; numbers are unique per series/FY; gaps are detected and shown on Day end; restoring an older backup keeps the counters, so numbers are never reused [`a_failed_save_leaves_no_gap_in_numbering`, `a_bill_is_numbered_totalled_and_sealed`, `restoring_an_older_backup_keeps_what_must_not_go_back_in_time`] |
| 3 | Backdating / clock tampering | ✅ The latest time ever seen is stored; if the clock is more than 5 minutes behind it, billing and cancelling stop with a plain message and the event is audited. Bill dates always come from the computer clock, never the UI. Restoring an older backup keeps the latest time seen [`billing_stops_if_the_clock_goes_back`, `restoring_an_older_backup_keeps_what_must_not_go_back_in_time`] |
| 4 | Discount abuse | ✅ No zero-price items unless the **owner** marks them free [`item_rules`, `manager_edits_catalog_but_cannot_make_free_items`]. Discount limits per role (staff 10%, manager 50% by default; owner sets them after re-entering the PIN). Above the limit an owner/manager PIN is required (lockout applies), the approver is stored on the bill and audited, and Day end counts PIN-approved discounts [`staff_discount_above_the_limit_needs_a_manager_pin`] |
| 5 | Offer abuse | ✅ Offers are single-use, bound to one customer's number, dated, and only applied by the backend after checking all three; the claim is an atomic `UPDATE … WHERE redeemed_invoice_id IS NULL`. Cancelling the bill gives the offer back. One birthday/anniversary offer per customer per year (unique index), however often the date is edited [`winback_offer_is_single_use_and_customer_bound`, `birthday_offer_only_once_a_year_even_if_the_date_is_edited`] |
| 6 | Fake customers to farm offers | ✅ One customer per mobile number (unique, Indian mobile format only); visits come only from saved bills (or gym check-ins), at most one per day, optional minimum bill; win-backs only go to customers who were regulars long enough to be overdue, at most 1 per 30 days and 2 per absence; rewards and offers used are listed per staff member at day end. |
| 7 | Price changes to old bills | ✅ Every price and GST-rate change is audited [`price_changes_are_audited_with_old_and_new`]; items can't be deleted. Each bill line stores its own name, price, HSN/SAC and GST rate, so catalog edits never change old bills. |
| 8 | Rounding and tax errors | ✅ Integer paise and basis points end to end; one documented rounding rule (half-up, per line, largest-remainder split of bill discounts, CGST = SGST ± 1 paisa); 3,000-case property test that totals always add up; DB `CHECK`s on every total [`billcalc::tests`] |
| 9 | Parked bills hiding sales | ✅ Held bills are not sales and never get a number; any still open at day end are listed on the Day end report [`held_bills_and_day_close`] |
| 10 | Cash drawer reconciliation | ✅ Day end: opening cash + cash sales − cash refunds = expected; counted amount and difference are saved once and can't be changed (SQL triggers) [`held_bills_and_day_close`] |

### 9.2 Authentication & access control
| # | Item | Status |
|---|---|---|
| 11 | Weak or guessable PINs | ✅ Owner/manager: 6–12 digit PIN or 10–128 char passphrase; staff: 4+ digits (D33) [`staff_can_have_short_pins_but_managers_cannot`]; rejects common list, repeated, sequential (incl. wrap-around), repeated blocks, dates/years; Argon2id (64 MiB, t=3) with per-hash random salt [`pin_policy`, `weak_owner_pin_is_rejected_at_setup`, `hashes_are_salted_argon2id`] |
| 12 | Brute force on PIN | ✅ 5 free attempts, then 30 s lockout doubling to 1 h; held in DB and a monotonic in-memory clock; every failure and lockout audited; owner shown lockout count at next sign-in [`lockout_after_five_failures_and_owner_is_told`, `lockout_schedule`] |
| 13 | Forgotten owner PIN | ✅ Reset only with the 120-bit Recovery Key (Argon2id verifier); rate-limited; audited. No master password or backdoor exists anywhere in the code [`owner_pin_reset_only_with_recovery_key`, `recovery_attempts_are_rate_limited`] |
| 14 | Role checks only in UI | ✅ Every privileged method calls `Core::require(Permission)`; denials audited [`staff_session_is_denied_privileged_commands`, `manager_cannot_manage_users_or_security`, `signed_out_calls_are_rejected`] |
| 15 | Unattended counter | ✅ Backend idle auto-lock (default 5 min, owner-configurable 1–60) [`idle_session_expires`]; sensitive actions re-ask the PIN (5-minute window) [`owner_needs_fresh_pin_for_sensitive_actions…`]; everyone is signed out when Windows is locked (input desktop check) or the PC wakes from sleep (missed-tick check). |
| 16 | Session confusion on user switch | ✅ Sign-in clears the previous session and elevation in the backend; UI remounts all screens on every sign-in/out [`switching_user_drops_previous_session_and_elevation`] |

### 9.3 Data at rest
| # | Item | Status |
|---|---|---|
| 17 | DB file copied | ✅ SQLCipher 4 (AES-256, HMAC per page) with a random 256-bit key; key protected with Windows DPAPI (current user + app entropy), never written in plaintext; startup refuses to run if SQLCipher isn't linked [`db_file_is_unreadable_without_key`, Windows CI: `dpapi_roundtrip_and_tamper_detection`] |
| 18 | Backups leaking data | ✅ Whole-DB backups encrypted with XChaCha20-Poly1305 under a key derived from the Recovery Key (Argon2id, per-install salt); header authenticated as AAD; plaintext only ever in memory (`sqlcipher_export` to an in-memory DB). Files contain no readable names [`restore_on_a_new_computer_with_the_recovery_key`]. |
| 19 | Restoring malicious/wrong backup | ✅ Checked before anything is replaced: magic, format version, header + body authenticated (wrong key, tampering and truncation all fail), integrity check, business type (header and data), schema not newer, setup complete. The current DB is kept as a rollback copy; on any failure the old file is put back. An older backup of the same shop can't turn back bill numbers, the clock, filed GST periods, erasures or opt-outs (carried over), and the owner must tick a box when bills made after the backup will be removed; the count is logged. Restoring needs the Recovery Key and, on a set-up shop, the owner with a fresh PIN; key attempts share the recovery lockout [`wrong_damaged_or_foreign_backups_are_refused`, `only_the_owner_with_a_fresh_pin_manages_backups_on_a_set_up_shop`, `restoring_an_older_backup_keeps_what_must_not_go_back_in_time`]. |
| 20 | Temp files and exports | ✅ Exports are built in memory and written only where the user chooses in the Save dialog; no temp files. Role and PIN are checked before the dialog opens. Every export is in the activity log [`reports_and_safe_exports`]. |
| 21 | Logs leaking personal data | ✅ Revisit writes **no log files at all** (D109), so there is nothing to leak or rotate; release builds have no console. UI errors never include internals [`internal_errors_are_not_shown_to_ui`]; the activity log refuses personal-data keys and stores counts, not content [`audit_rejects_personal_data_keys`]. |
| 22 | Uninstall | ✅ The uninstaller asks whether to delete the application data (off by default). If ticked, the encrypted DB and its DPAPI-protected key go with the data folder (crypto-erase: copies of the DB become unreadable) and an NSIS hook removes the WhatsApp token from Credential Manager. The guides remind owners to keep backups for the tax retention period. |

### 9.4 Desktop app / webview attack surface
| # | Item | Status |
|---|---|---|
| 23 | Tauri capabilities | ✅ One capability, main window only, local only, granting exactly the 16 app commands and **no** Tauri core or plugin permissions (no fs, shell, http, opener, dialog). CI fails if the capability and the command list in `build.rs` differ, or if forbidden plugins appear [`check-security-config`] |
| 24 | Strict CSP | ✅ `default-src 'self'; script-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'…`; no unsafe-eval/inline. Proven in headless Chrome: inline script, inline handlers, eval and `javascript:` URLs are blocked while app files run; negative control verified [`test:csp`]. `freezePrototype` on. |
| 25 | XSS through stored data | ✅ React text rendering only; CI bans `dangerouslySetInnerHTML`, `innerHTML`, `eval`, `new Function`, `document.write` in UI code; hostile text in every text field of every screen that shows stored data (customers list and profile, bills, stock, appointments, billing, catalog, messages, reports, GST, backups) is rendered inert [`xss.test.tsx`, `xss-screens.test.tsx` and each screen's test]. CI also bans `href=`, iframes and any image source other than the Rust-processed logo in UI code [`check-security-config`]. |
| 26 | Opening external links | ✅ Webview navigation guard allows only the bundled app origin [`navigation_guard_blocks_external_sites`]; no opener plugin; `window.open` and `href=` banned in UI code. The only link the app opens is `https://wa.me/<valid number>?text=…`, built in Rust and checked again in the shell; fuzzed [`only_wa_me_links_to_valid_numbers`, `only_whatsapp_links_to_valid_numbers_are_ever_allowed`]. |
| 27 | Path traversal | ✅ The UI never sends a file path. CSV import, logo and the CSV template use native Windows dialogs opened **in Rust**; Rust reads the chosen file with a hard size cap and passes only bytes to the core. No fs/dialog permissions are granted to the webview [`check-security-config`]. |
| 28 | Malicious import files | ✅ CSV/pasted rows: 1 MB / 2,000-row / 200-char-cell limits, strict known columns, typed parsing (integer paise, basis points), formula-looking cells rejected, every row validated with per-row reasons; bad rows are never imported, and imports are re-validated on save [`csv_bad_rows_are_reported_not_imported`, `bad_import_rows_are_reported_not_imported`, `import_limits_and_headers`]. Logo: type sniffed from content (PNG/JPEG only), 2 MB cap, decoder dimension/memory limits, resized and re-encoded to a fresh PNG (strips metadata and appended payloads) [`logo_is_sniffed_capped_and_reencoded`]. **Fuzzed** (Phase 7): random and hostile CSV text, arbitrary bytes as CSV, logos and backup files — no crash, and every accepted row passes the same checks as typed input [`tests/fuzz.rs`]. |
| 29 | CSV/Excel formula injection | ✅ Text starting with `=`, `+`, `-`, `@`, tab or CR is refused in item names, categories and imports, so it never enters the DB. Exports also escape every text cell that could start a formula (`= + - @ tab CR | %` get a leading `'`); Excel files write text as text, never formulas [`formulas_are_neutralized_in_csv`, `reports_and_safe_exports`]. |
| 30 | PDF/print injection | ✅ Receipts are rendered by React from typed data (all text escaped; no HTML strings); no PDF library is bundled — "Save as PDF" uses Windows' built-in printer. Customer phone is masked to the last 4 digits on printouts [`billing.test.tsx`] |
| 31 | DLL hijacking / installer | 🟡 Per-user NSIS install, no admin; downgrades disabled [`check-security-config`]. The current directory is removed from the DLL search order before anything loads (`SetDllDirectoryW("")`). Authenticode signing runs in the release job once a certificate is added as a secret; until then README checksum instructions. |
| 32 | Single instance | ✅ Tauri single-instance plugin focuses the first window; plus an exclusive OS file lock in the data directory so the DB can never be opened twice [`second_instance_is_refused`] |

### 9.5 Database integrity
| # | Item | Status |
|---|---|---|
| 33 | SQL injection | ✅ All values are bound parameters. The few statements built in code use fixed table/column names from the source; column names read from a backup's own schema are quoted. Lists are sorted and filtered in Rust or with fixed `ORDER BY`, so no sort key ever reaches SQL. Hostile text through every text command leaves both chains intact [`hostile_text_through_every_text_command_is_refused_cleanly`]. |
| 34 | Crash mid-save | ✅ WAL + `synchronous=FULL`; each change and its audit entry share one transaction. `PRAGMA quick_check` at every start; a damaged file gives a clear screen with "Restore from a backup" (the damaged file is moved aside, never deleted) [`damaged_database_or_lost_key_can_be_recovered_from_a_backup`]. |
| 35 | Audit log tampering | ✅ Append-only (SQL triggers block UPDATE/DELETE), SHA-256 hash chain with length-prefixed fields, plus a stored chain head to detect tail truncation; verified at startup (owner warned) and on demand in Settings. **Compare with a backup** (Settings → Security, owner + PIN + Recovery Key) checks that every unchangeable record in an older backup is still here unchanged, which catches history rewritten with recomputed hashes [`audit_log_is_append_only`, `audit_tampering_is_detected`, `audit_tail_truncation_is_detected`, `comparing_with_a_backup_finds_rewritten_history`] |
| 36 | Migrations | ✅ Versioned, each in its own transaction, checksums of applied migrations verified at every start, newer-schema DBs refused [`migrations_are_idempotent_and_refuse_newer_schema`]. An encrypted backup is written to the app folder before upgrading existing data (last 5 kept) [`a_copy_is_made_before_upgrading_and_it_opens_with_the_recovery_key`]. |

### 9.6 Messaging
| # | Item | Status |
|---|---|---|
| 37–42 | Consent, caps, template injection, wrong number, token theft, clinic health info, webhooks | ✅ **37:** consent + opt-out checked when planning, again before every send, and by SQL triggers that refuse to insert or mark sent any marketing message for a customer without consent; 1 win-back per 30 days, 2 per absence, quiet hours and a daily cap, all in Rust [`six_month_simulation`, `quiet_hours_and_daily_cap_are_enforced_in_the_backend`, `the_database_refuses_marketing_without_consent`]. **38:** named placeholders only, one-pass fill, values cleaned of new lines, links, control/bidi characters and WhatsApp formatting, length-capped [`values_cannot_inject_lines_links_formatting_or_placeholders`]. **39:** numbers are validated E.164; the queue shows name + number before opening WhatsApp; only `https://wa.me/<number>?text=…` links are ever opened (checked in the core and again in the shell; CI forbids opening links anywhere else) [`only_wa_me_links_to_valid_numbers`]. **40:** Cloud API token in Windows Credential Manager, checked with Meta before saving, shown only as last 4, never in the DB, logs or backups; HTTPS only to graph.facebook.com with certificate checks and no redirects [`cloud_api_mode`, `credential_manager_round_trip`]. **41:** clinic profile: no win-back, no offers on messages (refused by the backend), plain greeting templates only. **42:** no webhooks in v1 (would need a public server); opt-out is recorded by staff. Restoring an older backup never re-subscribes someone who opted out. |

### 9.6a Visit-count / loyalty
| # | Item | Status |
|---|---|---|
| 58–61 | Visit inflation, double milestones, friend abuse, visibility | ✅ One visit per customer per day, recomputed when a bill is cancelled; optional minimum bill for a visit. A milestone reward can be used once (partial unique index; cancelling the bill gives it back). Rewards are suggested by the app, never typed in, and listed per staff member at day end. Owner chooses whether staff see a customer's total spend [`loyalty_reward_is_offered_on_the_milestone_and_used_once`, `a_second_redemption_is_impossible_even_directly`]. The Discounts report lists every discount, reward and offer with who billed and who approved; New customers report shows who added them; staff can add at most 40 customers a day [`staff_limits_birthday_changes_and_new_customer_rate`]. |

### 9.7 Privacy & legal (India)
| # | Item | Status |
|---|---|---|
| 43–47 | Consent records, minimisation, erasure, privacy notice, compliance notes | ✅ **43:** consent is opt-in and every change is an immutable consent record (wording version, time, staff member, source), shown on the profile. **44:** only mobile and name are required. **45:** owner-only, PIN-confirmed "Erase customer" removes name, number, dates, notes and message text; bill amounts stay; logged [`erase_customer_keeps_tax_records_but_no_personal_data`]. Restoring an older backup re-applies erasures made since [`restoring_an_older_backup_keeps_what_must_not_go_back_in_time`]. Revisit never deletes bills; the tax-record retention period (default 8 years) is a setting under Backups and shown in the guides. **46:** `docs/privacy-notice.md`. **47:** `docs/compliance.md` (makes no claim of compliance). |

### 9.7a GST
| # | Item | Status |
|---|---|---|
| 51 | Wrong tax type | ✅ CGST+SGST vs IGST is worked out in the backend from the business state and place of supply (from the buyer's GSTIN, or the business state). The screen only shows it. Changing the place of supply is owner-only, needs a reason, and is logged [`place_of_supply_decides_the_tax_type_in_the_backend`] |
| 52 | Fake or mistyped customer GSTIN | ✅ Format + checksum + state code; the decoded state is shown; own GSTIN refused; bills at or above ₹50,000 (config) remind the owner to check the GSTIN on the GST portal [`place_of_supply_decides_the_tax_type_in_the_backend`] |
| 53 | Changing tax rates on old bills | ✅ Rate and HSN/SAC are copied onto each bill line, which can't be changed (Phase 3). Old bills also reprint with the GST registration they were issued under, not today's [`switching_gst_starts_a_new_series_and_old_bills_keep_theirs`] |
| 54 | Editing a filed period | ✅ Filed periods can't be changed or removed (triggers); a database trigger refuses any bill dated inside one; marking is owner-only with the PIN, only for periods that have ended, and logged; restoring an older backup keeps filed periods [`filed_periods_are_locked_and_changed_exports_are_flagged`] |
| 55 | Hiding sales by switching GST off | ✅ Status/GSTIN changes are owner-only, PIN-confirmed, logged, start today or later (never before the last bill), can't be edited, and start a new bill-number series. A change that hasn't started can be withdrawn; one that has, can't [`switching_gst_starts_a_new_series_and_old_bills_keep_theirs`] |
| 56 | Mismatched exports | ✅ Every export stores a hash of the bills it covered. If they differ later: a warning to export again (open period) or an error (filed period) [`filed_periods_are_locked_and_changed_exports_are_flagged`] |
| 57 | Tampered export files | ✅ Files are made fresh from the bills on demand; Revisit never imports its own exports. Export records can't be changed |

### 9.8 Update & supply chain
| # | Item | Status |
|---|---|---|
| 48 | Malicious update | ✅ Tauri updater with the public key compiled in; private key only in the `release` environment secret. HTTPS only, no downgrades, and `requireSignedVersion` (the signature must carry the version it was signed for — blocks replaying an old signed installer as "new"). One feed per business type, and the download URL must be for this business's installer. Offered to the owner, never forced; owner + fresh PIN; backup before installing. No updater JS permissions are granted to the webview. Disabled until the update key is set up (`docs/RELEASING.md`). |
| 49 | Compromised dependency or CI | 🟡 Lockfiles committed and `--locked`/`npm ci` used; `cargo audit` + `npm audit --audit-level=high` in CI; CodeQL (JS/TS, Rust, Actions); every Action pinned to a full commit SHA; `permissions: contents: read` by default; `persist-credentials: false`; release publishing only in the `release` environment on `v*` tags; SBOM + SHA-256 checksums per release; Dependabot. Release signing (Authenticode, updater) runs only in the `release` environment job, from secrets; no key material can enter the release folder (checked). Remaining: protecting `v*` tags and requiring a reviewer on the `release` environment are GitHub settings the owner switches on once (`docs/RELEASING.md`). |
| 50 | Secrets committed | ✅ gitleaks in CI (full history) and as an optional pre-commit hook; `.gitignore` covers `.env`, keys, DBs, backups; `.env.example` has placeholders only |

## Additional loopholes found in review (Phases 1–7)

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
| A29 | A modified UI sending its own prices, totals, tax or reward amounts | The UI sends only item ids, quantities and requested discounts; Rust recomputes everything from the catalog inside the save transaction and refuses if the total differs from what the cashier saw [`payments_must_match_and_the_total_must_be_what_the_cashier_saw`] |
| A30 | Staff approving their own big discount, or a manager approving above the manager limit | Approver must be an active owner/manager whose own limit covers the discount; their PIN goes through the normal lockout [`staff_discount_above_the_limit_needs_a_manager_pin`] |
| A31 | Using the same loyalty reward twice (two counters, or a fast double click) | Partial unique index on live redemptions; the second save fails and rolls back, number included [`a_second_redemption_is_impossible_even_directly`] |
| A32 | Marking a bill "cancelled" directly in the database to hide a sale | Trigger only allows it when a sealed credit note for that bill exists [`saved_bills_cannot_be_edited_or_deleted_and_tampering_is_detected`] |
| A33 | Inactive items, unknown staff or a deleted customer on a bill | Rejected at save; staff-served ids must be active users [`inactive_items_and_unknown_staff_are_refused`] |
| A34 | Staff browsing older bills or reports | Staff see and reprint only today's bills; reports and other dates need manager/owner [`staff_see_only_todays_bills`] |
| A35 | An unfinished bill being shown to the next person after auto-lock | Kept in memory only, per user, and given back only to the same person; never written to disk [`billing.test.tsx`] |
| A36 | Payment link injection through the business name or UPI ID | UPI ID validated at setup; every link parameter is percent-encoded; amount is integer paise from Rust [`upi_link_is_encoded_and_exact`] |
| A37 | Closing a future day, or closing a day twice to change the cash count | Refused; closings are immutable (SQL triggers) [`held_bills_and_day_close`] |
| A38 | Very long payment references, reasons or held-bill data filling the disk | Length caps in the shell, in Rust and as DB `CHECK`s (reference 40, reason 200, held bill 200 KB) |
| A39 | Planning the same message twice (app opened many times a day) | The planner is idempotent: unique indexes (one greeting per customer per day, one report per day), one open absence per customer, and win-back checks against everything sent, waiting or failed in the last 30 days [`assisted_send_flow_and_rules`] |
| A40 | A message marked "sent" without anyone opening WhatsApp | It must be opened first; sent messages can't be edited or deleted (trigger), except that erasing the customer blanks their text |
| A41 | A crash during an automatic send causing a double message | The message is claimed ("opened") before the HTTPS call; an unfinished claim older than 10 minutes becomes "failed — check WhatsApp", never retried blindly |
| A42 | Meta error text (attacker-influenced) shown in the app or stored | Only the numeric error code is kept; the message shown is Revisit's own [`meta_errors_are_classified_without_echoing_their_text`] |
| A43 | A failed "not on WhatsApp" number being retried every day | Any win-back that failed or was skipped counts towards the 30-day limit |
| A44 | Upgrading the database: the customers table rebuild breaking links from bills | Runs with SQLite's documented foreign-keys-off procedure and `PRAGMA foreign_key_check` before commit [`upgrading_from_phase_3_keeps_customers_and_their_links`] |
| A45 | Staff seeing customers' total spend in the new Customers screen | Same owner setting as the counter banner; hidden for staff by default if the owner chooses |
| A46 | Editing an item to reset its stock and hide missing goods | Catalog edits no longer touch stock; corrections need manager+, a reason, and are logged as stock movements that can't be changed [`boutique_stock_tokens_and_alterations`] |
| A47 | Selling more than is in stock, or two counters racing for the last piece | Checked and decremented inside the bill's transaction; refused with a plain message |
| A48 | Using a package session for someone else, twice, after expiry, or on another service | Session must belong to the bill's customer, cover that service, be active and in date; decremented in the same transaction; restored if the bill is cancelled [`salon_package_sessions_and_appointments`] |
| A49 | Gym check-in with an ended or paused membership; checking in many times to burn sessions | Refused with a plain message; one check-in per day per membership (unique index) [`gym_membership_checkins_freeze_renewal_and_cancel`] |
| A50 | Cancelling a membership bill but keeping the membership | Cancelling the bill cancels memberships bought on it and gives back sessions used on it |
| A51 | Health details leaking through clinic reminders | Follow-up text is fixed and contains only the business name [`clinic_follow_up_reminder_has_no_health_details`] |
| A52 | A reminder smuggling an offer to someone who didn't agree to marketing | Database CHECK: only marketing messages can carry an offer; reminders still skip opted-out and erased customers |
| A53 | Same reminder queued again every time the app opens | Unique index on (kind, item, due date) |
| A54 | Staff changing birthdays to farm birthday offers | Staff can only fill an empty birthday; changes by owner/manager are logged [`staff_limits_birthday_changes_and_new_customer_rate`] |
| A55 | Bulk export of customer phone numbers | Owner only, fresh PIN, logged (viewing too) [`reports_and_safe_exports`] |
| A56 | Very large report ranges freezing the counter | Ranges over 366 days refused |
| A57 | Appointment double-booking a staff member, or bookings in the past | Overlap check per staff member; past times and dates beyond 180 days refused; cancelling cancels its reminder |
| A58 | Offer and loyalty reward together on one bill (spec 9.1 #5) | Refused unless the owner allows stacking [`offers_and_loyalty_dont_stack_unless_allowed`] |
| A59 | Reusing an old bill-number prefix (or CN) for a new GST registration, so new and old bills mix | Refused; the prefix must never have been used, and must fit GST's 16-character limit |
| A60 | A GST bill for an item with no or a wrong HSN/SAC code | Refused at billing with a plain message. The Catalog uses the same rule (4/6/8 digits, SAC = 6) so an accepted code never blocks a bill later |
| A61 | Bills made before HSN codes were required blocking GST exports forever | The HSN summary uses the item's current code (with a warning); without one, a fixable error says which item to fix [`bills_made_before_hsn_checks_export_once_the_item_has_a_code`] |
| A62 | Manager or staff exporting the business's GST data | GST files and the accountant pack are owner-only with a fresh PIN, and logged. Managers can view the summary and checks |
| A63 | Exporting a return with known problems (gaps, broken bill chain, missing HSN, bad GSTIN, tax type not matching place of supply) | Export refused until fixed; warnings don't block |
| A64 | The accountant pack leaking if emailed | Optional AES-256 password (8–64 characters); the screen says to send the password separately |
| A65 | Customer GST details kept after an erase request | Erasing a customer clears their saved GSTIN, name and address on the profile; the copy on past bills stays (tax record) |
| A66 | A backup restored into another business type's app, or a newer-version backup into an older app | Refused before anything changes (header and data both checked) [`wrong_damaged_or_foreign_backups_are_refused`] |
| A67 | Restoring someone else's backup on a shop's computer to take it over | Needs that backup's Recovery Key and, on a set-up shop, the owner's fresh PIN; logged |
| A68 | Guessing the Recovery Key through the restore screen | Shares the recovery lockout (3 free tries, then growing waits); offline guessing is infeasible (120-bit key, Argon2id) |
| A69 | Backup folder picked from a crafted path, or backups overwriting other files | Folder comes from the OS dialog only, is canonicalised and write-tested; file names are generated by the app; pruning only touches this business's `.rvbk` files [`daily_backups_run_once_a_day_and_keep_the_last_30`] |
| A70 | A half-written backup on a full or removed USB drive mistaken for a good one | Written to a temporary file, synced, then renamed; a failure is shown ("Is the USB drive plugged in?") and the overdue reminder stays |
| A71 | A Salon install updated with another business's build | Separate feed per type, URL check before install, separate app identifiers |
| A72 | Merging customers to hide or move sales | Owner-only with a fresh PIN, logged; bills never move and still verify [`owner_merges_duplicate_customers_without_touching_bills`] |
| A73 | Lost machine key (Windows reinstalled) treated as a reason to start empty | The app refuses to create a new key over existing data; the screen offers restore, the unreadable file is moved aside, never deleted |
| A74 | Restoring an older backup to reuse bill numbers, reopen a filed GST period or reset the clock guard (backdating) | Counters, filed periods and the clock high-water mark are carried over from the data being replaced [`restoring_an_older_backup_keeps_what_must_not_go_back_in_time`] |
| A75 | Restoring an older backup to undo a customer's erasure or opt-out | Erasures (same shop) and opt-outs (by number) are re-applied before the restored file is written |
| A76 | Restoring an older backup to quietly delete recent bills | Inspect shows how many bills exist only on this computer; the owner must tick "I understand"; the count is in the activity log; the replaced data is kept as a rollback copy. The gap in numbers shows on Day end |
| A77 | Someone with the DB key rewriting old bills and recomputing every hash | Compare with a backup (A-check above). Works only with a backup kept off the computer |
| A78 | Invisible or text-direction characters making lookalike names ("Tea" and "Te​a" both active; a staff name that displays as another) | Refused in every name, note, label and reason; joiners used by Indian scripts are allowed but ignored when comparing names [`invisible_characters_cannot_make_lookalike_names`, `text::tests`] |
| A79 | Hostile input crashing the app (release builds stop on any panic) | Property-based fuzzing of every parser and text field (19 properties, 30,000 cases each checked locally, CI runs the default) [`tests/fuzz.rs`] |
| A80 | A DLL planted in the folder the app was started from | Current directory removed from the DLL search path at start-up |
| A81 | Links, frames or images built from stored data | CI bans `href=`, iframes/objects and any image source except the processed logo |
| A82 | Two shops' backups mistaken for "the same shop" (their first log entries can be identical) | Each shop's data has a random id, carried in its backups |

## Known limitations

- **Same-user malware.** Anything running as the shop's Windows user can ask
  DPAPI for the DB key. It could then rewrite the audit log and recompute the
  (unkeyed) hash chains consistently. Mitigation: Settings → Security →
  **Compare with a backup** finds any changed or removed record, as long as
  the backup was kept away from the computer (a USB drive that's unplugged
  most of the time). Changes made after the newest such backup can't be
  detected. Use a separate Windows account for staff where possible.
- **GST details of a bill** (place of supply, buyer) are in their own immutable table, not in the bill's hash. They can't be changed through the app or SQL triggers, but someone with the database key could. Same mitigation as the unkeyed chain.
- **Bill hash chain is unkeyed** (same limit as the audit log): someone with the DB key could rewrite bills and recompute every hash. Backups on another drive are the external copy (see above).
- **Opt-out by replying STOP** is not read automatically (no webhooks in v1). Staff record the opt-out in one click; the app says so in the WhatsApp settings.
- **Unsigned installers** until a code-signing certificate is bought (README checksum instructions; the release job signs automatically once it's added). Windows SmartScreen will warn on first install. **Recommended before the first public release.** Updates are still verified with their own signature either way.
- **Automatic updates** are off until the update signing key is created (`docs/RELEASING.md`).
- **Backups protect against loss, not against the Recovery Key leaking:** anyone with a backup file *and* the Recovery Key can open it. Keep the key away from the computer and the backup drive.
- **Restoring an older backup removes later bills from the app.** They are
  kept in the rollback copy, their numbers are never reused, the owner must
  confirm, and it is logged, but those bills are no longer in reports.
- **Old backups still hold an erased customer's details** until they are
  deleted (backups are encrypted and need the Recovery Key). Restoring one
  re-applies the erasure.
- **Merged customers' bills stay on the old record** (bills are immutable); they're counted for the kept customer, and the old record holds no personal data.
- **Windows-lock detection** uses the input-desktop check, polled every 2 s; switching users by other means may not be detected (idle lock still applies).
- `cargo audit` (2026-12-11): 0 vulnerabilities. 11 warnings, all transitive through Tauri: unmaintained crates (chrono, proc-macro-error, unic-*, zbus/zvariant) and one unsound API in `glib`, which is only used by the Linux webview backend and is not in Windows builds. Re-checked by Dependabot and CI.
- DPAPI and SQLCipher on Windows are compiled and tested in CI on
  `windows-latest`; development of this phase happened on Linux.

## Phase 7 review (2026-12-11)

Every item in Section 9 was re-read as an attacker: dishonest staff at the
counter, an owner trying to hide sales, someone who copies files or plants
them, a hostile customer name or CSV, and malware running as the shop's
Windows user. Method: read each protection against the code, try to get
around it with a test, fuzz every place outside text enters the app.

- **Findings rated medium or above:** A74–A78 (restore going back in time,
  lookalike names, rewritten history). All fixed and tested.
- **Lower:** A79–A82 and the clean-ups in items 21, 25, 26, 29, 33. Fixed.
- **Open, not code:** code-signing certificate (item 31). The release
  pipeline signs automatically once one is added.
- **Results:** 152 core tests + 3 shell tests, 35 UI tests, CSP proven in
  a real browser, `cargo audit` and `npm audit` clean, clippy with
  warnings as errors for all five business types.
