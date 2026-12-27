// A store upload that is refused must fail the release. The upload tool can print an
// error and exit 0, and the key check used to be allowed to fail, so a release once
// finished green with nothing delivered.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, writeFileSync, chmodSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('./fail-on-reported-error.sh', import.meta.url));
const workflow = readFileSync(
  new URL('../../.github/workflows/mobile-release.yml', import.meta.url),
  'utf8'
);

/** Runs the wrapper around a shell snippet and returns its status and output. */
const run = (snippet, { expect, env } = {}) => {
  const args = [script, ...(expect ? ['--expect', expect] : []), 'bash', '-c', snippet];
  const result = spawnSync('bash', args, { encoding: 'utf8', env: { ...process.env, ...env } });
  return { status: result.status, output: result.stdout + result.stderr };
};

/** The pattern the release workflow passes, read from the workflow itself. */
const SUCCESS = /--expect '([^']+)'/.exec(workflow)?.[1] ?? 'missing';

/** What the upload tool prints, shortened: an accepted upload and a refused one. */
const ACCEPTED = [
  "Running altool at path '/Applications/Xcode.app/Contents/SharedFrameworks/altool'...",
  '2026-01-01 10:00:00.000  INFO: [ContentDelivery.Uploader.1] ',
  '==========================================',
  'UPLOAD SUCCEEDED with no errors, 1 warning',
  'Delivery UUID: 00000000-0000-0000-0000-000000000000',
  '==========================================',
  '2026-01-01 10:00:00.000  WARN: [altool.1] SDK version issue.',
  "No errors, 1 warnings, uploading archive at 'app.ipa'.",
];
const REFUSED = [
  "Running altool at path '/Applications/Xcode.app/Contents/SharedFrameworks/altool'...",
  '2026-01-01 10:00:00.000 ERROR: [altool.1] Failed to determine the Apple ID. (403) (12)',
];
const print = (lines) => `cat <<"OUT"\n${lines.join('\n')}\nOUT`;

/** The text of one named step, up to the next step. */
export const stepText = (text, name) => {
  const start = text.indexOf(`- name: ${name}`);
  if (start === -1) return '';
  const next = text.indexOf('\n      - ', start + 1);
  return next === -1 ? text.slice(start) : text.slice(start, next);
};

test('a clean run passes and its output is passed through', () => {
  const { status, output } = run('echo "UPLOAD SUCCEEDED with no errors"');
  assert.equal(status, 0);
  assert.match(output, /UPLOAD SUCCEEDED/);
});

test('an error line with exit 0 fails', () => {
  const { status, output } = run(
    'echo "2026-01-01 10:00:00.000 ERROR: [altool.1] request refused. (403)"; exit 0'
  );
  assert.equal(status, 1);
  assert.match(output, /request refused/);
});

test('the older error format with exit 0 fails', () => {
  assert.equal(run('echo "*** Error: Unable to upload archive."; exit 0').status, 1);
});

test('an error printed on stderr with exit 0 fails', () => {
  assert.equal(run('echo "ERROR: refused" >&2; exit 0').status, 1);
});

test('a failing command keeps its own status', () => {
  assert.equal(run('exit 7').status, 7);
});

test('the word error inside ordinary text does not fail', () => {
  assert.equal(run('echo "No errors uploading app.ipa"; echo "TERROR: not a level"').status, 0);
});

test('what the tool prints for an accepted upload passes the release check', () => {
  assert.equal(run(print(ACCEPTED), { expect: SUCCESS }).status, 0);
});

test('what the tool prints for a refused upload fails the release check', () => {
  assert.equal(run(print(REFUSED), { expect: SUCCESS }).status, 1);
  assert.equal(run(print(REFUSED)).status, 1);
});

test('an upload that prints nothing recognisable fails the release check', () => {
  assert.equal(run('echo "Running altool"', { expect: SUCCESS }).status, 1);
  assert.equal(run('echo "the UPLOAD SUCCEEDED line is absent"', { expect: SUCCESS }).status, 1);
});

test('with an expected line, a run that prints it passes', () => {
  assert.equal(run('echo "DONE ok"', { expect: '^DONE' }).status, 0);
});

test('with an expected line, a quiet exit 0 fails', () => {
  const { status, output } = run('echo "something unrecognised"', { expect: '^DONE' });
  assert.equal(status, 1);
  assert.match(output, /did not report success/);
});

test('with an expected line, an error still fails even next to a success line', () => {
  assert.equal(run('echo "DONE ok"; echo "ERROR: refused"', { expect: '^DONE' }).status, 1);
});

test('the command is not run when the output cannot be captured', () => {
  const marker = join(mkdtempSync(join(tmpdir(), 'upload-result-')), 'ran');
  const { status, output } = run(`touch "${marker}"`, {
    env: { TMPDIR: '/nonexistent-dir-for-test' },
  });
  assert.equal(status, 1);
  assert.match(output, /could not be captured/);
  assert.throws(() => readFileSync(marker));
});

test('a capture that fails part way fails the run', () => {
  const bin = mkdtempSync(join(tmpdir(), 'upload-result-bin-'));
  writeFileSync(join(bin, 'tee'), '#!/bin/sh\ncat >/dev/null\nexit 1\n');
  chmodSync(join(bin, 'tee'), 0o755);
  const { status, output } = run('echo "UPLOAD SUCCEEDED"', {
    env: { PATH: `${bin}:${process.env.PATH}` },
  });
  assert.equal(status, 1);
  assert.match(output, /could not be captured/);
});

test('output that cannot be read back fails the run', () => {
  const dir = mkdtempSync(join(tmpdir(), 'upload-result-tmp-'));
  // Wait until the output has been written before removing it, so the removal
  // cannot run ahead of the capture.
  const snippet = [
    'echo "UPLOAD SUCCEEDED"',
    `for _ in $(seq 1 200); do [ -n "$(cat "${dir}"/* 2>/dev/null)" ] && break; sleep 0.05; done`,
    `rm -f "${dir}"/*`,
  ].join('; ');
  const { status, output } = run(snippet, { env: { TMPDIR: dir } });
  assert.equal(status, 1);
  assert.match(output, /could not be read/);
});

test('--expect without a pattern is a usage error', () => {
  assert.equal(spawnSync('bash', [script, '--expect'], { encoding: 'utf8' }).status, 2);
});

test('no command is a usage error', () => {
  assert.equal(spawnSync('bash', [script], { encoding: 'utf8' }).status, 2);
});

test('the TestFlight upload runs through the check', () => {
  const step = stepText(workflow, 'Upload to TestFlight (tag pushes only)');
  assert.match(
    step,
    /bash scripts\/ci\/fail-on-reported-error\.sh --expect '\^UPLOAD SUCCEEDED' \\\n\s+xcrun altool --upload-app/
  );
  assert.equal((step.match(/altool --upload-app/g) ?? []).length, 1);
});

test('the key check is not allowed to fail quietly', () => {
  const step = stepText(workflow, 'Check the App Store Connect key');
  assert.notEqual(step, '');
  assert.doesNotMatch(step, /continue-on-error/);
});

test('stepText finds a tolerated failure in a fixture', () => {
  const fixture =
    '      - name: Check the App Store Connect key\n        continue-on-error: true\n        run: x\n      - name: Next\n        run: y\n';
  assert.match(stepText(fixture, 'Check the App Store Connect key'), /continue-on-error/);
  assert.doesNotMatch(stepText(fixture, 'Next'), /continue-on-error/);
});
