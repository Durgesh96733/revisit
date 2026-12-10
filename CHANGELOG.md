# Changelog

## [Unreleased]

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
