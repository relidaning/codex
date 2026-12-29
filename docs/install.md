## Installing & building

### System requirements

| Requirement                 | Details                                                         |
| --------------------------- | --------------------------------------------------------------- |
| Operating systems           | macOS 12+, Ubuntu 20.04+/Debian 10+, or Windows 11 **via WSL2** |
| Git (optional, recommended) | 2.23+ for built-in PR helpers                                   |
| RAM                         | 4-GB minimum (8-GB recommended)                                 |

### DotSlash

The GitHub Release also contains a [DotSlash](https://dotslash-cli.com/) file for the Codex CLI named `codex`. Using a DotSlash file makes it possible to make a lightweight commit to source control to ensure all contributors use the same version of an executable, regardless of what platform they use for development.

### Build from source

```bash
# Clone the repository and navigate to the root of the Cargo workspace.
git clone https://github.com/openai/codex.git
cd codex/codex-rs

# Install the Rust toolchain, if necessary.
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
rustup component add rustfmt
rustup component add clippy
# Install helper tools used by the workspace justfile:
cargo install --locked just
# DotSlash fetches pinned development tools such as buildifier on first use.
cargo install --locked dotslash
# Install nextest for the `just test` helper.
cargo install --locked cargo-nextest

# Build Codex.
cargo build

# Launch the TUI with a sample prompt.
cargo run --bin codex -- "explain this codebase to me"

# After making changes, use the root justfile helpers (they default to codex-rs):
just fmt
just fix -p <crate-you-touched>

# Run the relevant tests (project-specific is fastest), for example:
just test -p codex-tui
# `just test` runs the test suite via nextest:
just test
# Avoid `--all-features` for routine local runs because it increases build
# time and `target/` disk usage by compiling additional feature combinations.
```

### Optimized local CLI build

Use the Rust toolchain pinned in `codex-rs/rust-toolchain.toml`, `just`, Python 3, and native build tools. On Ubuntu, CI installs `build-essential`, `pkg-config`, `libcap-dev`, and `libasound2-dev`.

From the repository root, build the CLI and check that the binary at its default path prints its version.

```bash
just build-local
./codex-rs/target/release/codex --version
```

The recipe builds only the `codex` binary from `codex-cli` and its dependencies. Cargo's `--locked` flag requires the dependency versions in `codex-rs/Cargo.lock` and fails if the lockfile is missing or needs updating.

The release profile uses thin LTO and four codegen units. Optimization can take longer than a development build. This recipe strips debug information to reduce binary size, so backtraces may lack source locations. Use `cargo build` in `codex-rs` for routine debugging.

#### Optimized Code Mode helper

Code Mode executes JavaScript and dispatches tool calls in a separate process. Rebuilding the CLI alone leaves any existing debug helper in place. Build and check the helper from the same checkout as the CLI.

```bash
just build-local-host
./codex-rs/target/release/codex-code-mode-host --help
```

This recipe keeps release optimization, disables cross-crate LTO, uses 16 codegen units and omits debug information for the helper build. These overrides leave the CLI build settings unchanged.

The helper recipe needs Python 3.11+ and curl for the first download. It selects the sandboxed V8 archive and Rust bindings for the Rust host or `CARGO_BUILD_TARGET` using the version in `codex-rs/Cargo.lock`. Before starting Cargo it checks both files against the SHA-256 manifest in `third_party/v8/`, including on cache hits. If verification fails, check the inputs or remove the affected file from `.cache/local-v8/<version>/` and retry.

For offline builds, set `CARGO_NET_OFFLINE=true` with Cargo dependencies and both V8 files cached. Alternatively, supply both `RUSTY_V8_ARCHIVE` and `RUSTY_V8_SRC_BINDING_PATH` as absolute paths to the original **compressed** archive and matching `.rs` file from the [Codex V8 release](../third_party/v8/README.md). The manifest covers the downloaded archive before decompression.

For a standalone installation, back up the existing helper and place the release helper beside the `codex` executable that runs the app server. The next helper process will use the new build. If the server is shared, wait for active sessions to finish before restarting it.

## Tracing / verbose logging

Codex is written in Rust, so it honors the `RUST_LOG` environment variable to configure its logging behavior.

By default, each TUI launch writes its own plaintext diagnostics under `$CODEX_HOME/log/tui/`. Each run keeps its two most recent files, up to 1 MiB each. At startup the TUI removes runs that have been inactive for 72 hours. These files exclude embedded app-server events and spans and use a fixed filter, so `RUST_LOG=off` does not disable them.

Setting `log_dir` moves these files to `<log_dir>/tui/` and enables an additional `codex-tui.log` that honors `RUST_LOG`.

```bash
codex -c log_dir=./.codex-log
tail -F ./.codex-log/codex-tui.log
```

The non-interactive mode (`codex exec`) defaults to `RUST_LOG=error`, but messages are printed inline, so there is no need to monitor a separate file.

See the Rust documentation on [`RUST_LOG`](https://docs.rs/env_logger/latest/env_logger/#enabling-logging) for more information on the configuration options.
