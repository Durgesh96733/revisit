# Revisit — billing + customer retention for local businesses

Revisit is a Windows desktop app for cafés, salons, gyms, boutiques and clinics.
Staff bill customers at the counter; because every bill is linked to a customer,
Revisit notices when regulars stop coming and helps win them back.

> **Status: all 7 build phases done; not yet released.** Encrypted
> database, owner PIN + Recovery Key, staff roles and audit log; setup wizard
> and catalog; billing with GST invoices, credit notes and day end; the
> retention engine with WhatsApp messaging; business modules, reports and
> exports; GST returns support; encrypted backups, restore and signed
> updates; and a full security review ([SECURITY.md](SECURITY.md)). Before
> the first public release: add a code-signing certificate and switch on the
> GitHub settings in [docs/RELEASING.md](docs/RELEASING.md#before-the-first-public-release).
> See [CHANGELOG.md](CHANGELOG.md).

## Download

**Easiest:** open the download page, **https://durgesh96733.github.io/revisit/**, and click your business.

Or pick your business below and download only that installer. No admin rights needed.

| I run a… | Installer |
|---|---|
| Café | [Revisit-Cafe-Setup.exe](https://github.com/Durgesh96733/revisit/releases/latest/download/Revisit-Cafe-Setup.exe) |
| Salon | [Revisit-Salon-Setup.exe](https://github.com/Durgesh96733/revisit/releases/latest/download/Revisit-Salon-Setup.exe) |
| Gym | [Revisit-Gym-Setup.exe](https://github.com/Durgesh96733/revisit/releases/latest/download/Revisit-Gym-Setup.exe) |
| Boutique | [Revisit-Boutique-Setup.exe](https://github.com/Durgesh96733/revisit/releases/latest/download/Revisit-Boutique-Setup.exe) |
| Clinic | [Revisit-Clinic-Setup.exe](https://github.com/Durgesh96733/revisit/releases/latest/download/Revisit-Clinic-Setup.exe) |

**User guides:** [Café](docs/guide/cafe.md) · [Salon](docs/guide/salon.md) ·
[Gym](docs/guide/gym.md) · [Boutique](docs/guide/boutique.md) ·
[Clinic](docs/guide/clinic.md)



**System requirements:** Windows 10 (21H2 or later) or Windows 11, 64-bit.
The installer fetches Microsoft WebView2 automatically if it is missing.

### Verify your download

The installers are **not code-signed yet** (a code-signing certificate hasn't
been bought), so Windows SmartScreen may show "Unknown publisher". The release
pipeline signs them automatically once a certificate is added. Until then,
check the installer matches the published checksum before running it:

1. Download `SHA256SUMS.txt` from the same release.
2. In PowerShell, in your Downloads folder, run:
   ```powershell
   Get-FileHash .\Revisit-Salon-Setup.exe -Algorithm SHA256
   ```
3. The `Hash` must exactly match the line for that file in `SHA256SUMS.txt`.
   If it doesn't, do not run it.

## Your data and your Recovery Key

- Everything is stored **only on your computer**, in an encrypted database.
  Revisit has no telemetry and works offline.
- The database key is protected by Windows for your Windows user account.
  Copying the data file to another computer is useless without it.
- During setup you get a **Recovery Key** (`XXXX-XXXX-XXXX-XXXX-XXXX-XXXX`).
  It is the only way to reset a forgotten owner PIN or restore a backup on a
  new computer. There is **no master password and no backdoor**. Print it and
  keep it somewhere safe.
- **Back up from day one:** Settings → Backups & updates → choose a USB drive
  or OneDrive folder. Revisit saves an encrypted backup daily (keeps 30),
  reminds you if the last one is over 3 days old, and backs up before every
  update. Backups open only with your Recovery Key, on any computer.
- **New computer:** install the same business's Revisit, click "Restore a
  backup" on the first screen, choose the backup and enter the Recovery Key.
- **Updates** are offered to the owner, never forced, and installed only if
  they're signed by the Revisit release key and are for the same business.
- **Uninstall** asks whether to delete your data (off by default). Keep a
  backup: bills must be kept for the years GST law requires.

## WhatsApp messages and privacy

- [WhatsApp message templates](docs/whatsapp-templates.md): assisted vs automatic sending, and suggested templates to submit to Meta.
- [Compliance notes](docs/compliance.md) and a [printable privacy notice](docs/privacy-notice.md) for your counter.

## For developers

### Repository layout

```
apps/desktop            Tauri 2 app: React + TypeScript UI (src/) and Rust shell (src-tauri/)
crates/revisit-core     Rust backend core: encrypted DB, auth, roles, audit log (fully unit-tested)
packages/core           Shared TypeScript domain logic (profiles now; pricing, tax, retention later)
profiles/*.json         Per-business config: labels, defaults, catalog templates, modules
scripts/                CI checks (security config, CSP browser test, profiles)
docs/                   Download page (docs/index.html, served by GitHub Pages), WhatsApp/compliance docs, user guides, release guide
.github/workflows       CI, CodeQL, secret scanning, release
```

### Prerequisites

- Node.js 22+, Rust stable (1.89+)
- Windows: Visual Studio Build Tools (C++), Strawberry Perl (for SQLCipher's OpenSSL build)
- Linux (UI development only): `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`

### Common commands

```bash
npm ci
npm run icons                   # generate app icons from icons/icon.svg (once)
npm test                         # TypeScript tests
npm run check:security-config    # static security checks
npm run test:csp                 # proves the CSP blocks inline script (needs Chrome)
cargo test --workspace           # Rust tests

# Run the app (pick a business type; defaults to cafe in debug builds)
cd apps/desktop
REVISIT_BUSINESS_TYPE=salon npx tauri dev --config src-tauri/tauri.salon.conf.json

# Build one installer (Windows)
$env:REVISIT_BUSINESS_TYPE="salon"; npx tauri build --bundles nsis --config src-tauri/tauri.salon.conf.json
```

Release builds refuse to compile without `REVISIT_BUSINESS_TYPE`, and refuse to
compile on non-Windows platforms (the DB key protection is Windows DPAPI).

### Enable the secret-scanning pre-commit hook

```bash
git config core.hooksPath .githooks   # requires gitleaks on PATH
```

### Releasing

Push a tag `vX.Y.Z` that matches `version` in `apps/desktop/src-tauri/tauri.conf.json`.
The release workflow builds the five installers, an SBOM and `SHA256SUMS.txt`,
and publishes them. Protect `v*` tags and the `release` environment in the
repository settings so only maintainers can publish.

## Security

See [SECURITY.md](SECURITY.md) for the full checklist and how each item is
handled, and how to report a vulnerability. Design decisions are recorded in
[DECISIONS.md](DECISIONS.md).
