# Repository Instructions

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
   release. If GitHub has no free Mac runner, the release goes out without the `.dmg`; rerun the failed jobs of that
   run later to add it.
