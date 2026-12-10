# Changelog

## [Unreleased]

### Phase 1 — Foundation
- Monorepo: Tauri 2 desktop app, Rust core crate, shared TypeScript package, five business profiles.
- Encrypted SQLite (SQLCipher) with the key protected by Windows DPAPI; versioned, checksummed migrations.
- First-run "Secure it" step: owner PIN with weak-PIN checks and a Recovery Key that must be confirmed.
- Sign-in with lockout, owner PIN reset via Recovery Key, staff and manager accounts, idle auto-lock, PIN re-entry for sensitive settings.
- Append-only, hash-chained audit log with integrity check.
- Locked-down app shell: strict CSP, exact command allow-list, navigation guard, single instance.
- Download page (`docs/index.html`): one button per business, install steps, checksum check. No external scripts or tracking.
- CI: TypeScript and Rust tests, clippy, audits, CodeQL, secret scanning, CSP browser test, five Windows installers. Release workflow with checksums and SBOM.
