// Runs the real steps of promotion-guard.yml against a stub `gh`.
//
// main takes changes from dev and only from dev. The job named "Only dev may merge into
// main" is a required check on main, so each case below is a pull request the job must
// refuse or allow, and a change that quietly drops one of those decisions turns this red.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync, chmodSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { parse } from 'yaml';

const workflow = parse(readFileSync('.github/workflows/promotion-guard.yml', 'utf8'));
const stepOf = (job, name) => workflow.jobs[job].steps.find((s) => s.name === name).run;

const headCheck = stepOf('guard', 'Check the head branch');
const ancestry = stepOf('guard', 'dev must contain main');
const retarget = stepOf('retarget', 'Move bot pull requests from main to dev');

// Every call is logged. Reads answer from the environment; writing a status can be made to
// fail, which is what a read-only token does.
const STUB = `#!/bin/bash
echo "gh $*" >> "$STUB_DIR/calls"
case "$*" in
  *"/statuses/"*) exit "\${STUB_POST_EXIT:-0}" ;;
  *"/commits/dev"*) echo devsha ;;
  *"/commits/main"*) echo mainsha ;;
  *"/compare/"*) echo "\${STUB_AHEAD:-0}" ;;
  "pr list"*) printf '%s' "\${STUB_PRS:-}" ;;
  "pr edit \${STUB_EDIT_FAILS:-none} "*) exit 1 ;;
esac
`;

function run(script, env) {
  const dir = mkdtempSync(path.join(tmpdir(), 'promotion-guard-'));
  writeFileSync(path.join(dir, 'gh'), STUB);
  chmodSync(path.join(dir, 'gh'), 0o755);
  const result = spawnSync('bash', ['-c', script], {
    encoding: 'utf8',
    env: {
      PATH: `${dir}:${process.env.PATH}`,
      STUB_DIR: dir,
      BASE_REPO: 'org/repo',
      HEAD_REPO: 'org/repo',
      HEAD_SHA: 'headsha',
      IS_BOT: 'false',
      LABELS: '',
      ...env,
    },
  });
  const log = path.join(dir, 'calls');
  const calls = existsSync(log) ? readFileSync(log, 'utf8').trim().split('\n') : [];
  return { status: result.status, out: result.stdout + result.stderr, calls };
}

test('the guard runs on pull requests into main without a privileged trigger', () => {
  assert.deepEqual(workflow.on.pull_request.branches, ['main']);
  assert.equal(workflow.on.pull_request_target, undefined);
  for (const type of ['opened', 'reopened', 'synchronize', 'edited', 'labeled', 'unlabeled']) {
    assert.ok(workflow.on.pull_request.types.includes(type), `missing type ${type}`);
  }
  // The required check on main is this exact name.
  assert.equal(workflow.jobs.guard.name, 'Only dev may merge into main');
  assert.equal(workflow.jobs.guard.if, "github.event_name == 'pull_request'");
});

test('no job checks out or runs repository code, and only retargeting may edit pull requests', () => {
  assert.deepEqual(workflow.permissions, { contents: 'read' });
  for (const [name, job] of Object.entries(workflow.jobs)) {
    for (const step of job.steps) {
      assert.equal(step.uses, undefined, `${name} uses an action: ${step.uses}`);
    }
    if (name !== 'retarget') {
      assert.equal(job.permissions['pull-requests'], undefined, `${name} can edit pull requests`);
    }
  }
  assert.doesNotMatch(workflow.jobs.retarget.if, /pull_request/);
});

test('a promotion from dev is allowed', () => {
  assert.equal(run(headCheck, { HEAD_REF: 'dev' }).status, 0);
});

test('a branch other than dev is refused', () => {
  const result = run(headCheck, { HEAD_REF: 'feature/x' });
  assert.equal(result.status, 1);
  assert.match(result.out, /main only accepts merges from dev/);
});

test('a fork branch is refused even when it is named dev', () => {
  const result = run(headCheck, { HEAD_REF: 'dev', HEAD_REPO: 'someone/repo' });
  assert.equal(result.status, 1);
  assert.match(result.out, /fork branch/);
});

test('the main-direct label lets a human pull request through', () => {
  assert.equal(run(headCheck, { HEAD_REF: 'hotfix', LABELS: 'bug,main-direct' }).status, 0);
  // A label that merely contains the name is not the label.
  assert.equal(run(headCheck, { HEAD_REF: 'hotfix', LABELS: 'not-main-direct' }).status, 1);
});

test('the main-direct label does not let a bot pull request through', () => {
  const result = run(headCheck, {
    HEAD_REF: 'dependabot/x',
    IS_BOT: 'true',
    LABELS: 'main-direct',
  });
  assert.equal(result.status, 1);
  assert.match(result.out, /bot pull request/);
});

test('a promotion passes when dev has every commit on main', () => {
  const result = run(ancestry, { HEAD_REF: 'dev', STUB_AHEAD: '0' });
  assert.equal(result.status, 0);
  assert.ok(
    result.calls.some((c) => c.includes('/statuses/headsha') && c.includes('state=success'))
  );
});

test('a promotion fails when main has commits dev lacks', () => {
  const result = run(ancestry, { HEAD_REF: 'dev', STUB_AHEAD: '2' });
  assert.equal(result.status, 1);
  assert.match(result.out, /dev is missing 2 commit\(s\)/);
  assert.ok(result.calls.some((c) => c.includes('state=failure')));
});

test('a promotion still fails on missing commits when the status cannot be written', () => {
  const result = run(ancestry, { HEAD_REF: 'dev', STUB_AHEAD: '1', STUB_POST_EXIT: '1' });
  assert.equal(result.status, 1);
});

test('the ancestry rule does not apply to other heads or to main-direct', () => {
  const other = run(ancestry, { HEAD_REF: 'feature/x', STUB_AHEAD: '5' });
  assert.equal(other.status, 0);
  assert.ok(!other.calls.some((c) => c.includes('/compare/')));

  const exempt = run(ancestry, { HEAD_REF: 'dev', LABELS: 'main-direct', STUB_AHEAD: '5' });
  assert.equal(exempt.status, 0);

  // A read-only token cannot write the status; that alone must not fail the step.
  const readOnly = run(ancestry, { HEAD_REF: 'dependabot/x', STUB_POST_EXIT: '1' });
  assert.equal(readOnly.status, 0);
  assert.match(readOnly.out, /Could not write/);
});

test('bot pull requests open against main are moved to dev', () => {
  const result = run(retarget, { STUB_PRS: '12\n34\n' });
  assert.equal(result.status, 0);
  const list = result.calls.find((c) => c.startsWith('gh pr list'));
  assert.match(list, /--base main/);
  assert.match(list, /\.author\.is_bot and \(\.isCrossRepository \| not\)/);
  for (const number of ['12', '34']) {
    assert.ok(result.calls.includes(`gh pr edit ${number} --repo org/repo --base dev`));
    assert.ok(result.calls.some((c) => c.startsWith(`gh pr comment ${number} `)));
  }
});

test('a pull request that cannot be moved does not stop the ones after it', () => {
  const result = run(retarget, { STUB_PRS: '12\n34\n', STUB_EDIT_FAILS: '12' });
  assert.equal(result.status, 1);
  assert.match(result.out, /Could not retarget: #12/);
  assert.ok(!result.calls.some((c) => c.startsWith('gh pr comment 12 ')));
  assert.ok(result.calls.includes('gh pr edit 34 --repo org/repo --base dev'));
  assert.ok(result.calls.some((c) => c.startsWith('gh pr comment 34 ')));
});

test('nothing is edited when no bot pull request is open against main', () => {
  const result = run(retarget, { STUB_PRS: '' });
  assert.equal(result.status, 0);
  assert.ok(!result.calls.some((c) => c.startsWith('gh pr edit')));
});
