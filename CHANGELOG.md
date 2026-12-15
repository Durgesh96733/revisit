# Changelog

## [Unreleased]

### Setup
- The WhatsApp step now says where automatic sending is switched on (Settings → WhatsApp) instead of "available in a later update".

## [0.1.0] — 2026-12-11 (first pilot release)

The first release of Revisit for Café, Salon, Gym, Boutique and Clinic:
billing with GST invoices, customer retention with WhatsApp, business
modules, reports, GST returns support, encrypted backups and signed updates.
Everything in the phase notes below is included.

**Before you use it:**
- The installers aren't code-signed yet, so Windows shows a warning the first
  time. The download page shows how to get past it.
- The GSTR-1 file is made in the GST offline tool's 3.2.2 format. The GST
  portal may list a newer tool; ask your accountant to check the file
  imports cleanly, or use the Excel sheets in the accountant pack.
- Keep your Recovery Key safe and choose a backup folder on day one.

### Download page
- Step-by-step install guide with pictures of each Windows warning (keep the download, More info, Run anyway), plus what to do if antivirus removes the file.

### Phase 7 — Security review
- Restoring an older backup no longer turns back time: bill numbers already used, filed GST periods, the clock check, erased customers and opt-outs are all kept. Before restoring, you're told how many newer bills will be removed and must confirm.
- Settings → Security → **Compare with a backup**: checks that no saved bill or activity-log entry has been changed or removed since that backup.
- Names, notes and labels can no longer contain invisible characters (used to make two items or people look identical). Hindi and other Indian scripts are unaffected.
- Every place that takes outside text or files is now fuzz-tested; more screens are tested against hostile names.
- Small hardening: DLL search order, CI bans links and frames in the interface, a random id per shop's data.
- Final SECURITY.md, with known limitations and what to do before the first public release.

### Phase 6 — Backups, restore, updates, signing, docs
- Encrypted backups (Recovery Key protected): daily to a folder you choose (USB or OneDrive), last 30 kept, "Back up now", and a reminder when there's no backup for 3 days.
- Restore on a new computer from the first screen, or from Settings; shows what's in the backup before replacing anything and keeps the old data as a rollback copy.
- A damaged data file or a lost computer key now leads to "Restore from a backup" instead of a dead end; nothing is deleted.
- An automatic backup before upgrading data and before installing an update.
- Signed updates, offered to the owner (never forced), one update feed per business type.
- Signs everyone out when Windows is locked or the computer sleeps.
- Uninstall asks whether to delete data; if yes, the WhatsApp token is removed too.
- Owner can find and merge duplicate customers; bills stay untouched and still count.
- Tax-record retention setting (default 8 years).
- GST menu stays available after de-registering (for the last returns).
- User guide for each business, release guide for the maintainer, README updates; optional code signing in the release pipeline.

### Phase 5b — GST
- Settings → Tax: change GST status or GSTIN from a date (owner, PIN). A new bill-number prefix starts then; old bills keep theirs and reprint exactly as issued. A change that hasn't started can be cancelled.
- GST tax invoice with every required field: GSTINs, state, place of supply, HSN/SAC per line, CGST+SGST or IGST, totals by rate, amount in words, reverse-charge line, authorised signatory.
- "GST bill for a business" at the counter: customer GSTIN (checked, state shown), name and address; kept on their profile for next time. IGST or CGST+SGST is decided automatically. Owner can change the place of supply with a reason.
- HSN/SAC codes required for GST bills; the Catalog lists items that need one and suggests common codes for your business type.
- GST screen (owner/manager): checks for a month or quarter, GSTR-1 file for the portal (JSON) and in Excel, GSTR-3B helper, sales and credit-note registers, and an accountant pack (ZIP, optional password). Owner-only exports.
- Mark a period as filed: no bill can be dated in it afterwards. Exports remember what they covered and warn if bills changed.
- Composition: Bill of Supply with the required statement; turnover per period for CMP-08.
- **After updating:** if you're GST-registered, add HSN/SAC codes to your items (Catalog shows which) before the next bill.

### Phase 5 — Business modules, roles, reports
- Gym: memberships with start/end dates, renewals that start after the current one ends, pause/resume (manager+), check-in refuses ended or paused memberships, renewal reminders 7 days before and on the last day, "ending this week" list.
- Salon: appointment book (day view, by staff, no double-booking, reminder the day before); prepaid packages — tick "use package" on the bill and a session is used.
- Café: table/token number on the bill, "repeat last order" for a regular.
- Boutique: stock count per item and size, low-stock warning level, sales and cancelled bills move stock, "Correct count" with a reason, stock movements report; "alteration ready" date with a pickup message.
- Clinic: next follow-up date on the bill and a plain reminder on that day (no health details).
- Reports for owner/manager: dashboard tiles (today's sales, new vs returning, bills without customer details, regulars and at-risk, win-back results, money won back), plus sales by day/item/staff/user, payment modes, discounts and rewards, GST by rate, HSN/SAC summary, new customers, stock movements. Save as Excel or CSV, or print.
- Exports are safe to open in Excel (formula cells are neutralised); the customer list is owner-only with PIN and logged.
- Staff: see "My bills today"; can add at most 40 new customers a day; can't change a saved birthday.
- Offers and loyalty rewards no longer combine on one bill unless the owner allows it.
- Fix: editing an item in Catalog no longer resets its stock.

### Phase 4 — Retention engine + messaging
- Customer status from their own visit pattern: new, active, at risk, overdue, lapsed; settings per business.
- Messages to send today: win-back nudges with a single-use offer, birthday and anniversary wishes (Feb 29 handled), the weekly summary to the owner.
- Assisted send (free): opens WhatsApp with the message ready, then asks whether it was sent.
- Automatic send through the WhatsApp Business Platform (Cloud API) with approved templates; token kept in Windows Credential Manager; retries, back-off and clear errors; monthly count.
- Anti-spam rules in the core and the database: consent only, opt-out, 1 win-back per 30 days, 2 per absence, quiet hours, daily cap.
- Offers apply at the counter automatically for that customer only; used once; given back if the bill is cancelled.
- "Customers you're about to lose": at-risk regulars by value, win-backs sent, who came back, revenue recovered, birthdays this week, one-tap WhatsApp chat.
- Customers screen: filters, search, profile with visits, offers, messages and consent record; edit details; one-click opt-out; owner-only erase.
- Gym: check in members by phone number.
- Docs: WhatsApp template guide, compliance notes, printable privacy notice.

### Phase 3 — Billing
- Billing screen opens after sign-in: tap or type to add items, sizes, quantity buttons, per-line discount, "served by" for salons.
- Customer by mobile number: shows the visit number, last visit, usual gap and birthday week; quick add with opt-in WhatsApp consent.
- Loyalty: the app suggests the reward on milestone visits (per-business defaults, editable); each reward can be used once.
- Payments: cash with change, UPI with an on-screen QR (amount pre-filled), card, other, and part cash/part other.
- Discount limits per role; above the limit an owner or manager enters their PIN.
- Bills are numbered without gaps, can't be edited or deleted, and are hash-chained; cancel makes a credit note (owner/manager, with a reason).
- Hold a bill and continue it later; an unfinished bill survives auto-lock for the same person.
- Receipts for 58/80 mm printers (tax invoice, bill of supply, credit note); save as PDF with Windows' built-in printer.
- Bills list with reprint; Day end report with sales, refunds, payment modes, discounts, PIN approvals, rewards by staff, held bills, and a cash drawer count that is saved once.
- Billing date can't go backwards if the computer clock is changed.

### Phase 2 — Setup wizard + Catalog
- First-run wizard in 5 steps with progress and Back: what you sell (business templates, pre-ticked), business details (logo, GSTIN with checksum), bills & payments, WhatsApp (optional), owner PIN + Recovery Key. Nothing is saved for real until the last step.
- Bulk add: paste rows from Excel/Sheets or import a CSV file (template provided). Every row is checked; problem rows are listed with reasons and never added.
- Catalog screen: search, add, edit, deactivate; staff can view only. Price changes are recorded in the activity log.
- Ctrl+K command palette: add item, find item / edit price, go to Catalog or Settings, lock.
- Easier for non-technical users: 4-digit staff PINs, "tries left" warnings, unlock with just PIN + Enter, a PIN typo no longer signs you out, item names like "+ Extra shot" allowed.
- Money handled as integer paise end to end; GST rates from a versioned config (GST 2.0 slabs).

### Phase 1 — Foundation
- Monorepo: Tauri 2 desktop app, Rust core crate, shared TypeScript package, five business profiles.
- Encrypted SQLite (SQLCipher) with the key protected by Windows DPAPI; versioned, checksummed migrations.
- First-run "Secure it" step: owner PIN with weak-PIN checks and a Recovery Key that must be confirmed.
- Sign-in with lockout, owner PIN reset via Recovery Key, staff and manager accounts, idle auto-lock, PIN re-entry for sensitive settings.
- Append-only, hash-chained audit log with integrity check.
- Locked-down app shell: strict CSP, exact command allow-list, navigation guard, single instance.
- Download page (`docs/index.html`): one button per business, install steps, checksum check. No external scripts or tracking.
- CI: TypeScript and Rust tests, clippy, audits, CodeQL, secret scanning, CSP browser test, five Windows installers. Release workflow with checksums and SBOM.
