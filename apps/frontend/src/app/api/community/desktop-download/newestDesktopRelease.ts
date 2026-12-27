export const REPO_URL = 'https://github.com/YosemiteCrew/Yosemite-Crew';

/** Desktop releases are tagged with the bare app version, e.g. `v0.1.0-beta.8`. */
const DESKTOP_TAG = /^v\d+\.\d+\.\d+/;

interface Release {
  tag_name?: unknown;
  html_url?: unknown;
  published_at?: unknown;
  draft?: unknown;
  assets?: unknown;
}

/** True when the release carries an uploaded file with this extension. */
const hasInstaller = (assets: unknown, extension: string): boolean =>
  Array.isArray(assets) &&
  assets.some((asset: { name?: unknown; state?: unknown } | null) => {
    const { name, state } = asset ?? {};
    return typeof name === 'string' && name.endsWith(extension) && state === 'uploaded';
  });

/**
 * The page of the newest published desktop release that carries both the macOS
 * and the Windows installer, or null when there is none.
 * Only an address inside this repo's releases is ever returned, so the route
 * cannot be made to redirect anywhere else.
 */
export const newestDesktopReleaseUrl = (releases: unknown): string | null => {
  if (!Array.isArray(releases)) return null;
  let newest: { url: string; at: number } | null = null;
  for (const release of releases as Release[]) {
    const { tag_name: tag, html_url: url, published_at: published, draft, assets } = release ?? {};
    if (draft === true || typeof tag !== 'string' || typeof url !== 'string') continue;
    if (!DESKTOP_TAG.test(tag) || url !== `${REPO_URL}/releases/tag/${tag}`) continue;
    if (!hasInstaller(assets, '.dmg') || !hasInstaller(assets, '.exe')) continue;
    const at = typeof published === 'string' ? Date.parse(published) : Number.NaN;
    if (Number.isNaN(at)) continue;
    if (!newest || at > newest.at) newest = { url, at };
  }
  return newest?.url ?? null;
};
