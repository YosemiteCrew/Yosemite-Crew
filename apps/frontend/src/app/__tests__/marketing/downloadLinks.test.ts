import {
  APP_STORE_URL,
  DESKTOP_DOWNLOAD_URL,
  PLAY_STORE_URL,
} from '@/app/features/marketing/site/assets';

/** A direct App Store app page: country, name slug and numeric id, nothing else. */
const isAppStoreAppPage = (url: string): boolean =>
  /^https:\/\/apps\.apple\.com\/[a-z]{2}\/app\/[a-z0-9-]+\/id\d+$/.test(url);

describe('app download links', () => {
  it('sends the App Store button to the app page, not a search', () => {
    expect(isAppStoreAppPage(APP_STORE_URL)).toBe(true);
    expect(APP_STORE_URL).not.toMatch(/search|term=/);
  });

  it('recognises a search address as wrong', () => {
    expect(isAppStoreAppPage('https://apps.apple.com/us/search?term=yosemite%20crew')).toBe(false);
    expect(isAppStoreAppPage('https://apps.apple.com/us/app/yosemite-crew/id1?x=search')).toBe(
      false
    );
  });

  it('sends the Google Play button to the app listing', () => {
    expect(PLAY_STORE_URL).toMatch(
      /^https:\/\/play\.google\.com\/store\/apps\/details\?id=[a-z.]+$/
    );
  });

  it('sends the desktop buttons to the desktop release, not the newest release of any product', () => {
    expect(DESKTOP_DOWNLOAD_URL).toBe('/api/community/desktop-download');
    expect(DESKTOP_DOWNLOAD_URL).not.toContain('releases/latest');
  });
});
