# Android screen-share checks for PR #257

Made by GPT Sol, an automated agent. A human must review it before it is merged or trusted.

- Device: Pixel 8 emulator `emulator-5554`, Android 15 (API 35), WebView `145.0.7632.218` during the checks.
- Host source: `5bc9364b3f4d5e175b0ef8ec027f5b8e77343901`.
- Host debug binary SHA-256: `a7b3e6eacc7a487a755d8855ff93693743c039b1b1915ab725a3c806481e7fbd`.
- App source: `960017c017eb091c1fe570e03433cf6054b1542b`.
- Debug APK SHA-256: `1136d1796c0735edf85094f46bc8f8825f42df45de0a889a464b9cb5e3ddfb24`.
- Row 207: three walks failed the strict 2 s limit. Nine of 24 browser renders missed the target across five of 12 share starts.
- Row 211: the encrypted walk passed. The older-client check was outside this batch.

See [timings.log](timings.log) for every measurement. Each run directory contains selected walk output. The screenshots show the fixture consent, the share notification, and rendered video. Full logs and traces remain local.

The batch enabled and checked the network before app launch. Two browser sign-in attempts stopped during navigation. Setup recovered by retrying DevTools context resets and signing in the browsers before Android. The four numbered walks used Sol M's recorded command and unmodified walk scripts. The setup helper was restored after the run.
