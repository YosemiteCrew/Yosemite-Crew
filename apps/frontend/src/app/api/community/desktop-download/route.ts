import { NextResponse } from 'next/server';
import {
  CACHED_HEADERS,
  UNCACHED_HEADERS,
  rejectUnexpectedParams,
} from '@/app/api/community/publicProxy';
import { REPO_URL, newestDesktopReleaseUrl } from './newestDesktopRelease';

/**
 * Sends the desktop download buttons to the newest desktop release.
 *
 * The repo publishes every product from one release list, so its "latest
 * release" address follows whichever product shipped last and can land on a
 * release with no installers. This picks the newest release with a desktop tag
 * instead, and falls back to the release list when it cannot tell.
 */

const RELEASES_API =
  'https://api.github.com/repos/YosemiteCrew/Yosemite-Crew/releases?per_page=100';
const GITHUB_USER_AGENT = 'YosemiteCrew-Web (https://www.yosemitecrew.com, 1.0)';
const RELEASE_LIST_URL = `${REPO_URL}/releases`;
/**
 * How long the lookup may take before the visitor is sent to the release list.
 * One page of 100 releases is read, which covers years of releases across all
 * products; a desktop release older than that page also ends at the release list.
 */
const LOOKUP_TIMEOUT_MS = 3000;

export async function GET(request: Request): Promise<NextResponse> {
  const rejected = rejectUnexpectedParams(request, {});
  if (rejected) return rejected;

  try {
    const res = await fetch(RELEASES_API, {
      headers: { Accept: 'application/vnd.github+json', 'User-Agent': GITHUB_USER_AGENT },
      cache: 'no-store',
      signal: AbortSignal.timeout(LOOKUP_TIMEOUT_MS),
    });
    const url = res.ok ? newestDesktopReleaseUrl(await res.json()) : null;
    if (url) return NextResponse.redirect(url, { status: 302, headers: CACHED_HEADERS });
  } catch {
    // Fall through to the release list.
  }
  return NextResponse.redirect(RELEASE_LIST_URL, { status: 302, headers: UNCACHED_HEADERS });
}
