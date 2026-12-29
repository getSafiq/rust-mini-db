# Contributing to rust-mini-db

Thank you for your interest in contributing to **rust-mini-db**! Contributions of all kinds—bug fixes, new features, documentation improvements, benchmarks, and tests—are warmly welcomed.

## Getting Started

1. Fork the repository and clone your fork:
   ```bash
   git clone https://github.com/<your-username>/rust-mini-db.git
   cd rust-mini-db
   ```
2. Ensure you have a recent stable Rust toolchain installed via [rustup](https://rustup.rs/):
   ```bash
   rustup update stable
   rustup component add rustfmt clippy
   ```
3. Verify the test suite passes:
   ```bash
   cargo fmt --check
   cargo clippy --all-targets -- -D warnings
   cargo test
   ```

## Branch & Commit Conventions

- Create a descriptive feature or fix branch from `main`:
  - `feat/short-description`
  - `fix/short-description`
  - `docs/short-description`
- Follow [Conventional Commits](https://www.conventionalcommits.org/):
  - `feat: add custom header file support`
  - `fix: handle empty response bodies gracefully`
  - `docs: clarify configuration environment variables`
  - `test: add edge-case tests for timeout handling`

## Pull Request Process

1. Keep PRs focused and small where possible.
2. Add or update unit and integration tests for any behavior change.
3. Update `README.md` if you add new flags, configuration options, or public APIs.
4. Ensure `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` all pass locally.
5. Open a PR against `main` using the PR template and link any related issue (e.g., `Closes #1`).

## Good First Issues

Looking for a place to start? Check the issues labeled [`good first issue`](https://github.com/getSafiq/rust-mini-db/labels/good%20first%20issue) and [`help wanted`](https://github.com/getSafiq/rust-mini-db/labels/help%20wanted). Feel free to comment on an issue to claim it or ask questions before opening a PR.

## Code of Conduct

All contributors are expected to uphold our [Code of Conduct](CODE_OF_CONDUCT.md).
