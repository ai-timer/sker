**English** | [简体中文](zh-CN/presets-and-ecosystem.md)

# Presets & Ecosystem Guide

Sker ships with **7 built-in language preset packs (21 deterministic rules)** and supports importing or subscribing to external/enterprise playbooks.

---

## 1. Built-in Preset Packs (21 Rules)

| Pack | Languages | Rule ID | Summary |
| :--- | :--- | :--- | :--- |
| `go` | Go | `go.no-exec-shell-c` | Disallow `exec.Command` with `shell -c` invocation |
| `go` | Go | `go.no-http-default-get` | Disallow `http.Get` using the global `DefaultClient` without a timeout |
| `go` | Go | `go.no-tls-insecure-skip-verify` | Disallow `InsecureSkipVerify` in Go TLS configuration |
| `python` | Python | `py.no-eval` | Disallow `eval()` on dynamic expressions in Python |
| `python` | Python | `py.no-pickle-loads` | Disallow `pickle.loads()` on untrusted payloads |
| `python` | Python | `py.no-yaml-unsafe-load` | Disallow `yaml.load()` without `SafeLoader` |
| `typescript` | TypeScript | `ts.no-as-any` | Disallow `as any` type assertions |
| `typescript` | TypeScript | `ts.no-eval` | Disallow `eval()` in TypeScript |
| `typescript` | TypeScript | `ts.no-innerhtml-assignment` | Disallow direct `innerHTML` assignment |
| `java` | Java | `java.no-unsafe-deserialization` | Avoid unsafe Java `ObjectInputStream` deserialization |
| `java` | Java | `java.no-unsalted-md5` | Disallow broken MD5 hash algorithm in Java cryptographic operations |
| `java` | Java | `java.no-xxe-injection` | Prevent XML External Entity (XXE) injection in `DocumentBuilderFactory` |
| `sql` | SQL | `sql.injection-defense` | Prevent raw string concatenation and classic SQL injection patterns |
| `sql` | SQL | `sql.limit-required` | Disallow unbounded `SELECT *` table scans |
| `sql` | SQL | `sql.no-drop-table` | Intercept destructive `DROP TABLE` in SQL migrations |
| `dockerfile` | Dockerfile | `dockerfile.no-latest-tag` | Disallow unpinned mutable `latest` tag in base images |
| `dockerfile` | Dockerfile | `dockerfile.no-sensitive-secret` | Disallow hardcoded sensitive secrets or API tokens in Dockerfile |
| `dockerfile` | Dockerfile | `dockerfile.non-root-user` | Avoid running containers as the root user |
| `hcl` (`terraform`) | HCL / Terraform | `hcl.no-plaintext-credentials` | Disallow hardcoded access keys and secrets in Terraform configs |
| `hcl` (`terraform`) | HCL / Terraform | `hcl.s3-no-public-read-write` | Disallow `public-read` and `public-read-write` on S3 bucket ACLs |
| `hcl` (`terraform`) | HCL / Terraform | `hcl.security-group-open-world` | Disallow security group ingress rules open to `0.0.0.0/0` |

---

## 2. Inspect, Select, and Import Rules

### Browse & Inspect Before Importing
```bash
# List all packs and their rules
sker rule template list

# Inspect a pack's rules (title, rationale, scope)
sker rule template show go

# Inspect a single rule with full YAML and positive/negative fixtures
sker rule template show go go.no-http-default-get --yaml --fixtures
```

### Quick Onboarding with `sker init --with-presets`
```bash
# Automatically detect project languages and import matching preset packs
sker init --with-presets
```

### Selective & Dry-Run Import
```bash
# Preview what would be imported without writing files
sker rule template import python --dry-run

# Import only specific rules
sker rule template import python --only py.no-eval,py.no-yaml-unsafe-load

# Compile after importing
sker compile
```

---

## 3. Consuming Enterprise / Community Playbooks: `extends` vs `rule template import --from`

Sker supports two complementary consumption models for shared playbooks:

| Dimension | `extends` in `.sker.yaml` (Subscription) | `sker rule template import --from` (Local Copy) |
| :--- | :--- | :--- |
| **Ownership** | Centrally governed by security/platform team | Owned and customized by the local repository |
| **Mutability** | Read-only; central `BLOCK` rules cannot be weakened | Editable locally under `.sker/rules/` |
| **Updates** | Synced via `sker sync` / `sker compile --update-lock` | One-time import; re-import with `--on-conflict skip\|rename\|overwrite` |
| **Best For** | Org-wide compliance baselines & mandatory redlines | Starting templates, team-specific rules, or local customization |

### Importing from a Local Directory or HTTPS Archive
```bash
# Import a pack (or 'all') from a local playbook directory
sker rule template import all --from ../org-playbook --dry-run
sker rule template import go --from ../org-playbook --only go.no-http-default-get

# Import from a remote HTTPS playbook archive (verified via rustls + RemoteSyncer)
sker rule template import all --from https://playbooks.example.com/baseline.tar.gz
```

---

## 4. Publishing a Community or Enterprise Playbook

A shareable Sker playbook is a standard repository or `.tar.gz` archive containing:
- `.sker/sker.yaml` (`schema_version: sker.playbook/v1`) listing the exported rule files
- `.sker/rules/*.yaml` (`schema_version: sker.entry/v1`)
- `.sker/fixtures/**` (mandatory positive and negative fixtures for every deterministic rule)

Validate your playbook before publishing:
```bash
sker compile --repo .
sker doctor --repo .
```
