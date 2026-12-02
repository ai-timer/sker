**English** | [简体中文](zh-CN/ci-and-audit.md)

# CI Recomputation & Human-Agent Hybrid Audit (CI & Audit)

Modern repositories receive Pull Requests from both human engineers and AI coding agents. Sker combines **authoritative CI recomputation** with a **human-agent hybrid adjudication model** to balance developer velocity with security redlines.

---

## 1. Core Security Philosophy: CI Is the Sole Authority

- **L1/L2 (Local Retrieval & Hooks) are untrusted efficiency layers**: Local code, Git trees, and client verdicts can be bypassed or spoofed.
- **L3 (GitHub Action) is the non-bypassable authoritative gate**:
  - CI never trusts locally uploaded scan results;
  - After checkout, the official Action uses an isolated `sker` binary to **recompute the Git diff** and **independently run full AST analysis** against authoritative playbooks;
  - Uploaded `.sker/credential.json` files are treated as auditable evidence and verified cryptographically.

---

## 2. GitHub Composite Action Setup

Create `.github/workflows/sker-governance.yml`:

```yaml
name: Sker Governance Gate

on:
  pull_request:
    branches: [main, master]

permissions:
  contents: read
  pull-requests: write   # Idempotent compliance matrix comments
  issues: write
  security-events: write # Upload SARIF to GitHub Security

jobs:
  sker-gate:
    runs-on: ubuntu-latest
    steps:
      - name: Checkout repository
        uses: actions/checkout@v4
        with:
          fetch-depth: 0 # Required for accurate incremental diff

      - name: Run Sker PR Governance Action
        uses: ai-timer/sker/action@v0.2.1
        with:
          sker-path: sker
          sarif-file: sker-results.sarif
          report-file: sker-check-report.json
          protected-agent-label: agent-authored
          # Optional: Ledger telemetry reporting
          # ledger-url: ${{ secrets.SKER_LEDGER_URL }}
          # ledger-token: ${{ secrets.SKER_LEDGER_TOKEN }}
```

---

## 3. Human-Agent Hybrid PR Adjudication Model

Internal action scripts (`classify-pr.sh` and `verify-pr.sh`) classify each PR as Human or Agent:

```mermaid
flowchart TD
    PR["Pull Request Event"] --> B{"Agent evidence present?<br/>1. Protected label: agent-authored<br/>2. Contains .sker/credential.json<br/>3. PR declares Sker-Actor: agent<br/>4. Git commit has Co-authored-by: or Sker-Agent:"}
    B -- "Yes" --> AGENT["Classified: Agent PR"]
    B -- "No" --> HUMAN["Classified: Human PR"]

    AGENT --> G1{"Sker Check Exit Code"}
    HUMAN --> G2{"Sker Check Exit Code"}

    G1 -- "0 (Passed)" --> V["Verify BLAKE3 credential & diff binding"]
    G1 -- "1 (Deterministic Block / Escalate)" --> BLOCK1["Block Merge"]
    G1 -- "2 (Pending Semantic / Incomplete)" --> BLOCK2["Block Merge (Missing attestation)"]

    V -- "Valid" --> PASS1["Pass"]
    V -- "Invalid / Tampered / Escalated" --> BLOCK3["Block Merge (Credential invalid)"]

    G2 -- "0 (Passed)" --> PASS2["Pass"]
    G2 -- "1 (Deterministic Block)" --> BLOCK4["Block Merge"]
    G2 -- "2 (Pending Semantic)" --> PASS3["Fail-Open Pass (Human informed decision)"]
```

### Exit Code Adjudication Matrix

| Exit Code | Meaning | Human PR Verdict | Agent PR Verdict |
| :---: | :--- | :---: | :---: |
| **0** | **Passed**: Compliant | Pass | Pass after BLAKE3 credential verification |
| **1** | **Blocked**: Deterministic `BLOCK` rule matched | **Block** | **Block** |
| **2** | **Incomplete**: High-risk semantic review or unsupported scope | **Fail-Open Pass** | **Block** (requires explicit attestation) |

---

## 4. SARIF & GitHub Code Scanning

The Action runs:
```bash
sker check --ci --sarif sker-results.sarif --json sker-check-report.json
```

When GitHub Advanced Security is enabled, `sker-results.sarif` surfaces inline annotations in PR **Files changed** and **Security → Code scanning alerts**.

---

## 5. Idempotent PR Compliance Matrix

The Action posts or updates a single comment marked with `<!-- sker-compliance-matrix -->`:
- **Execution Summary**: Status, changed line count, duration;
- **Matched Rules**: Rule ID, severity, file/line location, and alternatives;
- **Semantic Review Card**: Highlights `code_signals` snippets for human reviewers;
- **Idempotent Updates**: Subsequent pushes update the existing comment in place.
