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

// What a transition animates, read the way the browser reads it: the shorthand
// may put the property anywhere, and leaving it out means `all`.
const NOT_A_PROPERTY =
  /^(?:[\d.+-].*|ease|ease-in|ease-out|ease-in-out|linear|step-start|step-end|normal|allow-discrete|(?:cubic-bezier|steps|linear)\(.*\))$/;
const WHOLE_VALUE = new Set(['none', 'inherit', 'initial', 'unset', 'revert', 'revert-layer']);

const segments = (value: string): string[] =>
  value.split(/,(?![^(]*\))/).map((part) => part.trim());

// A variable stands in for a duration or an easing. A segment that is nothing
// but one variable may hold a whole transition, which cannot be read from here.
const isVariable = (token: string): boolean => token.startsWith('var(');

const animatesEverything = (prop: string, value: string): boolean => {
  if (WHOLE_VALUE.has(value.trim())) return false;
  if (prop === 'transition-property') return segments(value).includes('all');
  return segments(value).some((segment) => {
    const tokens = segment.split(/\s+(?![^(]*\))/);
    if (tokens.length === 1 && isVariable(tokens[0]!)) return false;
    const properties = tokens.filter((token) => !isVariable(token) && !NOT_A_PROPERTY.test(token));
    return properties.length === 0 || properties.includes('all');
  });
};

describe('stylesheet motion', () => {
  it('finds the stylesheets it is meant to read', () => {
    expect(stylesheets(SRC).length).toBeGreaterThan(50);
  });

  it.each([
    ['transition', 'all 200ms'],
    ['transition', '200ms ease all'],
    ['transition', '200ms ease'],
    ['transition', '0.3s cubic-bezier(0.4, 0, 0.2, 1)'],
    ['transition', 'color 200ms, all 0.3s ease'],
    ['transition-property', 'color, all'],
    ['transition', 'all var(--duration)'],
    ['transition', 'var(--duration) ease'],
  ])('treats %s: %s as animating everything', (prop, value) => {
    expect(animatesEverything(prop, value)).toBe(true);
  });

  it.each([
    ['transition', 'none'],
    ['transition', 'color 200ms'],
    ['transition', '200ms ease color'],
    ['transition', 'width 0.3s cubic-bezier(0.4, 0, 0.2, 1), box-shadow 0.15s ease'],
    ['transition-property', 'color, background'],
    ['transition', 'color var(--duration) var(--easing)'],
    ['transition', 'var(--card-transition)'],
  ])('accepts %s: %s', (prop, value) => {
    expect(animatesEverything(prop, value)).toBe(false);
  });

  it('never transitions every property at once', () => {
    const offenders: string[] = [];
    for (const file of stylesheets(SRC)) {
      postcss.parse(readFileSync(file, 'utf8')).walkDecls(/^transition(-property)?$/, (decl) => {
        if (animatesEverything(decl.prop, decl.value)) {
          offenders.push(`${file.slice(SRC.length + 1)}: ${decl.value}`);
        }
      });
    }
    expect(offenders).toEqual([]);
  });

  it.each([
    ['app/ui/widgets/TeamSlide/TeamSlide.css', '.team-slide-item .linkedin-badge', 'transform'],
    ['app/ui/widgets/Footer/Footer.css', '.FtLinks a::after', 'width'],
    ['app/ui/widgets/LaunchGrowTab/LaunchGrowTab.css', '.mobile-tab-button', 'flex-grow'],
  ])('%s eases %s movement only when motion is allowed', (file, selector, property) => {
    const found = transitions(file, selector);
    const moving = found.filter(({ value }) => value.includes(property));

    expect(moving.length).toBeGreaterThan(0);
    expect(moving.every(({ allowed }) => allowed)).toBe(true);
  });
});
