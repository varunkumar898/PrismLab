# Contributing to PrismLab

Thank you for your interest in **PrismLab**! This is a **free, open-source project** (dual-licensed under **MIT OR Apache-2.0**), and **anyone is welcome to contribute** — whether fixing a bug, improving performance, writing documentation, adding effects, or testing on Windows (x86_64 / ARM64), macOS, or Linux.

## Ways to Contribute

1. **Report a bug or crash:** Click the **Report** capsule button in the top-right corner of the app's menu bar (or **Help -> Report Bug / Issue...**). It opens a pre-filled GitHub Issue with your app version, OS/architecture, active page, and description.
2. **Propose a feature or improvement:** Open an [Issue](https://github.com/varunkumar898/PrismLab/issues) describing the use case and expected behavior.
3. **Submit code or docs:** Fork the repo, create a focused branch, make your changes, verify locally, and open a Pull Request against `main`.

## Local Setup & Checks

Requires a stable Rust toolchain (with `rustfmt` and `clippy`). On Linux, install GUI/audio dev packages (`libxkbcommon-dev libwayland-dev libx11-dev libgl1-mesa-dev libasound2-dev pkg-config`).

```bash
# Format check
cargo fmt --all --check

# Strict lints
cargo clippy --workspace --all-targets -- -D warnings

# Run all workspace unit & integration tests
cargo test --workspace --no-fail-fast

# Build optimized release binary
cargo build --release -p nle-desktop --bin PrismLab
```

## Coding Guidelines

- Keep changes clean-room: no third-party brand names, trademarked artwork, fonts, or proprietary LUTs/resources.
- Avoid `unwrap()`, `expect()`, or `panic!()` in application code; return `Result` or handle gracefully.
- Do not add `#[allow(dead_code)]` to hide unused code.
- Keep one task per branch and pull request. Ensure all 4 CI checks (`Format`, `Clippy`, `Build & Test (ubuntu-latest)`, `Build & Test (windows-latest)`) pass before merging.
- Never commit secrets, API tokens, or local build artifacts.

## License

By contributing, you agree that your contributions will be dual-licensed under **MIT OR Apache-2.0**, matching the rest of PrismLab.
