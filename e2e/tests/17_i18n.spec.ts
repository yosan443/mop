import { test, expect } from '@playwright/test';

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.17' } });

async function ensureLoggedIn(page: any) {
  await page.goto('/login');
  await page.waitForLoadState('networkidle');
  if (page.url().includes('/setup')) {
    await page.fill('#username', 'admin');
    await page.fill('#password', 'AdminSecretPassword123!');
    await page.fill('#confirmPassword', 'AdminSecretPassword123!');
    await page.click('#btn-submit-setup');
    await page.waitForURL('http://127.0.0.1:18999/');
  } else if (page.url().includes('/login')) {
    await page.fill('#username', 'admin');
    await page.fill('#password', 'AdminSecretPassword123!');
    await page.click('#btn-submit-login');
    await page.waitForURL('http://127.0.0.1:18999/');
  }
}

test.describe('Locale switching and plugin localization', () => {
  test('detects Japanese, switches before login without losing input, and persists selection', async ({ page }) => {
    await page.goto('/login');
    await page.waitForLoadState('networkidle');

    const isSetup = page.url().includes('/setup');
    const submitButton = page.locator(isSetup ? '#btn-submit-setup' : '#btn-submit-login');
    const jaSubmitLabel = isSetup ? '管理者アカウントを作成して開始' : 'ログイン';
    const enSubmitLabel = isSetup ? 'Create administrator account and start' : 'Sign in';

    await expect(page.locator('html')).toHaveAttribute('lang', 'ja');
    await expect(page.locator('#locale-select')).toHaveValue('ja');
    await expect(submitButton).toHaveText(jaSubmitLabel);

    await page.fill('#username', 'preserved-user');
    await page.selectOption('#locale-select', 'en');
    await expect(page.locator('html')).toHaveAttribute('lang', 'en');
    await expect(submitButton).toHaveText(enSubmitLabel);
    await expect(page.locator('#username')).toHaveValue('preserved-user');
    expect(await page.evaluate(() => localStorage.getItem('mop.locale'))).toBe('en');

    await page.reload();
    await page.waitForLoadState('networkidle');
    await expect(page.locator('#locale-select')).toHaveValue('en');
    await expect(page.locator(isSetup ? '#btn-submit-setup' : '#btn-submit-login')).toHaveText(enSubmitLabel);
  });

  test('switches host, manifest metadata, schema form, and all plugin UIs while preserving form input', async ({ page }) => {
    test.setTimeout(120000);
    await ensureLoggedIn(page);

    await expect(page.locator('#locale-select-desktop')).toHaveValue('ja');
    await page.goto('/plugins');
    await expect(page.locator('#plugin-card-mop-hello')).toContainText('Hello プラグイン');
    await expect(page.locator('#plugin-card-mop-download')).toContainText('URL ダウンローダー');
    await expect(page.locator('#plugin-card-mop-manga')).toContainText('漫画変換');
    await expect(page.locator('#plugin-card-mop-video')).toContainText('動画変換');
    await expect(page.locator('#plugin-card-mop-torrent')).toContainText('Torrent クライアント');

    // Host chrome and plugin schema metadata switch immediately.
    await page.selectOption('#locale-select-desktop', 'en');
    await expect(page.locator('#nav-jobs')).toContainText('Jobs');
    await expect(page.locator('#plugin-card-mop-hello')).toContainText('Hello Plugin');
    await expect(page.locator('#plugin-card-mop-manga')).toContainText('Manga Conversion');

    await page.goto('/plugins/mop.video');
    await expect(page.locator('#plugin-settings-page')).toContainText('x265 preset');
    await page.selectOption('#locale-select-desktop', 'ja');
    await expect(page.locator('#plugin-settings-page')).toContainText('x265 プリセット');

    const pluginTitles: Array<[string, string, string, string]> = [
      ['/hello', 'mop-plugin-hello', 'Hello プラグイン (mop.hello)', 'Hello Plugin (mop.hello)'],
      ['/download', 'mop-plugin-download', 'URL ダウンローダー (mop.download)', 'URL Downloader (mop.download)'],
      ['/manga', 'mop-plugin-manga', '漫画プラグイン (mop.manga)', 'Manga Plugin (mop.manga)'],
      ['/video', 'mop-plugin-video', '動画プラグイン (mop.video)', 'Video Plugin (mop.video)'],
      ['/torrent', 'mop-plugin-torrent', 'Torrent クライアント (mop.torrent)', 'Torrent Client (mop.torrent)'],
    ];

    for (const [route, element, jaTitle, enTitle] of pluginTitles) {
      await page.goto(route);
      const customEl = page.locator(element);
      await expect(customEl).toBeVisible({ timeout: 10000 });
      await expect(customEl).toContainText(jaTitle);
      await page.selectOption('#locale-select-desktop', 'en');
      await expect(customEl).toContainText(enTitle);
      await page.selectOption('#locale-select-desktop', 'ja');
      await expect(customEl).toContainText(jaTitle);
    }

    // Form input survives a locale switch inside a plugin UI.
    await page.goto('/torrent');
    const torrent = page.locator('mop-plugin-torrent');
    const urlInput = torrent.locator('[data-test="torrent-url"]');
    await urlInput.fill('https://example.com/keep-this.torrent');
    await page.selectOption('#locale-select-desktop', 'en');
    await expect(torrent).toContainText('Torrent Client (mop.torrent)');
    await expect(urlInput).toHaveValue('https://example.com/keep-this.torrent');
    await expect(torrent.locator('[data-test="btn-torrent-add"]')).toHaveText('Add torrent');

    // Selection persists across reload.
    await page.reload();
    await page.waitForLoadState('networkidle');
    await expect(page.locator('#locale-select-desktop')).toHaveValue('en');
    await expect(page.locator('mop-plugin-torrent')).toContainText('Torrent Client (mop.torrent)');
  });
});
