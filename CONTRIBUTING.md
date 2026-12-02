**English** | [简体中文](CONTRIBUTING.zh-CN.md)

# Contributing to Sker

Thank you for contributing to Sker! Sker is an open-source negative knowledge guardrail and compliance compiler for AI-assisted engineering teams. Please review these guidelines before submitting a pull request.

---

## 1. Local Development Environment

Sker follows a **pure Rust, zero C-linkage** architecture—no local OpenSSL, libgit2, or C toolchain is required:

- **Rust Toolchain**: Rust 1.85+ (Edition 2024)
- **Optional Release Tooling**: `cargo-dist` (for verifying release workflows); BLAKE3 credential verification is built into `sker verify-credential`.

```bash
# Clone the repository
git clone https://github.com/ai-timer/sker.git
cd sker

# Build all workspace crates
cargo build --workspace

# Verify zero C-linkage dependencies (must output nothing)
cargo tree -i openssl-sys
```

---

## 2. Engineering Constraints

All contributions must uphold the following invariants:

1. **Anti-Poisoning Fixture Guarantee**: Every deterministic rule (`.sker/rules/` or preset packs) must include both positive and negative fixtures and pass `sker compile`.
2. **Schema Boundary**: Cross-crate data structures must pass through `sker-schema`; do not bypass layer boundaries.
3. **Pure Rust**: Do not introduce `openssl-sys`, `libgit2`, or `extern "C"` dependencies.

---

## 3. Pre-Submission Verification Checklist

Before opening a pull request against `main`, verify all checks pass locally:

```bash
# 1. Code formatting
cargo fmt --all -- --check

# 2. Full workspace test suite
cargo test --workspace

# 3. Clippy with warnings denied
cargo clippy --workspace --all-targets -- -D warnings

# 4. Action & CLI contract tests
bash action/scripts/test-action.sh
bash action/scripts/test-cli-contract.sh

# 5. Pure Rust dependency check (must be empty)
cargo tree -i openssl-sys

# 6. Repository dogfooding check
#    (.sker/bundle.* is gitignored; compile first)
cargo build --release -p sker
./target/release/sker compile --repo .
./target/release/sker check --ci --sarif target/sker.sarif --json target/sker.json --repo .
```

Optional: when modifying `dist-workspace.toml` or release workflows, run `dist plan`.

---

## 4. Repository Dogfooding Policy

This repository uses Sker to guard itself:
- Root rules live under `.sker/` and are enforced via `.sker.yaml`.
- Do not delete rules, tamper with `.sker/bundle.*`, or forge `.sker/baseline.json` to bypass checks.
