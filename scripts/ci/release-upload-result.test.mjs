// A store upload that is refused must fail the release. The upload tool can print an
// error and exit 0, and the key check used to be allowed to fail, so a release once
// finished green with nothing delivered.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('./fail-on-reported-error.sh', import.meta.url));
const workflow = readFileSync(
  new URL('../../.github/workflows/mobile-release.yml', import.meta.url),
  'utf8'
);

/** Runs the wrapper around a shell snippet and returns its status and output. */
const run = (snippet) => {
  const result = spawnSync('bash', [script, 'bash', '-c', snippet], { encoding: 'utf8' });
  return { status: result.status, output: result.stdout + result.stderr };
};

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

test('no command is a usage error', () => {
  assert.equal(spawnSync('bash', [script], { encoding: 'utf8' }).status, 2);
});

test('the TestFlight upload runs through the check', () => {
  const step = stepText(workflow, 'Upload to TestFlight (tag pushes only)');
  assert.match(
    step,
    /bash scripts\/ci\/fail-on-reported-error\.sh \\\n\s+xcrun altool --upload-app/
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
