#!/usr/bin/env node
// Unit tests for the added-line coverage gate.
//
// The failure modes worth testing are the ones that produce a plausible number
// rather than an error: a hunk header misread by one line blames the wrong line,
// a rename counted under its old path silently measures nothing, an absolute
// coverage key that fails to match makes an untested file look like an excluded
// one, and counting non-executable lines drags a documentation diff below the
// floor. Each of those gets a test, as does the pass/fail boundary itself.
//
// Run with `node --test scripts/ci/diff-coverage.test.mjs`, or as part of
// `pnpm run test:scripts` (which is what the _core CI stage runs).

import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, rmdirSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

import { evaluate, indexCoverage, lineHits, parseDiff } from './diff-coverage.mjs';

// A coverage entry whose statements are one-per-line, so the fixtures read as
// "these lines are executable, these counts are their hits".
function entry(hitsByLine) {
  const statementMap = {};
  const s = {};
  let id = 0;
  for (const [line, count] of Object.entries(hitsByLine)) {
    statementMap[id] = {
      start: { line: Number(line), column: 0 },
      end: { line: Number(line), column: 10 },
    };
    s[id] = count;
    id += 1;
  }
  return { statementMap, s };
}

describe('parseDiff', () => {
  it('numbers added lines from the hunk header', () => {
    const diff = [
      'diff --git a/src/a.ts b/src/a.ts',
      '--- a/src/a.ts',
      '+++ b/src/a.ts',
      '@@ -10,0 +11,2 @@',
      '+const a = 1;',
      '+const b = 2;',
    ].join('\n');

    assert.deepEqual(parseDiff(diff), new Map([['src/a.ts', new Set([11, 12])]]));
  });

  it('reads a single-line hunk header that omits the count', () => {
    const diff = ['+++ b/src/a.ts', '@@ -3 +3 @@', '+const a = 1;'].join('\n');

    assert.deepEqual(parseDiff(diff), new Map([['src/a.ts', new Set([3])]]));
  });

  it('does not let removed lines advance the post-image counter', () => {
    // Deletions carry no post-image line. Counting them would shift every
    // subsequent added line number in the same file.
    const diff = [
      '+++ b/src/a.ts',
      '@@ -5,2 +5,1 @@',
      '-const gone = 1;',
      '-const also = 2;',
      '+const kept = 3;',
    ].join('\n');

    assert.deepEqual(parseDiff(diff), new Map([['src/a.ts', new Set([5])]]));
  });

  it('tracks several hunks in several files', () => {
    const diff = [
      '+++ b/src/a.ts',
      '@@ -1,0 +2,1 @@',
      '+const a = 1;',
      '@@ -20,0 +30,2 @@',
      '+const b = 2;',
      '+const c = 3;',
      '+++ b/src/b.ts',
      '@@ -0,0 +1,1 @@',
      '+const d = 4;',
    ].join('\n');

    assert.deepEqual(
      parseDiff(diff),
      new Map([
        ['src/a.ts', new Set([2, 30, 31])],
        ['src/b.ts', new Set([1])],
      ])
    );
  });

  it('attributes a rename to the post-image path', () => {
    const diff = [
      'diff --git a/src/old.ts b/src/new.ts',
      '--- a/src/old.ts',
      '+++ b/src/new.ts',
      '@@ -0,0 +1,1 @@',
      '+const a = 1;',
    ].join('\n');

    assert.deepEqual(parseDiff(diff), new Map([['src/new.ts', new Set([1])]]));
  });

  it('ignores a deleted file, which has no post-image to cover', () => {
    const diff = ['--- a/src/gone.ts', '+++ /dev/null', '@@ -1,2 +0,0 @@', '-const a = 1;'].join(
      '\n'
    );

    assert.deepEqual(parseDiff(diff), new Map());
  });

  it('strips the tab-separated timestamp some diff producers append', () => {
    const diff = [
      '+++ b/src/a.ts\t2026-08-17 10:00:00.000000000 +0000',
      '@@ -0,0 +1 @@',
      '+const a = 1;',
    ].join('\n');

    assert.deepEqual(parseDiff(diff), new Map([['src/a.ts', new Set([1])]]));
  });
});

describe('lineHits', () => {
  it('treats a line as covered when any statement on it ran', () => {
    const covered = {
      statementMap: {
        0: { start: { line: 7 }, end: { line: 7 } },
        1: { start: { line: 7 }, end: { line: 7 } },
      },
      s: { 0: 0, 1: 3 },
    };

    assert.equal(lineHits(covered).get(7), 3);
  });

  it('reports a missing hit count as zero rather than dropping the line', () => {
    const partial = { statementMap: { 0: { start: { line: 4 }, end: { line: 4 } } }, s: {} };

    assert.equal(lineHits(partial).get(4), 0);
  });

  it('returns an empty map for an entry with no statements', () => {
    assert.equal(lineHits({}).size, 0);
  });
});

describe('indexCoverage', () => {
  it('strips the producing workspace root from absolute keys', () => {
    const index = indexCoverage(
      { '/home/runner/work/Yosemite-Crew/Yosemite-Crew/apps/frontend/src/a.ts': entry({ 1: 1 }) },
      '/home/runner/work/Yosemite-Crew/Yosemite-Crew'
    );

    assert.ok(index.get('apps/frontend/src/a.ts'));
  });

  it('still matches when the report was produced under a different root', () => {
    // Shard artifacts are generated on one runner and merged on another. A
    // mismatch here would silently reclassify every changed file as "not
    // instrumented" and the gate would pass having measured nothing.
    const index = indexCoverage(
      { '/some/other/root/apps/frontend/src/a.ts': entry({ 1: 1 }) },
      '/home/runner/work/Yosemite-Crew/Yosemite-Crew'
    );

    assert.ok(index.get('apps/frontend/src/a.ts'));
  });

  it('accepts keys that are already repository-relative', () => {
    const index = indexCoverage({ 'apps/frontend/src/a.ts': entry({ 1: 1 }) }, '/workspace');

    assert.ok(index.get('apps/frontend/src/a.ts'));
  });
});

describe('evaluate', () => {
  const cwd = '/workspace';

  it('counts only added lines that are executable', () => {
    // Lines 2 and 4 are executable; 3 is a comment and appears in no
    // statementMap, so it belongs to neither side of the ratio.
    const result = evaluate({
      added: new Map([['apps/frontend/src/a.ts', new Set([2, 3, 4])]]),
      coverage: { 'apps/frontend/src/a.ts': entry({ 2: 1, 4: 0 }) },
      cwd,
    });

    assert.equal(result.total, 2);
    assert.equal(result.covered, 1);
    assert.deepEqual(result.measured[0].uncovered, [4]);
  });

  it('ignores untouched lines of a file the diff only partly changes', () => {
    // The whole point of gating added lines: line 99 is uncovered but this
    // change did not introduce it, so it is not this PR's failure.
    const result = evaluate({
      added: new Map([['apps/frontend/src/a.ts', new Set([2])]]),
      coverage: { 'apps/frontend/src/a.ts': entry({ 2: 5, 99: 0 }) },
      cwd,
    });

    assert.equal(result.total, 1);
    assert.equal(result.covered, 1);
  });

  it('reports a file outside the coverage map as unmeasured, not as uncovered', () => {
    const result = evaluate({
      added: new Map([['apps/frontend/src/a.test.ts', new Set([1])]]),
      coverage: { 'apps/frontend/src/a.ts': entry({ 1: 1 }) },
      cwd,
    });

    assert.deepEqual(result.unmeasured, ['apps/frontend/src/a.test.ts']);
    assert.equal(result.total, 0);
  });

  it('counts a brand new untested file as entirely uncovered', () => {
    // collectCoverageFrom puts untested source files in the map with zero hits,
    // which is what stops "add a file, write no test" from evading the gate.
    const result = evaluate({
      added: new Map([['apps/frontend/src/new.ts', new Set([1, 2, 3])]]),
      coverage: { 'apps/frontend/src/new.ts': entry({ 1: 0, 2: 0, 3: 0 }) },
      cwd,
    });

    assert.equal(result.total, 3);
    assert.equal(result.covered, 0);
  });

  it('restricts the gate to the app under test', () => {
    const result = evaluate({
      added: new Map([
        ['apps/frontend/src/a.ts', new Set([1])],
        ['apps/backend/src/b.ts', new Set([1])],
      ]),
      coverage: {
        'apps/frontend/src/a.ts': entry({ 1: 1 }),
        'apps/backend/src/b.ts': entry({ 1: 0 }),
      },
      appDir: 'apps/frontend',
      cwd,
    });

    assert.equal(result.total, 1);
    assert.equal(result.covered, 1);
    assert.deepEqual(
      result.measured.map((m) => m.file),
      ['apps/frontend/src/a.ts']
    );
  });

  it('does not let one app directory match another by prefix', () => {
    // 'apps/frontend' must not swallow 'apps/frontend-e2e'.
    const result = evaluate({
      added: new Map([['apps/frontend-e2e/src/a.ts', new Set([1])]]),
      coverage: { 'apps/frontend-e2e/src/a.ts': entry({ 1: 0 }) },
      appDir: 'apps/frontend',
      cwd,
    });

    assert.equal(result.total, 0);
  });

  it('measures nothing for a diff that adds no executable lines', () => {
    const result = evaluate({
      added: new Map([['docs/readme.md', new Set([1, 2])]]),
      coverage: { 'apps/frontend/src/a.ts': entry({ 1: 1 }) },
      cwd,
    });

    assert.equal(result.total, 0);
    assert.equal(result.covered, 0);
  });
});

describe('structured added-line report', () => {
  it('retains the exact UTF-8 bytes and line outcomes regardless of diff order', (t) => {
    const dir = mkdtempSync(join(tmpdir(), 'diff-names-'));
    const map = join(dir, 'map.json');
    t.after(() => {
      rmSync(map);
      rmdirSync(dir);
    });
    writeFileSync(
      map,
      JSON.stringify({
        'app/é.ts': entry({ 1: 0, 2: 1 }),
        'app/e\u0301.ts': entry({ 1: 1 }),
        'app/z.ts': entry({ 1: 0 }),
        'app/a"b\\c ': entry({ 4: 1 }),
        outside: entry({ 1: 0 }),
      })
    );
    const quoted = '+++ "b/app/\\303\\251.ts"\tstamp\r\n@@ -0,0 +1,2 @@\r\n+++ source\r\n+yes\r\n';
    const tail = [
      'b/app/z.ts',
      'b/app/e\u0301.ts',
      '"b/app/a\\"b\\\\c "',
      'b/app/未.ts',
      'b/outside',
    ].map((name) => '+++ ' + name + '\n@@ -0,0 +1 @@\n+x\n');
    const run = (input, floor = '50') =>
      spawnSync(
        process.execPath,
        [
          fileURLToPath(new URL('./diff-coverage.mjs', import.meta.url)),
          '--json',
          '--coverage',
          map,
          '--diff',
          '-',
          '--app-dir',
          'app',
          '--floor',
          floor,
        ],
        { input, encoding: 'utf8' }
      );
    const result = run(quoted + tail.join(''));
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(JSON.parse(result.stdout), [
      '50',
      2,
      4,
      [
        ['app/a"b\\c ', []],
        ['app/e\u0301.ts', [[1, true]]],
        ['app/z.ts', [[1, false]]],
        [
          'app/é.ts',
          [
            [1, false],
            [2, true],
          ],
        ],
        ['app/未.ts', null],
      ],
    ]);
    const plain = quoted.replace('"b/app/\\303\\251.ts"', 'b/app/é.ts');
    assert.equal(run(tail.reverse().join('') + plain).stdout, result.stdout);
    const failed = run(quoted + tail.join(''), '50.01');
    assert.equal(failed.status, 1);
    assert.match(failed.stderr, /below the 50\.01% floor/);
    assert.deepEqual(JSON.parse(run('').stdout), ['50', 0, 0, []]);
    const malformed = run('+++ "b/app/\\400.ts"\n');
    assert.equal(malformed.status, 1);
    assert.match(malformed.stderr, /invalid post-image path/);
  });

  it('keeps the plain report readable and rejects incomplete command inputs', (t) => {
    const dir = mkdtempSync(join(tmpdir(), 'diff-text-'));
    const map = join(dir, 'map.json');
    const diff = join(dir, 'patch');
    t.after(() => {
      rmSync(map);
      rmSync(diff);
      rmdirSync(dir);
    });
    const cli = fileURLToPath(new URL('./diff-coverage.mjs', import.meta.url));
    const run = (...args) => spawnSync(process.execPath, [cli, ...args], { encoding: 'utf8' });
    writeFileSync(map, JSON.stringify({ 'app/é.ts': entry({ 1: 0, 2: 0, 3: 1, 4: 0 }) }));
    writeFileSync(diff, '+++ "b/app/\\303\\251.ts"\n@@ -0,0 +1,4 @@\n+a\n+b\n+c\n+d\n');
    const args = ['--coverage', map, '--diff', diff, '--floor', '25'];
    const plain = run(...args);
    assert.equal(plain.status, 0, plain.stderr);
    assert.equal(plain.stderr, '');
    assert.equal(
      plain.stdout,
      '  MISS app/é.ts  (1/4)  uncovered: 1-2, 4\ndiff-coverage: 1/4 added executable lines covered (25%), floor 25%\n'
    );
    const absent = join(dir, 'missing');
    for (const [parameters, reason] of [
      [[], 'usage:'],
      [['--missing', 'x'], 'unknown argument'],
      [['--diff'], '--diff requires a value'],
      [[...args, '--floor', '101'], 'bad floor value'],
      [[...args, '--diff', absent], 'cannot read diff'],
      [[...args, '--coverage', absent], 'cannot read coverage'],
    ]) {
      const error = run('--json', ...parameters);
      assert.equal(error.status, 1);
      assert.equal(error.stdout, '');
      assert.ok(error.stderr.startsWith('diff-coverage: ' + reason), error.stderr);
    }
    writeFileSync(map, '{}');
    const empty = run('--json', ...args);
    assert.equal(empty.status, 1);
    assert.match(empty.stderr, /contains no files/);
  });

  it('rejects malformed, colliding and ambiguous paths instead of excluding them', () => {
    for (const name of [
      '"b/a"b"',
      '"b/\\303"',
      '"b/\\400"',
      'b/../app/a',
      'b/app/./a',
      'b/app//a',
      'b//a',
      '"b/\\000"',
      '"b/unclosed',
      '"b/\\x"',
    ]) {
      assert.throws(() => parseDiff('+++ ' + name + '\n@@ -0,0 +1 @@\n+x\n'));
    }
    for (const patch of [
      '+++ b/x\n@@ bad',
      '+++ b/x\n@@ -0,0 +1,2 @@\n+x\n',
      '@@ -0,0 +1 @@\n+x\n',
      '+++ b/a\n+outside',
    ]) {
      assert.throws(() => parseDiff(patch), /hunk|post-image/);
    }
    const hit = entry({ 1: 1 });
    assert.throws(
      () => indexCoverage({ '/here/a': hit, a: hit }, '/here'),
      /duplicate coverage path/
    );
    const ambiguous = indexCoverage(
      { '/one/app/é.ts': hit, '/two/app/é.ts': entry({ 1: 0 }) },
      '/here'
    );
    assert.throws(() => ambiguous.get('app/é.ts'), /ambiguous coverage path/);
    assert.equal(
      indexCoverage({ 'app/é.ts': hit, '/two/app/é.ts': entry({ 1: 0 }) }, '/here').get('app/é.ts'),
      hit
    );
  });
});
