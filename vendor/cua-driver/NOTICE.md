# vendor/cua-driver

Source: trycua/cua `libs/cua-driver/rust` at
`7146d0d8ae3869bc5ddff8738603231f3a50bcbc` (tag `cua-driver-rs-v0.84.1`), MIT,
Copyright (c) 2025 Cua AI, Inc. (`LICENSE.md`). `THIRD_PARTY_NOTICES.md` lists
the code and fonts upstream embeds; it ships with the binary.

Also carries Synara's
`apps/desktop/patches/cua-driver/0001-synara-native.patch` (sha256
`feb1d9ef902ea1a57249437944fd79be0a70ee4e156c2d946e8ae0c72a60ccd2`, native
revision 39, written for cua-driver 0.28.2) where upstream did not come to do the
same, and Zeron's own changes. Synara is MIT, Copyright (c) 2026 T3 Tools Inc. and
Copyright (c) 2026 Emanuele Di Pietro.

Left out of upstream's tree, to restore or drop again at the next upgrade:

- `crates/cua-perception`: runs a separately downloaded visual model whose files
  are AGPL-3.0. `parse_visual_regions` answers that the extension is missing.
- The `cua-telemetry` and `cua-agent-setup` path dependencies, which live outside
  this workspace. The shared telemetry opt-out is read in `telemetry.rs`;
  `connect --replace`, which rewrites other agents' configuration, is gone.

Telemetry is off by default (`crates/cua-driver/src/telemetry.rs`,
`effective_enabled`), where upstream has it on. Zeron starts the driver with
telemetry and the update check off in the environment, and with
`--no-automation-prompts` so no Apple Event can raise a macOS prompt.

To take a newer release, commit the old upstream tree, this tree and the new
upstream tree as three commits of a scratch repository and merge with git.
Reapplying the patch text by hand loses upstream's side.

Build with `scripts/build-cua-driver.sh`; the pinned toolchain is 1.97.1.
