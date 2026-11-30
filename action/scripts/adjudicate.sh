#!/usr/bin/env bash
set -euo pipefail

repo="${GITHUB_REPOSITORY:-}"
event_path="${GITHUB_EVENT_PATH:-${GH_EVENT_PATH:-}}"
report="${INPUT_REPORT_FILE:-sker-check-report.json}"
adjudications="${SKER_ADJUDICATIONS_FILE:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/sker-adjudications.json}"
pr_context="${SKER_PR_CONTEXT_FILE:-${RUNNER_TEMP:-${TMPDIR:-/tmp}}/sker-pr-context.json}"

node - "$repo" "$event_path" "$report" "$adjudications" "$pr_context" <<'NODE'
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const [repo, eventPath, reportPath, adjudicationsPath, contextPath] = process.argv.slice(2);
const event = JSON.parse(fs.readFileSync(eventPath, 'utf8'));
const eventPr = event.pull_request;
const prNumber = Number(eventPr?.number || event.issue?.number);
const sha = value => typeof value === 'string' && /^[0-9a-f]{40}$/.test(value);
const readJson = file => JSON.parse(fs.readFileSync(file, 'utf8'));

let context;
if (repo && Number.isInteger(prNumber) && prNumber > 0 && sha(eventPr?.head?.sha) && eventPr?.user?.login) {
  context = {
    pr_number: prNumber,
    head_sha: eventPr.head.sha,
    author_login: eventPr.user.login,
    repository: repo,
  };
}

function writeJson(file, value) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const temporary = `${file}.${process.pid}.tmp`;
  fs.writeFileSync(temporary, `${JSON.stringify(value, null, 2)}\n`);
  fs.renameSync(temporary, file);
}

function api(endpoint) {
  return JSON.parse(execFileSync('gh', ['api', endpoint], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }));
}

function apiPages(endpoint) {
  const pages = JSON.parse(execFileSync('gh', ['api', '--paginate', '--slurp', endpoint], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] }));
  return Array.isArray(pages) && pages.length && Array.isArray(pages[0]) ? pages.flat() : pages;
}

function apiOptional(endpoint) {
  try {
    return api(endpoint);
  } catch (error) {
    const detail = `${error.stderr || ''}\n${error.stdout || ''}`;
    if (/\b404\b/.test(detail)) return null;
    throw error;
  }
}

function timelineCommitId(comment, timeline) {
  const candidates = timeline.filter(item => item.event === 'commented' && (
    String(item.id) === String(comment.id) ||
    ((item.user?.id || item.actor?.id) === comment.user?.id &&
      item.body === comment.body && item.created_at === comment.created_at)
  ));
  const commits = new Set(candidates.map(item => item.commit_id).filter(sha));
  return commits.size === 1 ? [...commits][0] : null;
}

function normalizeFindingPath(value) {
  if (typeof value !== 'string' || !value) return null;
  const normalized = value.replaceAll('\\', '/').replace(/^\.\//, '');
  if (normalized.startsWith('/') || normalized.split('/').includes('..')) return null;
  return normalized;
}

function codeownerRegex(pattern) {
  let anchored = pattern.startsWith('/');
  if (anchored) pattern = pattern.slice(1);
  const directory = pattern.endsWith('/');
  if (directory) pattern = pattern.slice(0, -1);
  const hasSlash = pattern.includes('/');
  let source = '';
  for (let i = 0; i < pattern.length; i += 1) {
    const char = pattern[i];
    if (char === '\\' && i + 1 < pattern.length) {
      source += pattern[i + 1].replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
      i += 1;
    } else if (char === '*') {
      if (pattern[i + 1] === '*') {
        while (pattern[i + 1] === '*') i += 1;
        if (pattern[i + 1] === '/') {
          source += '(?:.*/)?';
          i += 1;
        } else {
          source += '.*';
        }
      } else {
        source += '[^/]*';
      }
    } else if (char === '?') {
      source += '[^/]';
    } else {
      source += char.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    }
  }
  return new RegExp(`${anchored || hasSlash ? '^' : '(?:^|/)'}${source}${directory ? '(?:/.*)?$' : '$'}`);
}

function parseCodeowners(text) {
  const entries = [];
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line || line.startsWith('#')) continue;
    const match = line.match(/^(\S+)\s+(.+)$/);
    if (!match) continue;
    const negated = match[1].startsWith('!');
    const pattern = negated ? match[1].slice(1) : match[1];
    try {
      entries.push({ negated, regex: codeownerRegex(pattern), owners: match[2].trim().split(/\s+/) });
    } catch {}
  }
  return entries;
}

let codeowners;
function loadCodeowners(baseSha) {
  if (codeowners !== undefined) return codeowners;
  codeowners = [];
  for (const location of ['.github/CODEOWNERS', 'CODEOWNERS', 'docs/CODEOWNERS']) {
    const response = apiOptional(`repos/${repo}/contents/${location}?ref=${encodeURIComponent(baseSha)}`);
    if (!response) continue;
    if (response.encoding === 'base64' && typeof response.content === 'string') {
      codeowners = parseCodeowners(Buffer.from(response.content, 'base64').toString('utf8'));
      return codeowners;
    }
  }
  return codeowners;
}

function ownerMatches(owner, login) {
  const normalized = owner.toLowerCase();
  if (normalized === `@${login.toLowerCase()}`) return true;
  const team = normalized.match(/^@([^/]+)\/([^/]+)$/);
  if (!team || team[1].toLowerCase() !== repo.split('/')[0].toLowerCase()) return false;
  const membership = apiOptional(`orgs/${team[1]}/teams/${team[2]}/memberships/${encodeURIComponent(login)}`);
  return membership?.state === 'active';
}

function isCodeOwner(login, paths, baseSha) {
  if (!paths.length || paths.some(value => !normalizeFindingPath(value))) return false;
  const entries = loadCodeowners(baseSha);
  return paths.every(value => {
    const normalized = normalizeFindingPath(value);
    let decision = null;
    for (const entry of entries) if (entry.regex.test(normalized)) decision = entry;
    return decision && !decision.negated && decision.owners.some(owner => ownerMatches(owner, login));
  });
}

let adjudications = [];
try {
  if (!repo || !Number.isInteger(prNumber) || prNumber <= 0 || !eventPr || !context) throw new Error('pull request context is unavailable');
  const report = readJson(reportPath);
  if (!Array.isArray(report.findings)) throw new Error('CheckReport findings are unavailable');
  const findings = report.findings;
  if (findings.some(finding => finding.track === 'semantic' && finding.disposition === 'pending_semantic')) {
    const pr = api(`repos/${repo}/pulls/${prNumber}`);
    if (!sha(pr.head?.sha) || !pr.user?.login || !sha(pr.base?.sha)) throw new Error('platform PR facts are incomplete');
    context = { pr_number: prNumber, head_sha: pr.head.sha, author_login: pr.user.login, repository: repo };
    const comments = apiPages(`repos/${repo}/issues/${prNumber}/comments?per_page=100`);
    const timeline = apiPages(`repos/${repo}/issues/${prNumber}/timeline?per_page=100`);
    for (const comment of comments) {
      const match = String(comment.body || '').trim().match(/^\/sker approve-escalate[ \t]+([^\s]{1,128})[ \t]*$/);
      if (!match || comment.user?.type !== 'User' || !Number.isInteger(comment.user?.id) || comment.user.id <= 0) continue;
      const login = comment.user.login;
      if (!login || login.toLowerCase() === pr.user.login.toLowerCase() || comment.user.id === pr.user.id) continue;
      const approvedHead = timelineCommitId(comment, timeline);
      if (!approvedHead || approvedHead !== pr.head.sha) continue;
      const permission = apiOptional(`repos/${repo}/collaborators/${encodeURIComponent(login)}/permission`)?.permission;
      let approverPermission = permission === 'write' ? 'write' : ['maintain', 'admin'].includes(permission) ? 'maintain' : null;
      if (!approverPermission) {
        const paths = [...new Set(findings.filter(finding => finding.rule_id === match[1]).map(finding => finding.path))];
        if (isCodeOwner(login, paths, pr.base.sha)) approverPermission = 'codeowner';
      }
      if (!approverPermission || !Number.isInteger(comment.id) || comment.id <= 0 || !comment.created_at || Number.isNaN(Date.parse(comment.created_at))) continue;
      adjudications.push({
        rule_id: match[1],
        approver_login: login,
        approver_id: comment.user.id,
        approver_permission: approverPermission,
        head_sha: pr.head.sha,
        pr_number: prNumber,
        comment_id: comment.id,
        approved_at: new Date(comment.created_at).toISOString(),
      });
    }
  }
} catch (error) {
  console.error(`::warning::Escalation adjudications could not be verified: ${error.message}`);
  adjudications = [];
}

if (!context) {
  console.error('::error::Pull request context is unavailable; no adjudications were accepted.');
  process.exit(1);
}
writeJson(adjudicationsPath, adjudications);
writeJson(contextPath, context);
if (process.env.GITHUB_OUTPUT && adjudications.length) {
  fs.appendFileSync(process.env.GITHUB_OUTPUT, `adjudications_file=${adjudicationsPath}\npr_context_file=${contextPath}\n`);
}
NODE
