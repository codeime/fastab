# Release Signing and In-App Updates

The release workflow accepts only `v<major>.<minor>.<patch>` tags and the
`v<version>-(alpha|beta|rc)[.<suffix>]` prerelease forms. This matches the
versioned download URLs generated for the website and README; unprefixed or
unrecognized channels fail before packaging.

Pushing a `v*` tag always publishes three DMGs (`arm64`, `x86_64` and
`universal`) and bilingual release notes
(`### 更新内容` from `CHANGELOG.zh-CN.md` + `### What's new` from `CHANGELOG.md`)
to the GitHub Release. Developer ID signing, notarization, and legacy Sparkle
appcast generation are optional: each is used only when its secrets are present.

Without Developer ID secrets the workflow keeps the ad-hoc signature from
`scripts/build-app.sh` and the Release notes tell users to clear Gatekeeper
quarantine with `xattr -dr com.apple.quarantine`.

## Built-in GitHub Releases Updater

The desktop app (`crates/fastab_desktop/src/update.rs`) checks GitHub Releases
directly (`https://api.github.com/repos/codeime/fastab/releases?per_page=30`)
without requiring Sparkle or Developer ID signing:

- **Channels**: Stable builds follow published non-prerelease tags; prerelease
  builds (`-alpha`, `-beta`, `-rc`) also include newer prereleases.
- **Release notes**: Settings → Updates displays `### 更新内容` in Chinese and
  `### What's new` in English (falling back to the release body before `---`).
- **Package**: A universal install updates to `universal`. Any other follows the
  Mac's CPU, so an Intel build running under Rosetta moves to `arm64`. A release
  without that package offers the other one the Mac can run, or is skipped.
  Builds up to v2.0.0-beta.6 only know the `arm64` names.
- **Verification & swap**: Downloads `Fastab-<version>-<arch>.dmg` (falling back
  to `Fastab-<arch>.dmg`), mounts and copies `Fastab.app`, verifies
  `CFBundleIdentifier`, `CFBundleShortVersionString`, the executable's CPU, and
  `codesign --verify --deep --strict`, strips `com.apple.quarantine`, preserves
  the running IME process when `FastabCodeDigest` is unchanged, and swaps the
  bundle atomically after exit.
- **Automatic checks**: Configurable in Settings → Updates (`daily`, `weekly`,
  `monthly`, or off), with per-version skip support.

## Optional GitHub Secrets

Code signing (all three required to sign):

- `APPLE_CERTIFICATE_P12_BASE64`: base64-encoded Developer ID Application `.p12`
- `APPLE_CERTIFICATE_PASSWORD`: password for the `.p12`
- `APPLE_SIGNING_IDENTITY`: codesign identity, for example `Developer ID Application: Example Inc (TEAMID)`
- `KEYCHAIN_PASSWORD`: optional temporary CI keychain password

Sparkle:

- `SPARKLE_PUBLIC_ED_KEY`: Sparkle EdDSA public key, embedded in `Info.plist`
- `SPARKLE_PRIVATE_ED_KEY`: Sparkle EdDSA private key, used only in CI to sign
  `appcast.xml` and generated `.delta` update entries

Notarization, choose one:

- App Store Connect API key:
  - `APPLE_NOTARY_KEY_BASE64`: base64-encoded `.p8` key, or `APPLE_NOTARY_KEY` as raw key text
  - `APPLE_NOTARY_KEY_ID`
  - `APPLE_NOTARY_ISSUER_ID`
- Apple ID:
  - `APPLE_ID`
  - `APPLE_APP_SPECIFIC_PASSWORD`
  - `APPLE_TEAM_ID`

## Update Feed

The app embeds this feed URL at build time:

```text
https://github.com/<owner>/<repo>/releases/latest/download/appcast.xml
```

GitHub's `latest` endpoint excludes prereleases. A beta/alpha/rc build therefore
does not poll this stable feed automatically, even if a signed `appcast.xml`
is attached to its own tag. Until a separate beta feed is published, users
download each beta from its versioned GitHub release page. The release
workflow disables automatic checks without a complete Sparkle signing key
pair; a workflow with only one key must not publish a feed that clients cannot
use. Local builds also default to automatic checks off unless both keys are
present and the version is stable; override `SPARKLE_AUTOMATIC_CHECKS=true`
only when a working signed feed will be published. In builds without a feed,
**Check for
Updates** opens the GitHub release list for a manual download instead of
querying the unavailable Sparkle feed.

Each release uploads two names per DMG, where `<arch>` is `arm64`, `x86_64` or
`universal`. Installed versions look for these exact names, so do not rename them:

- `Fastab-<arch>.dmg`: stable website/manual-download asset
- `Fastab-<version>-<arch>.dmg`: versioned asset the in-app updater prefers

The legacy Sparkle appcast covers `arm64` only.

The generated `appcast.xml` points its full-update enclosure at that tag's
versioned DMG:

```text
https://github.com/<owner>/<repo>/releases/download/<tag>/Fastab-<version>-arm64.dmg
```

When a previous `appcast.xml` and previous DMG assets exist, CI downloads the
recent history into `dist/sparkle`, then Sparkle's `generate_appcast` creates
signed `.delta` files for the latest update. Sparkle clients use a matching
delta when possible and fall back to the versioned full DMG when no delta is
available or applying the delta fails.

The published appcast keeps only the latest update item, but it may include up
to eight deltas from recent previous versions. Older DMGs are inputs for delta
generation; they are not re-published in the latest release.

## Building the Three Packages

`release.yml` builds `arm64` natively and cross-compiles `x86_64` on the same
runner, then joins the two apps:

```bash
FASTAB_ARCH=arm64 ./scripts/build-app.sh    # build/Fastab.app, moved aside
FASTAB_ARCH=x86_64 ./scripts/build-app.sh   # needs rustup target x86_64-apple-darwin
./scripts/merge-universal-app.sh ARM64_APP X86_64_APP OUTPUT_APP
./scripts/make-dmg.sh dist/Fastab-universal.dmg universal OUTPUT_APP
```

Run the **Build DMGs** workflow by hand on any branch to get the same three DMGs
as a run artifact without a release.

## Local Commands

Generate a Sparkle key pair:

```bash
./build/sparkle/2.9.3/bin/generate_keys
```

Build a Sparkle-enabled app locally:

```bash
SPARKLE_PUBLIC_ED_KEY="..." SPARKLE_PRIVATE_ED_KEY="..." ./scripts/build-app.sh
```

Sign and notarize locally:

```bash
APPLE_SIGNING_IDENTITY="Developer ID Application: Example Inc (TEAMID)" ./scripts/sign-macos-app.sh
./scripts/make-dmg.sh dist/Fastab-arm64.dmg
APPLE_SIGNING_IDENTITY="Developer ID Application: Example Inc (TEAMID)" \
APPLE_NOTARY_KEY_BASE64="..." \
APPLE_NOTARY_KEY_ID="..." \
APPLE_NOTARY_ISSUER_ID="..." \
./scripts/notarize-dmg.sh dist/Fastab-arm64.dmg
```

Generate appcast locally:

```bash
cp dist/Fastab-arm64.dmg dist/Fastab-2.0.6-arm64.dmg

SPARKLE_PRIVATE_ED_KEY="..." \
SPARKLE_DOWNLOAD_URL_PREFIX="https://github.com/codeime/easy-complete/releases/download/v2.0.6/" \
SPARKLE_BUNDLE_VERSION="2.0.6" \
./scripts/generate-sparkle-appcast.sh dist/Fastab-2.0.6-arm64.dmg
```

Generate local delta updates:

```bash
mkdir -p dist/sparkle
cp path/to/previous/appcast.xml dist/sparkle/appcast.xml
cp path/to/Fastab-2.0.5-arm64.dmg dist/sparkle/
cp dist/Fastab-arm64.dmg dist/Fastab-2.0.6-arm64.dmg

SPARKLE_PRIVATE_ED_KEY="..." \
SPARKLE_DOWNLOAD_URL_PREFIX="https://github.com/codeime/easy-complete/releases/download/v2.0.6/" \
SPARKLE_BUNDLE_VERSION="2.0.6" \
SPARKLE_MAXIMUM_VERSIONS=1 \
SPARKLE_MAXIMUM_DELTAS=8 \
./scripts/generate-sparkle-appcast.sh dist/Fastab-2.0.6-arm64.dmg
```

Upload all generated Sparkle assets with the release:

```text
dist/Fastab-arm64.dmg
dist/Fastab-<version>-arm64.dmg
dist/sparkle/appcast.xml
dist/sparkle/*.delta
```
