## Summary

<!-- Briefly describe the problem solved or feature added by this PR -->

## Type of Change

- [ ] Feature (new capability or enhancement)
- [ ] Bug fix (non-breaking change that fixes an issue)
- [ ] Documentation (docs, examples, or templates)
- [ ] Playbook / Rule update (rule definitions or fixtures)
- [ ] CI / Build tooling (workflows, scripts, or packaging)

## Sker Compliance & Agent Declaration

- [ ] **Authoring mode**:
  - [ ] Human-only (`Sker-Actor: human-only`)
  - [ ] Agent-assisted (`Sker-Actor: agent`), with bound execution credentials in `.sker/credential.json`
- [ ] **Local compliance gate**: `sker check` passed with zero `BLOCK` findings
- [ ] **Sensitive boundary review**: Manually reviewed any changes touching security boundaries, signing, or credential validation
- [ ] **Rules & fixtures**: Added positive and negative fixtures and verified `sker compile` if rules changed

## Verification

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `bash action/scripts/test-action.sh && bash action/scripts/test-cli-contract.sh`
- [ ] `cargo tree -i openssl-sys` (zero hits)
- [ ] `./target/release/sker check --ci --repo .`
