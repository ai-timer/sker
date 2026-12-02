#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$root/.." && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

for script in "$root"/scripts/*.sh; do bash -n "$script"; done
for script in "$root"/scripts/*.js; do node --check "$script"; done
node -e 'JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8"))' "$root/tests/classification-fixtures.json"
ruby -e 'require "yaml"; d=YAML.load_file(ARGV[0]); abort "composite action must use composite" unless d.dig("runs","using")=="composite"; abort "missing steps" unless d.dig("runs","steps").is_a?(Array)' "$root/action.yml"
node -e 'const s=JSON.parse(require("node:fs").readFileSync(process.argv[1])); if(s.version!=="2.1.0"||!Array.isArray(s.runs))process.exit(1)' "$root/tests/sarif-2.1.0.json"

cat > "$tmp/report.js" <<'NODE'
const fs = require('node:fs');
const code = Number(process.argv[2]);
const deterministic = code === 1 ? [{rule_id:'R-BLOCK',path:'src/a.rs',start_line:4,end_line:4,track:'deterministic',severity:'BLOCK',disposition:'blocked',message:'Deterministic violation',alternatives:['Use safe API']}]:[];
const findings = [...deterministic,{rule_id:'R-SEM',path:'src/a.rs',start_line:8,end_line:8,track:'semantic',severity:'WARN',disposition:'pending_semantic',message:'Review high-risk semantic behavior',alternatives:[]}];
fs.writeFileSync(process.argv[3], JSON.stringify({schema_version:'sker.check-report/v1',status:code===1?'blocked':code===2?'incomplete':'passed',bundle_sha256:'a'.repeat(64),diff_tree_hash:'b'.repeat(64),changed_line_count:3,findings,analysis:{complete:code!==2,unsupported_paths:[],warnings:[]}}));
NODE
cat > "$tmp/mock-sker" <<'MOCK'
#!/usr/bin/env bash
set -e
if [[ "$1" == "compile" ]]; then exit 0; fi
[[ "$1 $2 $3" == "check --ci --sarif" ]]
node "$REPORT_FACTORY" "$MOCK_CODE" "$MOCK_REPORT"
exit "$MOCK_CODE"
MOCK
chmod +x "$tmp/mock-sker"
mkdir -p "$tmp/bin"
cat > "$tmp/bin/b3sum" <<'B3'
#!/usr/bin/env bash
cat >/dev/null
printf '%s  -\n' "${TEST_DIGEST:-$(printf '0%.0s' {1..64})}"
B3
chmod +x "$tmp/bin/b3sum"

# Every exit-code/actor pair is exercised with a contract-shaped mock CheckReport.
while read -r code actor expected; do
  report="$tmp/report-$code-$actor.json"
  export REPORT_FACTORY="$tmp/report.js" MOCK_CODE="$code" MOCK_REPORT="$report"
  export INPUT_SKER_PATH="$tmp/mock-sker" INPUT_SARIF_FILE="$tmp/out.sarif" INPUT_REPORT_FILE="$report" GITHUB_OUTPUT="$tmp/outputs"
  bash "$root/scripts/run-check.sh"
  credential="$tmp/credential.json"
  if [[ "$actor" == agent ]]; then
    node - "$report" "$credential" <<'NODE'
const fs=require('node:fs'); const r=JSON.parse(fs.readFileSync(process.argv[2]));
fs.writeFileSync(process.argv[3],JSON.stringify({schema_version:'sker.agent-credential/v1',bundle_sha256:r.bundle_sha256,diff_tree_hash:r.diff_tree_hash,consult_trace:[],semantic_verdicts:[{rule_id:'R-SEM',state:'comply',declaration:'Reviewed'}],issuer:'local_agent',created_at:'2026-11-18T00:00:00Z',credential_blake3:'c'.repeat(64)}));
NODE
  else rm -f "$credential"; fi
  export SKER_ACTOR="$actor" SKER_EXIT_CODE="$code" INPUT_CREDENTIAL_FILE="$credential" INPUT_REPORT_FILE="$report" TEST_DIGEST="$(printf 'c%.0s' {1..64})" PATH="$tmp/bin:$PATH"
  set +e
  bash "$root/scripts/verify-pr.sh" >"$tmp/verify.out" 2>&1
  actual=$?
  set -e
  if [[ "$expected" == true && $actual -eq 0 ]]; then echo "expected $actor exit $code to block" >&2; exit 1; fi
  if [[ "$expected" == false && $actual -ne 0 ]]; then cat "$tmp/verify.out" >&2; echo "expected $actor exit $code to pass" >&2; exit 1; fi
done < <(node -e 'for(const x of require(process.argv[1]).check_matrix) console.log(x.exit_code,x.actor,x.expected_block)' "$root/tests/classification-fixtures.json")

# Invalid credentials (stale binding, absent triggered declaration, and digest tampering) fail closed.
for fault in stale missing_declaration tampered_digest; do
  report="$tmp/report-0-agent.json"
  export REPORT_FACTORY="$tmp/report.js" MOCK_CODE=0 MOCK_REPORT="$report"
  "$tmp/mock-sker" check --ci --sarif "$tmp/x.sarif" --json "$report" || true
  credential="$tmp/bad-$fault.json"
  node - "$report" "$credential" "$fault" <<'NODE'
const fs=require('node:fs');const r=JSON.parse(fs.readFileSync(process.argv[2]));const fault=process.argv[4];
const c={schema_version:'sker.agent-credential/v1',bundle_sha256:r.bundle_sha256,diff_tree_hash:r.diff_tree_hash,consult_trace:[],semantic_verdicts:[{rule_id:'R-SEM',state:'comply',declaration:'Reviewed'}],issuer:'local_agent',created_at:'2026-11-18T00:00:00Z',credential_blake3:'c'.repeat(64)};
if(fault==='stale')c.diff_tree_hash='d'.repeat(64);
if(fault==='missing_declaration')c.semantic_verdicts=[];
if(fault==='tampered_digest')c.credential_blake3='d'.repeat(64);
fs.writeFileSync(process.argv[3],JSON.stringify(c));
NODE
  export SKER_ACTOR=agent SKER_EXIT_CODE=0 INPUT_CREDENTIAL_FILE="$credential" INPUT_REPORT_FILE="$report" TEST_DIGEST="$(printf 'c%.0s' {1..64})" PATH="$tmp/bin:$PATH"
  set +e; bash "$root/scripts/verify-pr.sh" >/dev/null 2>&1; actual=$?; set -e
  [[ $actual -ne 0 ]] || { echo "$fault credential unexpectedly passed" >&2; exit 1; }
done

# PR comment contains the idempotency marker, compliance matrix, source excerpt, and semantic card.
mkdir -p "$tmp/bin"
cat > "$tmp/bin/gh" <<'GH'
#!/usr/bin/env bash
if [[ "$*" == *"comments?per_page=100"* ]]; then printf '[]'; exit 0; fi
cat > "$CAPTURE_COMMENT"
printf '{"id":1}'
GH
chmod +x "$tmp/bin/gh"
node - "$tmp/comment-report.json" <<'NODE'
const fs=require('node:fs');fs.writeFileSync(process.argv[2],JSON.stringify({schema_version:'sker.check-report/v1',status:'passed',bundle_sha256:'a'.repeat(64),diff_tree_hash:'b'.repeat(64),changed_line_count:1,findings:[{rule_id:'R-SEM',path:'action/tests/sarif-2.1.0.json',start_line:3,end_line:3,track:'semantic',severity:'WARN',disposition:'pending_semantic',message:'Review unsafe semantic path',alternatives:[]}],analysis:{complete:true,unsupported_paths:[],warnings:[]}}));
NODE
export CAPTURE_COMMENT="$tmp/comment.json" GITHUB_REPOSITORY=owner/repo GITHUB_EVENT_PATH="$tmp/event-comment.json" GH_TOKEN=fake PATH="$tmp/bin:$PATH" INPUT_REPORT_FILE="$tmp/comment-report.json"
printf '{"pull_request":{"number":12}}' > "$GITHUB_EVENT_PATH"
bash "$root/scripts/report-pr.sh"
node - "$CAPTURE_COMMENT" <<'NODE'
const fs=require('node:fs');const p=JSON.parse(fs.readFileSync(process.argv[2]));const b=p.body;
for(const s of ['<!-- sker-compliance-matrix -->','代码位置','R-SEM','高危语义自查卡片','sarif-2.1.0.json']) if(!b.includes(s)) throw Error(`comment missing ${s}`);
NODE

# An unavailable Ledger is fail-open and cannot alter the command status.
INPUT_LEDGER_URL='http://127.0.0.1:1/api/v1/events' INPUT_REPORT_FILE="$tmp/comment-report.json" bash "$root/scripts/post-ledger-event.sh"

# Human-only declarations do not suppress an Agent marker or credential evidence.
for case in label credential human; do
  ev="$tmp/event.json"; cred="$tmp/classify-credential"
  labels='[]'; body='Sker-Actor: human-only'; rm -f "$cred"
  if [[ "$case" == label ]]; then labels='[{"name":"agent-authored"}]'; fi
  if [[ "$case" == credential ]]; then touch "$cred"; fi
  if [[ "$case" == human ]]; then labels='[]'; fi
  node - "$ev" "$labels" "$body" <<'NODE'
const fs=require('node:fs');fs.writeFileSync(process.argv[2],JSON.stringify({pull_request:{labels:JSON.parse(process.argv[3]),body:process.argv[4]}}));
NODE
  export GH_EVENT_PATH="$ev" INPUT_CREDENTIAL_FILE="$cred" INPUT_AGENT_LABEL=agent-authored GITHUB_OUTPUT="$tmp/classify-out"
  bash "$root/scripts/classify-pr.sh"
  got="$(sed -n 's/^actor=//p' "$tmp/classify-out" | tail -1)"
  if [[ "$case" == human && "$got" != human ]]; then exit 1; fi
  if [[ "$case" != human && "$got" != agent ]]; then exit 1; fi
done

# Adversarial test: no agent-authored label, no credential, but commit has Co-authored-by: Codex ...
# Must classify as agent and then verify-pr.sh must block.
adv_repo="$tmp/adv-repo"
mkdir -p "$adv_repo"
git -C "$adv_repo" init -q -b main
git -C "$adv_repo" config user.email "test@example.com"
git -C "$adv_repo" config user.name "Tester"
echo "hello" > "$adv_repo/file.txt"
git -C "$adv_repo" add .
git -C "$adv_repo" commit -qm "feat: some changes

Co-authored-by: Codex <codex@openai.com>"

ev_adv="$tmp/event-adv.json"
node - "$ev_adv" <<'NODE'
const fs=require('node:fs');
fs.writeFileSync(process.argv[2], JSON.stringify({pull_request:{labels:[],body:''}}));
NODE

(
  cd "$adv_repo"
  export GH_EVENT_PATH="$ev_adv" INPUT_CREDENTIAL_FILE="$adv_repo/.sker/credential.json" INPUT_AGENT_LABEL=agent-authored GITHUB_OUTPUT="$tmp/classify-adv-out"
  bash "$root/scripts/classify-pr.sh"
)
adv_actor="$(sed -n 's/^actor=//p' "$tmp/classify-adv-out" | tail -1)"
[[ "$adv_actor" == "agent" ]] || { echo "Adversarial PR with Co-authored-by was not classified as agent (got $adv_actor)" >&2; exit 1; }

# verify-pr.sh without credential must block for this classified agent PR
set +e
SKER_ACTOR="$adv_actor" SKER_EXIT_CODE=0 INPUT_CREDENTIAL_FILE="$adv_repo/.sker/credential.json" INPUT_REPORT_FILE="$tmp/comment-report.json" bash "$root/scripts/verify-pr.sh" >/dev/null 2>&1
adv_verify_code=$?
set -e
[[ "$adv_verify_code" -ne 0 ]] || { echo "Adversarial Agent PR unexpectedly passed verify-pr.sh without credential" >&2; exit 1; }

node - "$root" "$tmp" <<'NODE'
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const [root, temporary] = process.argv.slice(2);
const suite = path.join(temporary, 'adjudications');
const bin = path.join(suite, 'bin');
fs.mkdirSync(bin, { recursive: true });
const currentSha = 'a'.repeat(40);
const staleSha = 'd'.repeat(40);
const baseSha = 'b'.repeat(40);
const mockSker = path.join(bin, 'sker');
fs.writeFileSync(mockSker, `#!/usr/bin/env node
'use strict';
const fs = require('node:fs');
const args = process.argv.slice(2);
if (args[0] === 'verify-credential' && args[1] === '--help') {
  console.log('--credential --report --adjudications --pr-context');
  process.exit(0);
}
if (args[0] !== 'verify-credential') process.exit(2);
const value = flag => {
  const index = args.indexOf(flag);
  return index < 0 ? '' : args[index + 1];
};
try {
  const credential = JSON.parse(fs.readFileSync(value('--credential'), 'utf8'));
  const report = JSON.parse(fs.readFileSync(value('--report'), 'utf8'));
  const adjudications = JSON.parse(fs.readFileSync(value('--adjudications'), 'utf8'));
  const context = JSON.parse(fs.readFileSync(value('--pr-context'), 'utf8'));
  if (!Array.isArray(adjudications) || !/^[0-9a-f]{40}$/.test(context.head_sha)) process.exit(2);
  for (const verdict of credential.semantic_verdicts) {
    if (verdict.state !== 'escalate') continue;
    const approval = adjudications.find(item => item.rule_id === verdict.rule_id);
    if (!approval) process.exit(1);
    if (approval.approver_login.toLowerCase() === context.author_login.toLowerCase()) process.exit(1);
    if (!['write', 'maintain', 'codeowner'].includes(approval.approver_permission)) process.exit(1);
    if (approval.head_sha !== context.head_sha || approval.pr_number !== context.pr_number) process.exit(1);
    if (!report.findings.some(finding => finding.rule_id === approval.rule_id)) process.exit(1);
  }
  process.exit(0);
} catch {
  process.exit(2);
}
`, { mode: 0o755 });
const mockGh = path.join(bin, 'gh');
fs.writeFileSync(mockGh, `#!/usr/bin/env node
'use strict';
const fs = require('node:fs');
const endpoint = process.argv.at(-1);
const fixture = JSON.parse(fs.readFileSync(process.env.MOCK_GH_FIXTURE, 'utf8'));
const slurp = process.argv.includes('--slurp');
if (endpoint.includes('/pulls/')) process.stdout.write(JSON.stringify(fixture.pr));
else if (endpoint.includes('/issues/') && endpoint.includes('/comments')) process.stdout.write(JSON.stringify(slurp ? [fixture.comments] : fixture.comments));
else if (endpoint.includes('/issues/') && endpoint.includes('/timeline')) process.stdout.write(JSON.stringify(slurp ? [fixture.timeline] : fixture.timeline));
else if (endpoint.includes('/collaborators/') && endpoint.endsWith('/permission')) process.stdout.write(JSON.stringify({ permission: fixture.permission }));
else if (endpoint.includes('/contents/.github/CODEOWNERS')) {
  if (fixture.codeowners === null) {
    console.error('gh: Not Found (HTTP 404)');
    process.exit(1);
  }
  process.stdout.write(JSON.stringify({ encoding: 'base64', content: Buffer.from(fixture.codeowners).toString('base64') }));
} else {
  console.error('unexpected gh endpoint: ' + endpoint);
  process.exit(1);
}
`, { mode: 0o755 });
const report = {
  schema_version: 'sker.check-report/v1', status: 'passed', bundle_sha256: 'a'.repeat(64), diff_tree_hash: 'b'.repeat(64), changed_line_count: 1,
  findings: [{ rule_id: 'R-ESC', path: 'action/scripts/verify-pr.sh', start_line: 1, end_line: 1, track: 'semantic', severity: 'BLOCK', disposition: 'pending_semantic', message: 'Human escalation required', alternatives: [] }],
  analysis: { complete: true, unsupported_paths: [], warnings: [] },
};
const credential = {
  schema_version: 'sker.agent-credential/v1', bundle_sha256: report.bundle_sha256, diff_tree_hash: report.diff_tree_hash, consult_trace: [],
  semantic_verdicts: [{ rule_id: 'R-ESC', state: 'escalate', declaration: 'Needs human approval' }], issuer: 'local_agent', created_at: '2026-11-30T10:00:00Z', credential_blake3: 'c'.repeat(64),
};
const cases = [
  { name: 'self-approval', login: 'author', id: 1, permission: 'maintain', commentSha: currentSha, count: 0, block: true },
  { name: 'insufficient-permission', login: 'reviewer', id: 2, permission: 'read', codeowners: null, commentSha: currentSha, count: 0, block: true },
  { name: 'stale-head-after-force-push', login: 'reviewer', id: 2, permission: 'write', commentSha: staleSha, count: 0, block: true },
  { name: 'valid-non-author-write', login: 'reviewer', id: 2, permission: 'write', commentSha: currentSha, count: 1, approvalPermission: 'write', block: false },
  { name: 'valid-codeowner-path', login: 'reviewer', id: 2, permission: 'read', codeowners: 'action/** @reviewer\n', commentSha: currentSha, count: 1, approvalPermission: 'codeowner', block: false },
  { name: 'codeowner-unrelated-path', login: 'reviewer', id: 2, permission: 'read', codeowners: 'crates/** @reviewer\n', commentSha: currentSha, count: 0, block: true },
  { name: 'ambiguous-command', login: 'reviewer', id: 2, permission: 'write', body: '/sker approve-escalate R-ESC please', commentSha: currentSha, count: 0, block: true },
];
for (const testCase of cases) {
  const directory = path.join(suite, testCase.name);
  fs.mkdirSync(directory, { recursive: true });
  const reportPath = path.join(directory, 'report.json');
  const credentialPath = path.join(directory, 'credential.json');
  const eventPath = path.join(directory, 'event.json');
  const fixturePath = path.join(directory, 'gh.json');
  const adjudicationsPath = path.join(directory, 'adjudications.json');
  const contextPath = path.join(directory, 'context.json');
  const outputPath = path.join(directory, 'outputs');
  const createdAt = '2026-11-30T10:00:00Z';
  const comment = { id: 100, body: testCase.body || '/sker approve-escalate R-ESC', user: { id: testCase.id, login: testCase.login, type: 'User' }, created_at: createdAt };
  fs.writeFileSync(reportPath, JSON.stringify(report));
  fs.writeFileSync(credentialPath, JSON.stringify(credential));
  fs.writeFileSync(eventPath, JSON.stringify({ pull_request: { number: 12, head: { sha: currentSha }, user: { id: 1, login: 'author' } } }));
  fs.writeFileSync(fixturePath, JSON.stringify({
    pr: { number: 12, head: { sha: currentSha }, base: { sha: baseSha }, user: { id: 1, login: 'author' } },
    comments: [comment],
    timeline: [{ id: comment.id, event: 'commented', commit_id: testCase.commentSha, user: { id: testCase.id }, body: comment.body, created_at: createdAt }],
    permission: testCase.permission,
    codeowners: testCase.codeowners === undefined ? null : testCase.codeowners,
  }));
  const env = {
    ...process.env, PATH: `${bin}:${process.env.PATH}`, GH_TOKEN: 'fake', GITHUB_REPOSITORY: 'owner/repo', GITHUB_EVENT_PATH: eventPath, GITHUB_OUTPUT: outputPath,
    INPUT_REPORT_FILE: reportPath, INPUT_SKER_PATH: mockSker, SKER_BIN: mockSker, INPUT_CREDENTIAL_FILE: credentialPath,
    SKER_ADJUDICATIONS_FILE: adjudicationsPath, SKER_PR_CONTEXT_FILE: contextPath, SKER_ACTOR: 'agent', SKER_EXIT_CODE: '0', RUNNER_TEMP: directory, MOCK_GH_FIXTURE: fixturePath,
  };
  const parsed = spawnSync('bash', [path.join(root, 'scripts/adjudicate.sh')], { env, encoding: 'utf8' });
  assert.equal(parsed.status, 0, `${testCase.name}: adjudicate failed\n${parsed.stderr}`);
  const adjudications = JSON.parse(fs.readFileSync(adjudicationsPath, 'utf8'));
  assert.equal(adjudications.length, testCase.count, `${testCase.name}: unexpected adjudication count`);
  const context = JSON.parse(fs.readFileSync(contextPath, 'utf8'));
  assert.deepEqual(context, { pr_number: 12, head_sha: currentSha, author_login: 'author', repository: 'owner/repo' });
  if (testCase.count) {
    assert.equal(adjudications[0].approver_permission, testCase.approvalPermission);
    assert.equal(adjudications[0].head_sha, currentSha);
    assert.equal(adjudications[0].approver_login, testCase.login);
  }
  const verified = spawnSync('bash', [path.join(root, 'scripts/verify-pr.sh')], { env, encoding: 'utf8' });
  assert.equal(testCase.block ? verified.status !== 0 : verified.status === 0, true, `${testCase.name}: unexpected gate result\n${verified.stdout}\n${verified.stderr}`);
  console.log(`Adjudication scenario passed: ${testCase.name}`);
}
NODE

echo "Action syntax, gate matrix, and escalation adjudication scenarios passed."
