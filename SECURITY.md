# Security Policy

## Reporting a Vulnerability

If you discover a potential security vulnerability in Sker, please **do not** open a public GitHub Issue.

Instead, report it privately via:
- **GitHub Private Vulnerability Reporting**: Open a draft advisory on the [Security Advisories](https://github.com/ai-timer/sker/security/advisories) page;
- **Maintainer Email**: `security@ai-timer.org`.

Please include steps to reproduce, a proof-of-concept (PoC) if available, and the potential impact. Maintainers will acknowledge and respond within 48 hours.

---

## Security Model & Trust Boundaries

Sker's layered defense architecture explicitly separates local efficiency from authoritative enforcement:

### 1. Separation of Efficiency Layer and Authoritative Layer
- **L1 (Consult Retrieval) and L2 (Agent Hooks / MCP) are untrusted local efficiency layers**: They give developers and agents fast feedback and save context, but run in untrusted client environments.
- **L3 (CI Recomputation) is the sole authoritative enforcement gate**:
  - CI never trusts locally generated pass/fail verdicts;
  - CI independently checks out code, loads signed authoritative playbooks, extracts the Git diff, and recomputes AST rules;
  - Submitted `.sker/credential.json` files are verified cryptographically for diff binding and semantic declarations, blocking immediately on mismatch.

### 2. Playbook Anti-Poisoning Defense
- Changes to centralized playbooks and `BLOCK` rules require two-person review / `CODEOWNERS` protection;
- Every deterministic rule must ship with both positive and negative fixtures verified by `sker compile` to prevent overly broad false positives or intentionally bypassed rules.
