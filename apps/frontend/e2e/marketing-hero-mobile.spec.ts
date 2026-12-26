import { type Page, expect, test } from '@playwright/test';

/**
 * The marketing hero grids at a phone width.
 *
 * `[data-grid-1-m]` collapses the two-column marketing heroes to one column
 * below 900px. It used to do that with a bare `1fr`, which keeps the implicit
 * `auto` minimum: the track cannot shrink below the widest item's minimum
 * contribution, so the Insights live console held the single track at 532px
 * inside a 342px container and the `h1` and lead paragraph stretched with it.
 * The section's `overflow: hidden` then cut the text off with no scrollbar, so
 * nothing on the page announced the defect.
 *
 * That is why `document.scrollWidth <= innerWidth` — the guard the Insights
 * story already carries — could not see this: the overflow was contained, not
 * absent. These assertions measure against the grid's own box instead.
 *
 * Every assertion names the viewport it holds at and is paired with a desktop
 * reading that must not change, because the fix is scoped to a media query and
 * a phone-only test cannot tell a scoped fix from one that rewrote the wide
 * layout.
 */

const PHONE = { width: 390, height: 844 };
const DESKTOP = { width: 1280, height: 900 };

/* Fonts matter: every width measured here is a text-fit question, and a
   fallback face wraps differently from Newsreader. The hero copy is static, so
   `domcontentloaded` plus fonts is enough - the GitHub stat fetches fill the
   console later and none of the assertions below wait on them. */
const openInsights = async (page: Page) => {
  await page.goto('/insights', { waitUntil: 'domcontentloaded' });
  await page.evaluate(() => document.fonts.ready);
  await expect(page.locator('h1')).toBeVisible();
};

test.describe('marketing hero grids at a phone width', () => {
  test.use({ viewport: PHONE });

  /*
   * A witness, not the gate. Measured: with the rule reverted to a bare `1fr`
   * this case still passed locally, because `next dev` served the console
   * before its GitHub fetches resolved and a narrow console never widens the
   * track. The assertions are right; the fixture just cannot be relied on to
   * carry the trigger. The gate is the planted-item case below, which killed
   * that same revert (track 2782.62 against a 342px container).
   */
  test('keep the Insights hero copy inside the container that clips it', async ({ page }) => {
    await openInsights(page);

    const hero = await page.evaluate(() => {
      const heading = document.querySelector('h1') as HTMLElement;
      const grid = heading.closest('[data-grid-1-m]') as HTMLElement;
      const lead = heading.parentElement?.querySelector('p') as HTMLElement;
      const edge = grid.getBoundingClientRect().right;
      return {
        gridWidth: grid.getBoundingClientRect().width,
        trackWidth: Number.parseFloat(getComputedStyle(grid).gridTemplateColumns),
        headingOverhang: heading.getBoundingClientRect().right - edge,
        leadOverhang: lead.getBoundingClientRect().right - edge,
      };
    });

    /* One track below 900px. Asserted as a width rather than a count because a
       count cannot tell a track that fits from one that has blown out. */
    expect(hero.trackWidth).toBeLessThanOrEqual(hero.gridWidth);
    expect(hero.headingOverhang).toBeLessThanOrEqual(0);
    expect(hero.leadOverhang).toBeLessThanOrEqual(0);
  });

  test('hold a one-column track at the container width whatever it contains', async ({ page }) => {
    await openInsights(page);

    /*
     * The control, and the reason this file is not hostage to the live console.
     *
     * The assertion above is only as strong as whatever the hero happens to
     * contain, and that is not hypothetical: reverted to a bare `1fr` it passed
     * against a console that had not finished its GitHub fetches. A narrow
     * console never widens the track, so nothing overflowed and the case was
     * pinning nothing.
     *
     * So plant an item wider than the container and read the track twice: once
     * under the rule as shipped, once under the bare `1fr` it replaced. The
     * second reading is what the defect looked like. If a later edit reverts
     * the rule, `shipped` fails; if this mechanism stops applying at all, the
     * two readings converge and `reverted` fails. Neither arm can go quiet on
     * its own.
     */
    const tracks = await page.evaluate(() => {
      const grid = (document.querySelector('h1') as HTMLElement).closest(
        '[data-grid-1-m]'
      ) as HTMLElement;

      const plant = document.createElement('div');
      /* An unbreakable run, so its minimum contribution is its full width and
         no wrapping opportunity can soften it. */
      plant.textContent = 'x'.repeat(400);
      plant.style.whiteSpace = 'nowrap';
      grid.appendChild(plant);

      const read = () => ({
        container: grid.getBoundingClientRect().width,
        track: Number.parseFloat(getComputedStyle(grid).gridTemplateColumns),
      });

      const shipped = read();

      const revert = document.createElement('style');
      revert.textContent =
        '@media (max-width: 900px){[data-grid-1-m]{grid-template-columns:1fr !important}}';
      document.head.appendChild(revert);
      const reverted = read();
      revert.remove();

      plant.remove();
      return { shipped, reverted };
    });

    expect(tracks.shipped.track).toBeLessThanOrEqual(tracks.shipped.container);
    expect(tracks.reverted.track).toBeGreaterThan(tracks.reverted.container);
  });
});

test.describe('marketing hero grids on a desktop viewport', () => {
  test.use({ viewport: DESKTOP });

  test('keep the Insights hero in two columns', async ({ page }) => {
    await openInsights(page);

    /* The desktop half. `minmax(0, 1fr)` is scoped inside the 900px media
       query, so the wide layout must read exactly as it did before: two
       tracks, from the component's own `1.02fr 0.98fr`. */
    const trackCount = await page.evaluate(() => {
      const grid = (document.querySelector('h1') as HTMLElement).closest(
        '[data-grid-1-m]'
      ) as HTMLElement;
      return getComputedStyle(grid).gridTemplateColumns.split(/\s+/).filter(Boolean).length;
    });

    expect(trackCount).toBe(2);
  });
});

/*
 * Movement on the public pages follows the reader's reduced-motion setting.
 *
 * Read from probe elements carrying the same hooks the pages use, so the
 * assertions do not depend on which section happens to be on screen. The
 * reveal keeps its animation name in both settings and only its duration
 * changes: dropping the name would replay the reveal over content already on
 * screen when the setting flips back.
 */
const readMotion = (page: Page) =>
  page.evaluate(() => {
    const probe = (attributes: Record<string, string>, pseudo?: string) => {
      const element = document.createElement('div');
      for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
      document.body.append(element);
      const style = getComputedStyle(element, pseudo);
      const read = {
        transition: style.transitionProperty,
        animationName: style.animationName,
        animationSeconds: Number.parseFloat(style.animationDuration),
      };
      element.remove();
      return read;
    };
    return {
      button: probe({ class: 'yc-btn-primary' }).transition,
      sheen: probe({ class: 'yc-btn-primary' }, '::after').transition,
      card: probe({ class: 'yc-card-lift' }).transition,
      reveal: probe({ 'data-reveal': 'shown' }),
    };
  });

test.describe('marketing motion follows the reduced-motion setting', () => {
  test('eases lifts, the button sheen and reveals when motion is allowed', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('/', { waitUntil: 'domcontentloaded' });
    const motion = await readMotion(page);

    expect(motion.button).toContain('transform');
    expect(motion.sheen).toBe('left');
    expect(motion.card).toContain('transform');
    expect(motion.reveal).toEqual({
      transition: expect.any(String),
      animationName: 'ycReveal',
      animationSeconds: 1,
    });
  });

  test('keeps colour and shadow easing but no movement when less motion is asked for', async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/', { waitUntil: 'domcontentloaded' });
    const motion = await readMotion(page);

    expect(motion.button).toBe('box-shadow, background');
    expect(motion.sheen).not.toContain('left');
    expect(motion.card).toBe('box-shadow, border-color');
    expect(motion.reveal.animationName).toBe('ycReveal');
    expect(motion.reveal.animationSeconds).toBeLessThan(0.001);
  });

  test('does not replay a finished reveal when the setting changes', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('/', { waitUntil: 'domcontentloaded' });
    await page.evaluate(async () => {
      const reveal = document.createElement('div');
      reveal.id = 'motion-probe';
      reveal.dataset.reveal = 'shown';
      reveal.textContent = 'Revealed';
      document.body.append(reveal);
      await Promise.all(reveal.getAnimations().map((animation) => animation.finished));
      reveal.dataset.starts = '0';
      reveal.addEventListener('animationstart', () => {
        reveal.dataset.starts = String(Number(reveal.dataset.starts) + 1);
      });
    });

    const probe = page.locator('#motion-probe');
    for (const reducedMotion of ['reduce', 'no-preference', 'reduce', 'no-preference'] as const) {
      await page.emulateMedia({ reducedMotion });
      /* Two frames: the first applies the new setting's styles, the second is
         where a restarted animation would announce itself. */
      await page.evaluate(
        () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)))
      );
      await expect(probe).toHaveAttribute('data-starts', '0');
      await expect(probe).toHaveCSS('opacity', '1');
    }
  });

  test('moves a hovered button at once when less motion is asked for', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await page.goto('/', { waitUntil: 'domcontentloaded' });
    await page.evaluate(() => {
      const button = document.createElement('div');
      button.id = 'motion-probe';
      button.className = 'yc-btn-primary';
      button.style.cssText = 'position:fixed;top:0;left:0;z-index:99999;padding:20px 40px';
      document.body.append(button);
    });
    const transform = () =>
      page.evaluate(() => getComputedStyle(document.querySelector('#motion-probe')!).transform);

    await page.mouse.move(600, 600);
    expect(await transform()).toBe('none');
    await page.mouse.move(30, 20);
    expect(await transform()).toBe('matrix(1, 0, 0, 1, 0, -2)');
    await page.mouse.move(600, 600);
    expect(await transform()).toBe('none');
  });
});
