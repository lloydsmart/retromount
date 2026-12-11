# Retromount development commands
#
# Run `just --list` to see all available commands.
#
# These recipes provide a consistent developer workflow and mirror the
# commands used in CI so contributors can easily run the same checks locally.

# Ensure Windows uses PowerShell as the execution shell.
# Linux/macOS will continue using their default shell.
set windows-shell := ["pwsh.exe", "-NoLogo", "-NoProfile", "-Command"]

# ------------------------------------------------
# Build tasks
# ------------------------------------------------

# Build the project in debug mode
build:
    cargo build --locked --workspace --all-targets --all-features --verbose

# Build the project in release mode
release:
    cargo build --locked --release -p retromount --bin retromount --all-features --verbose

# Stage the production bundles for cargo run/test (also works on Windows)
dev-provider:
    python3 -B scripts/stage_dev.py --cargo-provider

# Build the standalone v1 and native test provider
fixture:
    cargo build --locked -p retromount-fixture-provider

# Audit normal and build dependencies (Python 3.11+)
boundaries:
    python3 -B scripts/test_boundaries.py
    python3 -B scripts/check_boundaries.py

# Assemble a fresh Linux development prefix
stage-dev $prefix:
    python3 -B scripts/stage_dev.py "$prefix"

# Build and verify a temporary development installation on Linux
smoke-stage:
    python3 -B scripts/smoke_stage.py

# Remove build artifacts
clean:
    cargo clean


# ------------------------------------------------
# Code quality
# ------------------------------------------------

# Apply automatic formatting fixes
fix:
    cargo fmt --all

# Format code
fmt:
    cargo fmt --all

# Check formatting without modifying files
fmt-check:
    cargo fmt --all -- --check

# Run clippy lints and fail on warnings
lint:
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

# Run tests
test: dev-provider
    cargo test --locked --workspace --all-features --verbose

# Run all local quality checks (recommended before committing)
check:
    just fmt-check
    just lint
    just test


# ------------------------------------------------
# Running Retromount
# ------------------------------------------------

# Run the application
run: dev-provider
    cargo run

# Run with a specific configuration file
run-config CONFIG="retromount.yaml": dev-provider
    cargo run -- --config {{CONFIG}}

# Run with debug logging enabled
debug: dev-provider
    RUST_LOG=debug cargo run

# Run with very verbose logging
trace: dev-provider
    RUST_LOG=trace cargo run


# ------------------------------------------------
# Packaging
# ------------------------------------------------

# Build the complete Debian package, relocatable archive and checksums
package:
    python3 -B scripts/package_linux.py target/distribution

alias deb := package
alias release-deb := package


# ------------------------------------------------
# CI parity
# ------------------------------------------------

# Run the same checks that CI performs
ci:
    just check
    just build
    just release
