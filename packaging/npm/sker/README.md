# @ai-timer/sker

Prebuilt native [Sker](https://github.com/ai-timer/sker) CLI for Node.js projects.

Sker is an offline-first architectural rule engine and agent gate for AI coding agents. This package ships a tiny
Node.js launcher plus one prebuilt native binary per platform, delivered through `optionalDependencies`.

## Install

```bash
npm install --save-dev @ai-timer/sker
# pnpm add -D @ai-timer/sker
# yarn add --dev @ai-timer/sker
```

No install-time lifecycle scripts run, so the package works unchanged in environments that install with
`--ignore-scripts`.

## Usage

```bash
npx --no-install @ai-timer/sker --version
npx --no-install @ai-timer/sker check
./node_modules/.bin/sker consult "use raw sql query" src/db/
```

Or add it to your `package.json` `"scripts"` where `sker` resolves directly from `node_modules/.bin`:

```json
{
  "scripts": {
    "check": "sker check"
  }
}
```

Use `npx --no-install @ai-timer/sker check` rather than bare `npx --no-install sker` when invoking via `npx`, so package managers do not confuse the scoped package with an unrelated `sker` package.

The launcher resolves the platform binary and passes every argument, the standard streams, and the exit code
straight through, so scripts and CI keep the exact native behaviour.

## Supported platforms

| Platform key | Package | OS / CPU |
| :--- | :--- | :--- |
| `darwin-arm64` | `@ai-timer/sker-darwin-arm64` | macOS / arm64 |
| `darwin-x64` | `@ai-timer/sker-darwin-x64` | macOS / x64 |
| `linux-x64-musl` | `@ai-timer/sker-linux-x64-musl` | Linux / x64 (static musl) |
| `linux-arm64-musl` | `@ai-timer/sker-linux-arm64-musl` | Linux / arm64 (static musl) |
| `win32-x64` | `@ai-timer/sker-win32-x64` | Windows / x64 |

The Linux binaries are statically linked, so the same build runs on glibc and musl distributions.

On any other platform the launcher prints a readable message and exits non-zero instead of failing with a module
resolution stack trace. Alternatives: `cargo binstall --git https://github.com/ai-timer/sker sker`, the
[GitHub Releases](https://github.com/ai-timer/sker/releases) archives, or a source build with `cargo install --path`.

## Integrity

Every platform binary is copied bit-for-bit from the matching GitHub Release archive of the same version and is
verified against the release `sha256.sum` before publishing, so the digest in this package matches the digest of the
official release artifact.

## License

Apache-2.0. See [LICENSE](https://github.com/ai-timer/sker/blob/master/LICENSE).
