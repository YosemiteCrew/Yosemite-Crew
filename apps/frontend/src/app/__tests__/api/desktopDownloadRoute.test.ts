/**
 * Same `next/server` stub as the sibling route tests: jsdom has no Web
 * `Response`, so mocking the factories the handler uses keeps the whole handler
 * under test, redirect target and cache headers included.
 */
jest.mock('next/server', () => ({
  NextResponse: {
    json: (body: unknown, init?: { status?: number; headers?: Record<string, string> }) => ({
      body,
      init,
    }),
    redirect: (url: string, init?: { status?: number; headers?: Record<string, string> }) => ({
      url,
      init,
    }),
  },
}));

import { GET } from '@/app/api/community/desktop-download/route';
import { newestDesktopReleaseUrl } from '@/app/api/community/desktop-download/newestDesktopRelease';

type Mocked = {
  url?: string;
  body?: { error?: string };
  init?: { status?: number; headers?: Record<string, string> };
};

const REPO = 'https://github.com/YosemiteCrew/Yosemite-Crew';
const BASE = 'https://yosemitecrew.com/api/community/desktop-download';
const asset = (name: string, state = 'uploaded') => ({ name, state });
const INSTALLERS = [asset('Yosemite-Crew-mac-arm64.dmg'), asset('Yosemite-Crew-win-x64-setup.exe')];
const release = (tag: string, published_at: string, extra: Record<string, unknown> = {}) => ({
  tag_name: tag,
  html_url: `${REPO}/releases/tag/${tag}`,
  published_at,
  assets: /^v\d/.test(tag) ? INSTALLERS : [],
  ...extra,
});

const MIXED = [
  release('mobile-v1.8.1', '2026-12-27T08:00:00Z'),
  release('pims-v2.6.0-beta', '2026-12-26T21:00:00Z'),
  release('v0.1.0-beta.7', '2026-12-28T00:00:00Z', { draft: true }),
  release('v0.1.0-beta.6', '2026-09-24T00:00:00Z'),
  release('v0.1.0-beta.8', '2026-12-27T09:48:00Z'),
  release('backend-v2.6.0-beta', '2026-12-26T22:00:00Z'),
];

const call = async (url = BASE) => (await GET({ url } as Request)) as unknown as Mocked;
const respond = (data: unknown, ok = true) =>
  jest.fn(() =>
    Promise.resolve({ ok, json: () => Promise.resolve(data) } as unknown as Response)
  ) as unknown as typeof fetch;

const originalFetch = globalThis.fetch;

describe('desktop-download route handler', () => {
  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  it('redirects to the newest published desktop release, whatever shipped last', async () => {
    globalThis.fetch = respond(MIXED);

    const res = await call();

    expect(res.url).toBe(`${REPO}/releases/tag/v0.1.0-beta.8`);
    expect(res.init?.status).toBe(302);
    expect(res.init?.headers?.['Cache-Control']).toContain('s-maxage');
  });

  it('falls back to the release list, uncached, when there is no desktop release', async () => {
    globalThis.fetch = respond([release('mobile-v1.8.1', '2026-12-27T08:00:00Z')]);

    const res = await call();

    expect(res.url).toBe(`${REPO}/releases`);
    expect(res.init?.headers?.['Cache-Control']).toBe('no-store');
  });

  it('falls back to the release list when the lookup fails or throws', async () => {
    globalThis.fetch = respond(null, false);
    expect((await call()).url).toBe(`${REPO}/releases`);

    globalThis.fetch = jest.fn(() =>
      Promise.reject(new Error('offline'))
    ) as unknown as typeof fetch;
    expect((await call()).url).toBe(`${REPO}/releases`);
  });

  it('gives up on a lookup that does not answer and sends the release list, uncached', async () => {
    jest.useFakeTimers();
    try {
      const fetchMock = jest.fn(
        (_url: string, init?: RequestInit) =>
          new Promise<Response>((_resolve, reject) => {
            init?.signal?.addEventListener('abort', () => reject(new Error('aborted')));
          })
      );
      globalThis.fetch = fetchMock as unknown as typeof fetch;

      const pending = call();
      await jest.advanceTimersByTimeAsync(3000);
      const res = await pending;

      expect(fetchMock.mock.calls[0][1]?.signal).toBeInstanceOf(AbortSignal);
      expect(res.url).toBe(`${REPO}/releases`);
      expect(res.init?.headers?.['Cache-Control']).toBe('no-store');
    } finally {
      jest.useRealTimers();
    }
  });

  it('rejects any query string without doing the lookup', async () => {
    const fetchMock = respond(MIXED);
    globalThis.fetch = fetchMock;

    const res = await call(`${BASE}?x=1`);

    expect(res.init?.status).toBe(400);
    expect(fetchMock).not.toHaveBeenCalled();
  });
});

describe('newestDesktopReleaseUrl', () => {
  it('ignores drafts, other products and entries it cannot date', () => {
    expect(newestDesktopReleaseUrl(MIXED)).toBe(`${REPO}/releases/tag/v0.1.0-beta.8`);
    expect(newestDesktopReleaseUrl([release('v9.0.0', 'not a date')])).toBeNull();
    expect(
      newestDesktopReleaseUrl([release('desktop-manual-v1', '2026-12-27T00:00:00Z')])
    ).toBeNull();
  });

  it('skips a newer desktop release that lacks an installer for either system', () => {
    const at = '2026-12-31T00:00:00Z';
    const older = `${REPO}/releases/tag/v0.1.0-beta.8`;
    const lacking = [
      [],
      undefined,
      [asset('app.dmg')],
      [asset('setup.exe')],
      [asset('app.dmg'), asset('setup.exe', 'starter')],
      [asset('app.dmg.blockmap'), asset('setup.exe.blockmap'), asset('latest.yml')],
    ];
    for (const assets of lacking) {
      expect(newestDesktopReleaseUrl([release('v0.2.0', at, { assets }), ...MIXED])).toBe(older);
    }
    expect(newestDesktopReleaseUrl([release('v0.2.0', at), ...MIXED])).toBe(
      `${REPO}/releases/tag/v0.2.0`
    );
  });

  it('never returns an address outside this repo', () => {
    const foreign = {
      ...release('v9.0.0', '2026-12-30T00:00:00Z'),
      html_url: 'https://example.com/x',
    };
    expect(newestDesktopReleaseUrl([foreign])).toBeNull();
    expect(newestDesktopReleaseUrl([foreign, ...MIXED])).toBe(`${REPO}/releases/tag/v0.1.0-beta.8`);
  });

  it('returns null for anything that is not a list', () => {
    expect(newestDesktopReleaseUrl(null)).toBeNull();
    expect(newestDesktopReleaseUrl({ message: 'rate limited' })).toBeNull();
    expect(newestDesktopReleaseUrl([null, 3, 'x'])).toBeNull();
  });
});
