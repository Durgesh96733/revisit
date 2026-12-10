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

## Phase 2 — Setup wizard + Catalog (2026-12-10)

**D23. GST rates live in `crates/revisit-core/config/gst.json`.** Current slabs
(GST 2.0, from 22 Sept 2025): 0%, 0.25%, 3%, 5%, 18%, 40%. 12% and 28% were
largely removed but still apply to a few supplies, so they stay selectable as
"legacy" with a warning to check with an accountant. The file carries a version
and a "checked on" date and must be re-verified before each release (Phase 5b).

**D24. Wizard drafts are stored encrypted in the DB** (`setup_draft`), so an
owner who closes the app mid-setup doesn't lose their catalog. Nothing is live
until step 5: the draft is re-validated and applied in the same transaction
that creates the owner, then deleted.

**D25. File dialogs are opened in Rust** (`rfd`), not through Tauri's dialog
plugin. The webview gets no file or dialog permissions at all; it only receives
validated results.

**D26. Printer selection and test print move to Phase 3**, where printing is
built. Step 3 records paper width (58/80 mm) now.

**D27. Automatic WhatsApp (Cloud API) is shown but disabled until Phase 4**,
where credentials are validated with a test call and stored in Credential
Manager. Assisted send is the default.

**D28. Bill numbers are `PREFIX/YY-YY/NNNNN`**, prefix 1–4 characters, so every
number fits GST's 16-character limit with room for 99,999 bills a year.

**D29. Templates are pre-ticked.** The owner unticks what they don't offer;
this is faster than ticking most items one by one.

**D30. Editing business details after setup** (address, GST status, etc.)
comes with Settings in Phase 5; GST status changes need the new-series rules
of Phase 5b.

**D31. Variant stock is simple for now.** Stock entered for a product with
sizes applies to each size on creation; per-size stock editing and stock
movements come with the Boutique module (Phase 5).

**D32. CI job renamed** "TypeScript (typecheck, tests, CSP)". There is no
ESLint yet; TypeScript strict mode plus the security-config checker cover the
rules that matter for now.

## Security vs ease of use (2026-12-10)

Users are shop owners and counter staff, not technical people. Rule: a
security step must stop a real threat; if it mostly adds friction, simplify
it. Changes made after a review:

**D33. Staff PINs can be 4 digits.** Owners and managers keep 6+ (they approve
discounts and change settings). Obvious 4-digit PINs (1234, 0000, repeats,
years like 1990) are still refused; 5-try lockouts make guessing impractical.

**D34. A typo while re-confirming your PIN no longer signs you out.** Only a
real lockout (5 wrong tries) ends the session. The "confirm it's you" window is
5 minutes (was 2), so an owner adding several staff isn't asked repeatedly.

**D35. Wrong-PIN messages warn before a lock** ("2 more wrong tries will lock
this account for 30 seconds") instead of locking by surprise.

**D36. Unlocking is PIN + Enter.** The lock screen pre-selects the last person
who used the counter (or the only user) with the cursor in the PIN box, and
explains why it locked after inactivity.

**D37. Item names may start with "+ " or "- "** (e.g. "+ Extra shot"). Only
text spreadsheets actually run as formulas is refused (`=`, `@`, or `+`/`-`
directly followed by text). Exports will still neutralise risky cells.

**D38. Plain hints before rejection.** PIN fields say what to avoid up front
(birthdays, phone numbers, 123456) rather than only rejecting afterwards.

Kept as is, because they protect real data and cost little:
- The Recovery Key (only once, at setup; printing is one click).
- Auto-lock after 5 minutes idle (owner can change it to 1–60 minutes; unlock is now fast).
- Re-entering the PIN for staff management, security settings and exports (owner screens only, once per 5 minutes).
- GSTIN check-digit validation (catches typos that would make bills invalid).
- Windows' "unknown publisher" warning goes away once installers are signed (Phase 6); until then the download page explains the two clicks needed.

## Phase 3 — Billing

**D39. Prices include GST by default.** Most small shops quote what the
customer pays. The owner can switch to "GST added on top" (common in cafés).
Tax is worked out per line from the inclusive price, so the printed total
always equals the shelf price.

**D40. One rounding rule.** Half-up to the paisa, per line. A bill-level
discount (loyalty reward) is shared across lines by largest remainder, so
line amounts always add up to the bill. CGST and SGST are half each; any odd
paisa goes to CGST. The bill total is rounded to the nearest rupee only if
the owner leaves "round bills" on (default), shown as "Round off".

**D41. Intra-state supply only (CGST + SGST).** Small counter businesses sell
to walk-in customers in their own state. IGST, B2B invoices with the buyer's
GSTIN and place of supply arrive with the GST work in Phase 5b; the data
model already has the columns.

**D42. Credit and part payment ("pay later") are not in this phase.** A bill
is saved only when payments add up exactly to the total. Dues need their own
reminders and reports and would otherwise be a quiet way to hide sales.

**D43. Rewards are earned, not given.** A loyalty reward never needs a
manager PIN and doesn't count towards the cashier's discount limit, but it is
only available when the app offers it (the right visit, not used before), and
cancelling the bill gives it back.

**D44. Visits: one per customer per day,** from saved bills only. A second
bill the same day counts as the same visit (the counter says so). An
optional minimum bill amount stops ₹10 bills farming visits.

**D45. Number format `PREFIX/YY-YY/NNNN`** (e.g. `GLOW/26-27/0001`), one
series per financial year; credit notes use their own `CN/` series. Numbers
restart each financial year as GST allows.

**D46. No PDF library.** Bills print from the window at 58 or 80 mm. "Save as
PDF" uses the "Microsoft Print to PDF" printer that ships with Windows. Fewer
dependencies, nothing new to parse untrusted data. Silent printing to a
default printer (no dialog) is deferred: it needs a printer-selection screen
and a Windows-only printing path.

**D47. UPI QR on screen, not on the receipt.** The QR is shown at the counter
when UPI is chosen, with the amount filled in, so the customer can pay before
the bill is saved. A QR on a receipt that is already paid only invites double
payment.

**D48. Cash refunds default to how the customer paid.** When a bill is
cancelled the refund mode starts as the bill's payment mode, and can be
changed.

**D49. An unfinished bill survives auto-lock** for the same person, in memory
only (closing the app forgets it). Losing a half-made bill because the
counter was quiet for 5 minutes would push owners to switch auto-lock off.

**D50. "Top 10" badge only once there are 50 paying customers,** otherwise
everyone is "top 10" in the first week.

**D51. Customer phone masked on printouts** (last 4 digits) so a receipt left
on the counter doesn't leak the number.

## Phase 4 — Retention engine and messaging

**D52. Metrics are computed when needed, not stored.** Visit counts, usual
gap and status are worked out from the visit list each time the queue,
customer list or report opens (and on every plan). A small shop has at most a
few thousand customers, so this is instant and can never go stale.

**D53. "Regular" is measured at the customer's last visit** (≥ 3 visits in
the N days before it), so a regular who stops coming still shows on the
"about to lose" list instead of quietly dropping off it.

**D54. Status rules.** At risk: past last visit + max(usual gap, shortest
gap). Overdue (win-back time): days away ≥ max(overdue days, 1.5 × usual
gap). Lapsed: 30 days after the second win-back, or, for customers who
can't be messaged, after the same amount of time (overdue + 30 + 30 days).
A customer with one visit is "new" until overdue.

**D55. One plan, run often.** The queue is (re)planned whenever the
Messages, Customers or report screen opens. It is idempotent, so running it
ten times a day changes nothing. If the app wasn't opened on a birthday,
yesterday's greeting is still sent; older unsent messages expire after 2
days (and their offers with them) rather than arriving late.

**D56. Win-back limits count everything but cancelled messages.** A
message that failed ("not on WhatsApp") or that staff chose not to send
still blocks another win-back for 30 days.

**D57. Offers carry a short code** (e.g. `W7KQ2MD`) in the message. At the
counter the cashier doesn't need it: the customer's open offers are listed
when their number is entered. The code is for checking.

**D58. (Replaced by D69 in Phase 5.)** Offers stacked with loyalty rewards.

**D59. Assisted send is two steps:** "Send on WhatsApp" opens WhatsApp with
the text ready, then "Did you send it?". The app never assumes a message
went out. Staff can also choose "Don't send".

**D60. Automatic sending is pressed, not background.** In automatic mode a
"Send all now" button sends what's due. Nothing runs when nobody is using
the app, and there is no surprise network traffic. A background schedule
can come later if owners ask.

**D61. No webhooks in v1.** Reading "STOP" replies automatically needs a
public server, which a counter PC isn't. Staff record opt-outs in one click
(spec 9.6 item 42).

**D62. Erasure blanks sent message text too.** Sent messages are otherwise
immutable history, with one exception: erasing the customer replaces the
text and number with "(erased)".

**D63. Merge customers is deferred** to Phase 5. Phone numbers are unique, so
duplicates only come from a typo in the number (that is, two different
numbers). Merging means moving bills between customers, which needs care
with the immutable bill chain.

**D64. Customers screen is open to all roles,** because staff need to record
opt-outs and add birthdays. Editing details and giving consent use "add
customer" rights; erasing is owner-only with the PIN. Total spend follows the
owner's "show spend to staff" setting.

**D65. Clinic:** no win-back messages or offers (the backend refuses
offers for clinics). Follow-up reminders based on the follow-up date come
with the clinic module in Phase 5.

**D66. Gym check-in** is a separate screen (just the phone number) that
records a visit without a bill. Membership expiry on the weekly report
arrives with the gym module in Phase 5.

## Phase 5 — Business modules, roles, reports

**D67. Editing an item no longer changes its stock count.** Before, saving
an item wrote the stock from the form, so an edit could silently undo sales.
Now stock only changes by a sale, a cancelled bill, or "Correct count" in
Stock (with a reason, audited). New variants start at the form's count.

**D68. Salon packages are the membership item type with "covers"** (one
service, a number of sessions, a validity). Gym memberships are the same
type with no covered service. One table, one set of rules, fewer screens.
Using a session is a ₹0 line on the bill ("Haircut (from package)") so the
visit is still recorded; it can't carry a discount.

**D69. Offers and loyalty rewards don't stack by default** (spec 9.1 #5).
The owner can allow it in Bills & payments settings. Replaces D58.

**D70. Staff can add at most 40 new customers a day.** Enough for any
real counter; stops a staff member inventing numbers to farm rewards.
Owners and managers have no cap.

**D71. Birthdays:** staff can add a missing birthday but not change a saved
one (changing it is how birthday offers get farmed). Owner/manager changes
are recorded in the activity log.

**D72. Reminders (renewal, appointment, follow-up, alteration) are
transactional** — they go to every customer with a number who hasn't
opted out, not only those who agreed to offers. They carry no offer (enforced
by a database CHECK), and they use their own WhatsApp template ("utility").

**D73. Clinic follow-up reminders say only "Your follow-up visit at
{business} is due."** No doctor, treatment, or reason — the text is fixed in
code and tested.

**D74. Gym check-in enforces the membership** once a member has ever had
one: a paused, ended or used-up membership is refused with a plain message.
A member without any membership history is still just recorded (pay-per-visit
gyms keep working). One check-in per day uses one session.

**D75. Pausing a membership** is owner/manager only. Resuming adds the
paused days to the end date.

**D76. Stock below zero is refused at billing** with a message that says
how many are left and where to correct the count, instead of allowing
negative stock.

**D77. Exports:** CSV (UTF-8 with BOM so Excel shows ₹ and Hindi names) and
Excel. Every text cell that could start a formula gets a leading `'`
(`= + - @ tab CR | %`). In Excel files all text is written as text cells,
never formulas. PDF is "Print → Microsoft Print to PDF", as for bills.

**D78. The customer list export is owner-only, asks for the PIN again,
and is logged.** Viewing it on screen is also logged. All other report
exports are manager+ and logged.

**D79. Reports cover at most 366 days at a time** so a slow PC never hangs.
Credit notes appear as negative amounts so totals match the day-end report.

**D80. Staff see "My bills today"** (their own bills by payment mode) above
the bills list and nothing else from reports.

**D81. Deferred:** merging duplicate customers (needs a careful design for
bills and consent history — Phase 6); lock on Windows lock/sleep moves to
Phase 6 with the other Windows-only integration (idle auto-lock still
covers an unattended counter).

## Phase 5b — GST module

**D82. GST status lives in "registrations" with an effective date**, each
with its own bill-number prefix. Billing, receipts and returns look up the
registration in force on the bill's date (or the one a bill was issued
under). The setup details stay as entered; the registration in force is laid
over them. Bills from before this phase are matched to a registration by
their prefix.

**D83. A change of status or GSTIN starts today or later** (never before the
last bill), within 90 days, needs a prefix never used before (not CN), and
can be withdrawn only before it starts. Changing only the name or address
is not offered on its own (it would start a new series for no tax reason);
those come with the next status/GSTIN change.

**D84. Place of supply:** a business buyer's GSTIN state, otherwise the
business's own state (counter sales). Only the owner can change it, with a
reason, logged. Tax type follows in the backend.

**D85. B2B bills** may be walk-in (no phone number). The buyer's details
are kept on the customer's profile when there is one, and cleared when the
customer is erased; the copy on the bill stays as a tax record.

**D86. HSN/SAC rule:** digits only, 4/6/8 long; SAC (services, "99…") always
6; 6+ digits when the owner ticks "turnover above ₹5 crore". The Catalog uses
the same rule so a saved code never blocks a bill. Suggested codes per
business type are hints only (no rates suggested — those change); the owner
confirms with their accountant.

**D87. GST bills are refused for items without a valid code** (spec). For
bills made before this rule, the GSTR-1 HSN summary uses the item's current
Catalog code and shows a warning; without one it's an error that names the
item to fix. "Cancel and re-bill" is never suggested (the original stays in
the return).

**D88. GSTR-1 JSON format** follows the GST offline tool **version GST3.2.2**
layout, checked **2026-12-10**: `b2b`, `b2cl`, `b2cs`, `cdnr`, `cdnur`,
`nil`, `hsn` split into `hsn_b2b`/`hsn_b2c` (Table 12 phase 3, from the May
2025 return period), `doc_issue`. GSTN publishes no official JSON schema; the
bundled `config/gstr1.schema.json` follows the offline tool format and a
community reverse-engineered specification, and every export is tested
against it. **Re-check against the current offline tool before each
release.** Thresholds are in `config/gst.json`: B2CL limit ₹1,00,000
(Notification 12/2024-CT, from 1 Aug 2024), HSN digits 4/6, e-invoicing above
₹5 crore AATO; rates from GST 2.0 (22 Sep 2025).

**D89. Return classification:** buyer GSTIN → B2B; else inter-state and the
bill total above the B2CL limit → B2CL; else B2CS. Credit notes follow their
original bill: B2B → CDNR, B2CL → CDNUR (B2CL), B2CS → netted into B2CS.
0% lines go to Table 8: SAC codes as exempt, goods as nil-rated (no non-GST
supplies). Cancellation is always by credit note, so Table 13 shows 0
cancelled. HSN units: services NA/qty 0; goods NOS (counted items only in
v1). Cess is always 0.

**D90. Money in returns:** integer paise throughout; turned into a decimal
number only when written into JSON/Excel. A test checks that every section
added up equals the sales register to the paisa, and that the HSN summary
matches.

**D91. Who can do what:** managers can view the GST summary and checks;
saving GST files, the accountant pack, marking a period filed and changing
tax settings are owner-only with a fresh PIN. Exports are refused while
there are errors (warnings don't block).

**D92. Filed periods** can be marked only after they end and never undone.
A database trigger refuses bills dated inside one. Refunds always get
today's date, so they land in the current period.

**D93. Export integrity:** each export stores a hash of the period's bills
(ids + chain hashes). A later mismatch is a warning ("export again") while
the period is open — e.g. it was exported before month end — and an error if
the period is filed.

**D94. Accountant pack password** uses AES-256 ZIP (opens in 7-Zip/WinRAR,
not Windows' built-in ZIP — the screen says so). Optional, 8–64 characters.

**D95. E-invoicing (IRN/QR)** isn't supported in v1; Settings → Tax says when
it applies. Buyer/seller/line data are stored structured so it can be added.

**D96. GST menu** shows while the business is GST-registered today. Returns
for earlier registered periods after de-registering will be reachable from
Reports in Phase 6.

## Phase 6 — Backups, restore, updates, signing, docs

**D97. Backup format:** magic `RVSTBKP1`, a JSON header (business type,
schema version, app version, salt, nonce, reason) and the whole database
encrypted with XChaCha20-Poly1305; the header is authenticated as AAD. The
key is Argon2id(Recovery Key, per-install salt) — derived at setup and kept
inside the encrypted DB, so daily backups need no typing. The plaintext copy
is made with `sqlcipher_export` into an in-memory database and never touches
disk. No compression (simpler; a typical shop DB is a few MB).

**D98. Where backups go:** a folder the owner chooses (USB drive or a synced
cloud folder) — daily, once, at start-up or within the hour, keeping the
last 30 of this business type. Before upgrading existing data and before an
update, an extra copy goes to the app's own folder (last 5) — useful for a
failed upgrade, not a disaster (same disk). The reminder shows when there's
no folder or the last good backup is older than 3 days.

**D99. Restore** re-encrypts the backup with this computer's own key into a
new file, swaps it in, and keeps the old file as `…before-restore-<time>`.
Allowed before setup (new computer) without a PIN, otherwise owner + fresh
PIN; always needs the Recovery Key. Everyone is signed out after.

**D100. Damaged file or lost machine key:** the start screen explains it
and offers "Restore from a backup". The unreadable file is renamed
(`…unreadable-<time>`), never deleted, and a fresh one is created to
restore into. Revisit never silently starts empty over existing data.

**D101. Updates:** Tauri updater, one feed per business type
(`latest-<type>.json` in the GitHub release), `requireSignedVersion`, no
downgrades. The app calls the updater only from Rust commands (no JS
permissions). Owner/manager can check; only the owner with a fresh PIN can
install, after an automatic backup. Updates are disabled while
`updater-key.pub` is empty, and the release fails if the key is set but the
signing secret is missing. The updater is built without its ZIP/tar
support (we ship plain NSIS installers), which also removes a vulnerable
`zip` version from the dependency tree; TLS is Windows' own (SChannel).

**D102. Code signing:** optional Authenticode signing (`osslsigncode`, PFX
from a `release` environment secret) of the final installers in the publish
job. Until a certificate exists, installers are unsigned and the README
explains checksum verification (spec 8 allows this for v1).

**D103. Lock on Windows lock / sleep:** a background check every 2 s —
`OpenInputDesktop` fails while Windows is locked; a gap of over a minute
between checks means the PC slept. Either signs everyone out (audited).
Chosen over window-message hooks to avoid subclassing the webview window.

**D104. Uninstall:** Tauri's "Delete the application data" checkbox (off by
default) removes the DB and its key; our NSIS hook also removes the WhatsApp
token from Credential Manager. Leaving it unticked keeps everything for a
reinstall.

**D105. Merging customers** (spec 5.2, owner + fresh PIN): visits, open
offers, memberships and appointments move to the kept record; bills can't
move (immutable, hash-chained), so they stay on the old record, which points
to the kept one and counts towards its spend; the old mobile number still
finds the kept customer. Birthday, anniversary and GST details fill gaps in
the kept record. Marketing consent is **not** copied — the kept record's own
consent stands. Queued messages to the old record are cancelled. The old
record keeps no personal data. Duplicates are suggested by same name
(ignoring case/spaces); nothing is merged automatically.

**D106. Tax-record retention** (default 8 years, 6–20): Revisit never deletes
bills, so the setting is a reminder used in Settings, the guides and at
uninstall; owners confirm the period with their accountant.

**D107. User guides** are Markdown in `docs/guide/` (one per business, same
structure, that business's words and features), with screenshots from the
Salon edition.

**D108. GST menu after de-registering:** shown while any registration has
ever been regular or composition (resolves D96).

## Phase 7 — Security review

**D109. No log files.** Revisit writes no diagnostic log files: nothing
personal can leak through them and there is nothing to rotate. Errors shown
to users are plain messages; the activity log (counts, never content) is the
record of what happened. If support ever needs diagnostics, add an opt-in,
size-capped log with the same "no personal data" rule.

**D110. Restore keeps what must not go back in time.** When an older backup
of the same shop replaces newer data: bill counters keep the highest number
used, the clock guard keeps the latest time, filed GST periods stay filed,
erasures are re-applied, and opt-outs (matched by mobile number, for any
backup) are kept. Bills made after the backup can't be merged in (they are
hash-chained to history the backup doesn't have), so they are removed from
the app, kept in the rollback copy, counted in the activity log, and the
owner must tick "I understand" first. Safer than refusing old backups, which
would leave a shop stuck after a bad day.

**D111. "Same shop"** means the same random shop id (stored at first start
and carried in backups). Backups made before the id existed fall back to the
first activity-log record.

**D112. Compare with a backup** checks only records that can never change
(activity log, bills except their status, lines, payments, GST details,
consent records, day closings, stock history, GST filings and exports).
Customers, messages and settings legitimately change, so they are not
compared. It needs the owner, a fresh PIN and the backup's Recovery Key, and
changes nothing except one activity-log entry.

**D113. Hidden characters.** Control and invisible format characters
(zero-width spaces, direction overrides, BOMs, tag characters) are refused in
names, notes, labels and reasons. Zero-width joiners and non-joiners are
allowed because Hindi, Malayalam and other Indian scripts use them; they and
emoji variation selectors are ignored when checking whether two names are the
same. Existing data is not rewritten.

**D114. Fuzzing** uses property tests (proptest) inside the normal test
suite rather than a separate fuzzing harness, so it runs in CI on every pull
request with no nightly toolchain. Longer runs: `PROPTEST_CASES=30000`.

**D115. DLL search order.** `SetDllDirectoryW("")` at start-up only removes
the current directory. Stricter `SetDefaultDllDirectories` was not used
because WebView2 loading couldn't be tested on a real Windows desktop here.

