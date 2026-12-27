// The release jobs build on hosted runners whose defaults change without notice. These
// pin the two that have already broken a release: the Java release the Android build
// runs on, and a macOS image that still exists.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = (name) =>
  readFileSync(new URL(`../../.github/workflows/${name}`, import.meta.url), 'utf8');

/** The text of one job, from its key to the next job key (or the end of the file). */
export const jobText = (workflow, job) => {
  const start = workflow.search(new RegExp(`^  ${job}:\\s*$`, 'm'));
  if (start === -1) return '';
  const rest = workflow.slice(start + 1);
  const next = rest.search(/^ {2}[A-Za-z0-9_-]+:\s*$/m);
  return next === -1 ? rest : rest.slice(0, next);
};

/** True when the job sets Java 17 with a SHA-pinned setup step before it calls Gradle. */
export const setsJavaBeforeGradle = (job) => {
  const setup = job.search(
    /uses: actions\/setup-java@[0-9a-f]{40}\b[^\n]*\n\s+with:\n(?:\s+[a-z-]+: [^\n]+\n)*?\s+java-version: '?17'?\s*\n/
  );
  const gradle = job.indexOf('./gradlew');
  return setup !== -1 && gradle !== -1 && setup < gradle;
};

const job = (steps) =>
  `jobs:\n  android:\n    runs-on: ubuntu-latest\n    steps:\n${steps}\n  ios:\n    runs-on: macos-15\n`;
const SETUP = `      - uses: actions/setup-java@${'a'.repeat(40)} # v6\n        with:\n          distribution: zulu\n          java-version: '17'\n`;
const BUILD = `      - run: ./gradlew bundleRelease\n`;

test('the Android release job sets Java before it builds', () => {
  assert.equal(setsJavaBeforeGradle(jobText(read('mobile-release.yml'), 'android')), true);
});

test('a job that inherits the runner Java is caught', () => {
  assert.equal(setsJavaBeforeGradle(jobText(job(BUILD), 'android')), false);
});

test('Java set after the build, by tag, at another release or in another job is caught', () => {
  assert.equal(setsJavaBeforeGradle(jobText(job(BUILD + SETUP), 'android')), false);
  assert.equal(
    setsJavaBeforeGradle(jobText(job(SETUP.replace(/@a+/, '@v6') + BUILD), 'android')),
    false
  );
  assert.equal(
    setsJavaBeforeGradle(jobText(job(SETUP.replace("'17'", "'21'") + BUILD), 'android')),
    false
  );
  assert.equal(
    setsJavaBeforeGradle(jobText(`${job(BUILD)}    steps:\n${SETUP}`, 'android')),
    false
  );
});

test('a correctly set job passes', () => {
  assert.equal(setsJavaBeforeGradle(jobText(job(SETUP + BUILD), 'android')), true);
});

test('no release job asks for the retired macOS image', () => {
  for (const name of ['desktop-release.yml', 'mobile-release.yml']) {
    assert.doesNotMatch(read(name), /runs-on:\s*macos-14\b/, name);
  }
});
