# Changelog

## [Unreleased]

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
