# Releasing Revisit (maintainer)

Releases are built by GitHub Actions when a tag like `v0.2.0` is pushed. The
build job has **no secrets**; signing happens only in the `publish` job, in
the protected **`release`** environment.

## One-time: update signing key (required for automatic updates)

The app checks signed update feeds. The public key is built into the app;
the private key exists only on your computer and in a GitHub secret.

1. Install Node.js LTS (https://nodejs.org) if it isn't installed.
2. Double-click **`setup-update-keys.cmd`** (next to your `revisit` folder).
   It asks you for a password twice, saves the private key to
   `%USERPROFILE%\.revisit-keys\updater.key` (outside the repository), and
   writes the public key to `apps/desktop/src-tauri/updater-key.pub`.
3. GitHub → repository → **Settings → Environments → `release`** →
   **Add environment secret**:
   - `TAURI_SIGNING_PRIVATE_KEY` = the whole content of `updater.key`
   - `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` = the password from step 2
4. Commit and push `updater-key.pub` (it's public, not a secret).
5. **Back up `updater.key` and its password** (e.g. a password manager). If
   they're lost, installed copies can no longer be updated automatically.

If `updater-key.pub` is set but the secret is missing, the release fails on
purpose (otherwise apps would wait for updates that can never be verified).

## Before the first public release

These are GitHub settings or purchases, not code. Do them once:

1. **Require a reviewer for releases:** Settings → Environments → `release`
   → tick **Required reviewers**, add yourself, **Save protection rules**.
2. **Protect release tags:** Settings → Rules → Rulesets → **New ruleset →
   New tag ruleset**. Name it `release tags`, set Enforcement to **Active**,
   add the target pattern `v*`, tick **Restrict creations**, **Restrict
   updates** and **Restrict deletions**, and add yourself to the bypass list.
   **Create**.
3. **Protect `main`:** Rulesets → **New branch ruleset** for `main`: require
   a pull request and the CI checks to pass; block force pushes.
4. **Private vulnerability reporting:** Settings → Security → turn on
   **Private vulnerability reporting** (SECURITY.md points people there).
5. **Code-signing certificate** (recommended; see below). Without it,
   Windows SmartScreen warns on first install.

## Optional: code-signing certificate

Windows SmartScreen trusts signed installers. With an OV/EV certificate as a
`.pfx`:

- `WINDOWS_CERT_PFX_BASE64` = `[Convert]::ToBase64String([IO.File]::ReadAllBytes("cert.pfx"))`
- `WINDOWS_CERT_PASSWORD` = the PFX password

Add both as secrets of the `release` environment. The installers are then
signed with SHA-256 and a timestamp. (EV certificates on hardware tokens and
cloud signing services need a different signing step — update
`release.yml` when you choose one.) Until then the README explains checksum
verification.

## Making a release

1. Set the same version in `apps/desktop/src-tauri/tauri.conf.json` and both
   `Cargo.toml` files, update `CHANGELOG.md`, merge to `main`.
2. Before tagging, re-check `crates/revisit-core/config/gst.json` thresholds
   and the GSTR-1 format against the current GST offline tool (DECISIONS D88).
3. Tag: `git tag v0.2.0 && git push origin v0.2.0`.
4. The release gets the 5 installers, `SHA256SUMS.txt`, an SBOM and, with the
   update key, `latest-<type>.json` feeds plus `.sig` files.

Protect `v*` tags (Settings → Rules) so only you can create them, and require
approval on the `release` environment.
