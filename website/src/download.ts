/** Keep in sync with the workspace Cargo.toml version on each release. */
export const APP_VERSION = "2.0.0-beta.11";

const RELEASE = `https://github.com/codeime/fastab/releases/download/v${APP_VERSION}`;

/** Apple silicon. Browsers do not tell which CPU a Mac has, so link the others beside it. */
export const DOWNLOAD_URL = `${RELEASE}/Fastab-arm64.dmg`;
export const INTEL_DOWNLOAD_URL = `${RELEASE}/Fastab-x86_64.dmg`;
export const UNIVERSAL_DOWNLOAD_URL = `${RELEASE}/Fastab-universal.dmg`;
