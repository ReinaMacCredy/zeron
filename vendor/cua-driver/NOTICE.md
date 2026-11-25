# vendor/cua-driver

Source: trycua/cua `libs/cua-driver/rust` at
`7fe7c33f741ee2dd5961ba80044d59f93b48ba47` (cua-driver 0.28.2), MIT,
Copyright (c) 2025 Cua AI, Inc. (`LICENSE.md`).

Modified by Synara's `apps/desktop/patches/cua-driver/0001-synara-native.patch`
(sha256 `feb1d9ef902ea1a57249437944fd79be0a70ee4e156c2d946e8ae0c72a60ccd2`,
native revision 39), applied at the repository root with `git apply -p1`.
Synara is MIT, Copyright (c) 2026 T3 Tools Inc. and Copyright (c) 2026
Emanuele Di Pietro. The patch text and the upstream tree are not otherwise
changed, except that Zeron turns telemetry off by default
(`crates/cua-driver/src/telemetry.rs`, `effective_enabled`): reapply that
after any re-vendor.

Build with `scripts/build-cua-driver.sh`; the pinned toolchain is 1.97.1.
