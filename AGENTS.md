# Repository Instructions

## Vendored IronRDP Fix (Temporary)

`vendor/ironrdp-client` (0.2.0) and `vendor/ironrdp-session` (0.14.1) are the crates.io releases plus one upstream fix,
"fix(client): complete RDPGFX resizes on graphics reset" ([Devolutions/IronRDP#2743], commit `f7d8a4dccf`). The
`[patch.crates-io]` section in `Cargo.toml` swaps them in.

- Why: with the graphics pipeline, Windows applies a Display Control resize inside the session by resetting graphics
  (MS-RDPEDISP 1.3). The published IronRDP waits for a Deactivation-Reactivation that never comes. After 3 s it reports
  `DisplayResizeFallback(ReactivationTimedOut)` and reconnects at the new size. With TLS security, every window resize
  then shows the Windows lock screen and logs on again.
- Keep `vendor/` byte-identical to the published sources except for that fix. Don't change anything else there; send
  IronRDP changes upstream instead.
- Remove the backport once a crates.io release has the fix: when `ironrdp-session` has
  `ActiveStage::take_graphics_output_reset` and `ironrdp-client` calls it.
  1. Delete `vendor/` and the `[patch.crates-io]` section, including its comment, from `Cargo.toml`.
  2. Raise `ironrdp-client`, `ironrdp-session` and the other `ironrdp-*` dependencies to the matching releases, run
     `cargo update`, and adapt the code to API changes.
  3. Run the checks below, then delete this section.
- Verify against a Windows server in desktop size **Window**: run `RDPILOT_LOG=info,rdpilot=debug,ironrdp_client=debug
  cargo run --release` and toggle full screen (Ctrl+Alt+Enter) several times. Every resize must log
  `Graphics pipeline output reset completed`. It must never log rdpilot's warning `the remote computer did not resize the
  desktop in the session`, and `connected` must appear only once.

[Devolutions/IronRDP#2743]: https://github.com/Devolutions/IronRDP/pull/2743

## Build and Verification

Run these after every change; CI runs the same commands:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

- The tests start IronRDP's server on localhost (`tests/common/mod.rs`), and `tests/ui.rs` renders with wgpu. Both need
  a graphics driver; Mesa's Lavapipe is enough. Keep `RUST_TEST_THREADS = "1"` from `.cargo/config.toml`: the Vulkan
  loader crashes when tests create graphics devices at the same time.
- `RDPILOT_LOG` takes a `tracing` filter, for example `RDPILOT_LOG=debug`.
- `rdpilot` has no command-line options: `rdpilot --version` opens another app window instead of printing a version.

## Releases

1. Set the new version in `Cargo.toml`, in rdpilot's entry in `Cargo.lock`, and on the `rdpilot X.Y.Z` line of
   `packaging/third-party-licenses.txt`. When dependencies change, regenerate that file with the command at its top.
2. Commit as `chore(release): X.Y.Z`, push `main`, then push the tag `vX.Y.Z`.
3. CI fails if the tag doesn't match `Cargo.toml`. For a tag, the `release` job publishes the installers to the GitHub
   release.
