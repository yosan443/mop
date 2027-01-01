import { test, expect } from '@playwright/test';

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.14' } });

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

async function openSettingsModal(page: any, pluginId: string) {
  const btn = page.locator(`#btn-settings-${pluginId.replace(/\./g, '-')}`);
  await expect(btn).toBeVisible({ timeout: 10000 });
  await btn.click();
  await page.waitForURL(`http://127.0.0.1:18999/plugins/${pluginId}`);
  const pageRoot = page.locator('#plugin-settings-page');
  await expect(pageRoot).toBeVisible({ timeout: 10000 });
  return pageRoot;
}

async function closeModal(page: any) {
  await page.click('#btn-back-plugins');
  await page.waitForURL('http://127.0.0.1:18999/plugins');
}

async function waitPluginRunning(page: any, pluginId: string, timeout = 15000) {
  const card = page.locator(`#plugin-card-${pluginId.replace(/\./g, '-')}`);
  await expect(card.locator('.badge-success')).toContainText('RUNNING', { timeout });
}

test.describe('URL Downloader and Torrent Plugins', () => {
  test('mop.download: auto-start, schema form, UI validation, and failed URL job', async ({ page }) => {
    test.setTimeout(120000);
    await ensureLoggedIn(page);

    await page.click('#nav-plugins');
    await page.waitForURL('http://127.0.0.1:18999/plugins');
    await page.click('#btn-refresh-plugins');

    const card = page.locator('#plugin-card-mop-download');
    await expect(card).toBeVisible({ timeout: 15000 });
    await expect(card).toContainText('URL ダウンローダー');
    await waitPluginRunning(page, 'mop.download');
    await expect(page.locator('#btn-enable-mop-download')).toHaveCount(0);

    // Settings schema form describes the download config keys.
    await openSettingsModal(page, 'mop.download');
    await expect(page.locator('#settings-field-download_dir')).toBeVisible({ timeout: 10000 });
    await expect(page.locator('#settings-field-max_file_size_mib')).toBeVisible();
    await expect(page.locator('#settings-field-allow_private_networks')).toBeVisible();
    await expect(page.locator('#settings-json-input')).toHaveCount(0);
    await closeModal(page);

    // Open plugin UI.
    await page.click('#btn-open-ui-mop-download');
    await page.waitForURL('http://127.0.0.1:18999/download');
    const customEl = page.locator('mop-plugin-download');
    await expect(customEl).toBeVisible({ timeout: 10000 });
    await expect(customEl).toContainText('URL ダウンローダー (mop.download)');

    // Invalid URL is rejected by the plugin job and surfaces as a failed job.
    await customEl.locator('[data-test="download-url"]').fill('ftp://example.com/archive.zip');
    await customEl.locator('[data-test="btn-download-submit"]').click();
    await expect(customEl.locator('[data-test="download-output"]')).toContainText('ジョブ送信完了', {
      timeout: 10000,
    });

    const failedRow = customEl.locator('[data-test="download-job-row"]').first();
    await expect(failedRow.locator('[data-test="download-job-status"]')).toContainText('FAILED', {
      timeout: 20000,
    });
    await expect(failedRow.locator('[data-test="download-job-error"]')).toContainText('invalid URL', {
      timeout: 10000,
    });
  });

  test('mop.torrent: auto-start, schema form, and UI parameter validation', async ({ page }) => {
    test.setTimeout(120000);
    await ensureLoggedIn(page);

    await page.click('#nav-plugins');
    await page.waitForURL('http://127.0.0.1:18999/plugins');
    await page.click('#btn-refresh-plugins');

    const card = page.locator('#plugin-card-mop-torrent');
    await expect(card).toBeVisible({ timeout: 15000 });
    await expect(card).toContainText('Torrent クライアント');
    await waitPluginRunning(page, 'mop.torrent');
    await expect(page.locator('#btn-enable-mop-torrent')).toHaveCount(0);

    await openSettingsModal(page, 'mop.torrent');
    await expect(page.locator('#settings-field-download_dir')).toBeVisible({ timeout: 10000 });
    await expect(page.locator('#settings-field-state_dir')).toBeVisible();
    await expect(page.locator('#settings-field-listen_port')).toBeVisible();
    await expect(page.locator('#settings-field-enable_dht')).toBeVisible();
    await expect(page.locator('#settings-field-completed_dir')).toBeVisible();
    await expect(page.locator('#settings-json-input')).toHaveCount(0);
    await closeModal(page);

    await page.click('#btn-open-ui-mop-torrent');
    await page.waitForURL('http://127.0.0.1:18999/torrent');
    const customEl = page.locator('mop-plugin-torrent');
    await expect(customEl).toBeVisible({ timeout: 10000 });
    await expect(customEl).toContainText('Torrent クライアント (mop.torrent)');

    // Neither field filled.
    await customEl.locator('[data-test="btn-torrent-add"]').click();
    await expect(customEl.locator('[data-test="torrent-output"]')).toContainText(
      'magnet リンクまたは .torrent URL を入力してください'
    );

    // Both fields filled.
    await customEl.locator('[data-test="torrent-magnet"]').fill('magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567');
    await customEl.locator('[data-test="torrent-url"]').fill('https://example.com/a.torrent');
    await customEl.locator('[data-test="btn-torrent-add"]').click();
    await expect(customEl.locator('[data-test="torrent-output"]')).toContainText(
      'どちらか一方だけ入力してください'
    );

    // Invalid magnet value reaches the plugin RPC and is rejected server-side.
    await customEl.locator('[data-test="torrent-url"]').fill('');
    await customEl.locator('[data-test="torrent-magnet"]').fill('http://example.com/a.torrent');
    await customEl.locator('[data-test="btn-torrent-add"]').click();
    await expect(customEl.locator('[data-test="torrent-output"]')).toContainText(
      "must start with 'magnet:'",
      { timeout: 10000 }
    );
  });
});
