# Third-party notices

Mr.Y Labs itself is licensed under Apache-2.0 (see `LICENSE`).

## Bundled sing-box core

Mr.Y Labs bundles sing-box (https://github.com/SagerNet/sing-box,
GPL-3.0) as a sidecar / in-process mobile library, pinned in
`scripts/fetch-sing-box.mjs`. The core is a plain, replaceable file in the install directory
(Windows/macOS) or `jniLibs/arm64-v8a/` (Android); users may extract,
replace, study, modify and redistribute it under GPL-3.0.
