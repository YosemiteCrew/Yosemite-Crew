/**
 * Movement follows the reader's reduced-motion setting, and transitions name
 * what they animate.
 *
 * Two rules, both read from the stylesheets themselves:
 *
 *   1. No rule transitions `all`. A catch-all animates whatever a later edit
 *      adds to the hover state, including size and position.
 *   2. Where a hover state moves something, the easing of that movement is
 *      declared only for readers who have not asked for less motion. The hover
 *      state itself stays, so nothing is lost; it just does not travel.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';

import postcss, { type AtRule, type Declaration, type Node } from 'postcss';

const SRC = join(process.cwd(), 'src');

const stylesheets = (dir: string): string[] =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) return stylesheets(path);
    return entry.name.endsWith('.css') ? [path] : [];
  });

const motionAllowed = (decl: Declaration): boolean => {
  let node: Node | undefined = decl.parent;
  while (node) {
    if (
      node.type === 'atrule' &&
      (node as AtRule).name === 'media' &&
      (node as AtRule).params.replaceAll(/\s+/g, '') === '(prefers-reduced-motion:no-preference)'
    )
      return true;
    node = node.parent;
  }
  return false;
};

const transitions = (file: string, selector: string) => {
  const found: { value: string; allowed: boolean }[] = [];
  postcss.parse(readFileSync(join(SRC, file), 'utf8')).walkRules((rule) => {
    if (rule.selector !== selector) return;
    rule.walkDecls('transition', (decl) => {
      found.push({ value: decl.value, allowed: motionAllowed(decl) });
    });
  });
  return found;
};

describe('stylesheet motion', () => {
  it('finds the stylesheets it is meant to read', () => {
    expect(stylesheets(SRC).length).toBeGreaterThan(50);
  });

  it('never transitions every property at once', () => {
    const offenders: string[] = [];
    for (const file of stylesheets(SRC)) {
      postcss.parse(readFileSync(file, 'utf8')).walkDecls(/^transition(-property)?$/, (decl) => {
        if (/(^|,)\s*all\b/.test(decl.value)) {
          offenders.push(
            `${file.slice(SRC.length + 1)}: ${decl.parent?.type === 'rule' ? (decl.parent as postcss.Rule).selector : ''}`
          );
        }
      });
    }
    expect(offenders).toEqual([]);
  });

  it.each([
    ['app/ui/widgets/TeamSlide/TeamSlide.css', '.team-slide-item .linkedin-badge', 'transform'],
    ['app/ui/widgets/Footer/Footer.css', '.FtLinks a::after', 'width'],
  ])('%s eases %s movement only when motion is allowed', (file, selector, property) => {
    const found = transitions(file, selector);
    const moving = found.filter(({ value }) => value.includes(property));

    expect(moving.length).toBeGreaterThan(0);
    expect(moving.every(({ allowed }) => allowed)).toBe(true);
  });
});
