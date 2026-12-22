# sker-cli

Prebuilt native [Sker](https://github.com/ai-timer/sker) CLI for Python and polyglot projects.

Sker is an offline-first architectural rule engine and agent gate for AI coding agents. The PyPI distribution is
named `sker-cli` and installs a single `sker` console binary.

## Install

```bash
pip install sker-cli
uvx --from sker-cli sker --version
```

Wheels are pure binary distributions: no Rust toolchain, no C compiler, and no runtime download are required.

## Usage

```bash
sker --version
sker check
sker consult "use raw sql query" src/db/
sker compile --check   # read-only CI gate for bundle freshness and projection drift
```

## pre-commit integration

The repository root ships a standard `.pre-commit-hooks.yaml`. Reference it from your own
`.pre-commit-config.yaml`:

```yaml
repos:
  - repo: https://github.com/ai-timer/sker
    rev: v0.3.0
    hooks:
      - id: sker-check
      - id: sker-compile-check
```

## Local build

```bash
pip install maturin
maturin build --release --manifest-path packaging/pypi/pyproject.toml --out dist/
```

Release wheels are packed from the verified GitHub Release binaries of the same version, so the `sker` binary inside
a published wheel is bit-for-bit identical to the matching release archive and matches the release `sha256.sum`.

## License

Apache-2.0. See [LICENSE](https://github.com/ai-timer/sker/blob/master/LICENSE).
