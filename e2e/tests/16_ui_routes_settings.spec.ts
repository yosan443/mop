import { test, expect } from '@playwright/test';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const projectRoot = path.resolve(__dirname, '../..');
const backupRoot = path.join(projectRoot, 'target/e2e-backups');
const configPath = path.join(projectRoot, 'target/e2e-config.toml');

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.16' } });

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

test.describe('Spec-aligned UI routes, host settings, backup and RBAC', () => {
  test('host settings loads the host config and supports a safe no-change save and apply', async ({ page }) => {
    await ensureLoggedIn(page);
    const before = fs.readFileSync(configPath, 'utf8');

    await page.goto('/settings');
    await expect(page.locator('#host-settings-page')).toBeVisible({ timeout: 10000 });
    await expect(page.locator('#cfg-backup-dir')).toHaveValue(backupRoot);
    await expect(page.locator('.config-location')).toContainText('e2e-config.toml');

    const bindInput = page.locator('#cfg-server-bind');
    const original = await bindInput.inputValue();
    expect(original).toBe('127.0.0.1:18999');
    await bindInput.fill(`${original} `);
    await expect(page.locator('#btn-save-host-config')).toBeEnabled();
    await bindInput.fill(original);

    await page.click('#btn-save-host-config');
    await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました', {
      timeout: 10000,
    });

    await expect(page.locator('#btn-apply-host-config')).toBeEnabled();
    await page.click('#btn-apply-host-config');
    await expect(page.locator('.banner-success')).toContainText('設定を適用しました', {
      timeout: 10000,
    });
    await expect(page.locator('.banner-success')).not.toContainText('再起動');
    await expect(page.locator('#btn-apply-host-config')).toBeDisabled();
    expect(fs.readFileSync(configPath, 'utf8')).toBe(before);
  });

  test('backup page lists isolated backups, creates a backup job, and documents offline restore', async ({ page }) => {
    test.setTimeout(60000);
    await ensureLoggedIn(page);

    await page.goto('/settings/backup');
    await expect(page.locator('#backup-page')).toBeVisible({ timeout: 10000 });
    await expect(page.locator('#restore-procedure')).toContainText('sudo systemctl stop mop.service');
    await expect(page.locator('#restore-procedure')).toContainText('sudo mop restore');
    await expect(page.locator('#restore-procedure')).toContainText('sudo systemctl start mop.service');
    await expect(page.locator('#empty-backups')).toBeVisible();

    await expect(page.locator('#btn-create-backup')).toBeEnabled();
    await page.click('#btn-create-backup');
    await expect(page.locator('.banner-success')).toContainText('バックアップを作成しました', {
      timeout: 20000,
    });
    await expect(page.locator('#backups-table')).toBeVisible();
    const rows = page.locator('#backups-table tbody tr');
    await expect(rows.first()).toContainText('mop-backup-');
    await expect(rows.first()).toContainText('.tar.zst');

    const archiveFiles = fs
      .readdirSync(backupRoot)
      .filter((name) => name.startsWith('mop-backup-') && name.endsWith('.tar.zst'));
    expect(archiveFiles.length).toBeGreaterThanOrEqual(1);

    const restoreRes = await page.request.post('/api/v1/restore', {
      headers: { origin: 'http://127.0.0.1:18999' },
    });
    expect(restoreRes.status()).toBe(409);
    await expect(page.locator('#backup-page')).not.toContainText('リストアを開始する');
  });

  test('manifest plugin routes and plugin settings pages replace the old modal URLs', async ({ page }) => {
    await ensureLoggedIn(page);

    await page.goto('/');
    await expect(page.locator('#plugin-shortcuts')).toBeVisible({ timeout: 10000 });
    await expect(page.locator('.sidebar a[href="/hello"]')).toBeVisible();
    await expect(page.locator('.sidebar a[href="/torrent"]')).toBeVisible();

    await page.goto('/plugins');
    await expect(page.locator('#plugin-card-mop-hello')).toBeVisible({ timeout: 10000 });
    await page.click('#btn-open-ui-mop-hello');
    await page.waitForURL('http://127.0.0.1:18999/hello');
    const hello = page.locator('mop-plugin-hello');
    await expect(hello).toBeVisible({ timeout: 10000 });
    await expect(hello).toContainText('Hello Plugin (mop.hello)');

    await page.goto('/plugins/mop.hello');
    await expect(page.locator('#plugin-settings-page')).toBeVisible({ timeout: 10000 });
    const greetingValue = await page.locator('#settings-field-greeting').inputValue();
    expect(greetingValue.length).toBeGreaterThan(0);
    await page.click('#btn-back-plugins');
    await page.waitForURL('http://127.0.0.1:18999/plugins');

    await page.goto('/torrent');
    await expect(page.locator('mop-plugin-torrent')).toBeVisible({ timeout: 10000 });
    await expect(page).toHaveURL('http://127.0.0.1:18999/torrent');

    await page.goto('/definitely-not-a-plugin-route');
    await page.waitForURL('http://127.0.0.1:18999/');
    await expect(page.locator('#plugin-shortcuts')).toBeVisible();
  });

  test('theme toggle persists and mobile navigation avoids horizontal overflow', async ({ page }) => {
    await ensureLoggedIn(page);

    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
    await page.click('#btn-toggle-theme');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
    expect(await page.evaluate(() => localStorage.getItem('mop.theme'))).toBe('light');
    await page.reload();
    await page.waitForLoadState('networkidle');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');

    await page.setViewportSize({ width: 390, height: 844 });
    for (const route of ['/', '/jobs', '/plugins', '/settings', '/settings/backup', '/hello', '/torrent']) {
      await page.goto(route);
      await page.waitForLoadState('networkidle');
      if (route === '/') {
        await expect(page.locator('#plugin-shortcuts')).toBeVisible({ timeout: 10000 });
      } else if (route === '/plugins') {
        await expect(page.locator('#plugin-card-mop-hello')).toBeVisible({ timeout: 10000 });
      } else if (route === '/settings') {
        await expect(page.locator('#host-settings-page')).toBeVisible({ timeout: 10000 });
      } else if (route === '/settings/backup') {
        await expect(page.locator('#backup-page')).toBeVisible({ timeout: 10000 });
      } else if (route === '/hello') {
        await expect(page.locator('mop-plugin-hello')).toBeVisible({ timeout: 10000 });
      } else if (route === '/torrent') {
        await expect(page.locator('mop-plugin-torrent')).toBeVisible({ timeout: 10000 });
      }
      const overflow = await page.evaluate(
        () => document.documentElement.scrollWidth - document.documentElement.clientWidth
      );
      expect(overflow, `horizontal overflow on ${route}`).toBeLessThanOrEqual(1);
    }
    await expect(page.locator('.sidebar')).not.toBeVisible();
    await expect(page.locator('.mobile-topbar')).toBeVisible();
    await expect(page.locator('.mobile-bottom-nav')).toBeVisible();
  });

  test('viewer cannot open admin settings pages', async ({ page }) => {
    await ensureLoggedIn(page);
    const createRes = await page.request.post('/api/v1/users', {
      headers: { origin: 'http://127.0.0.1:18999' },
      data: { username: 'viewer_ui', password: 'ViewerUiPass123!', role: 'viewer' },
    });
    expect([201, 409]).toContain(createRes.status());

    await page.click('#btn-logout');
    await page.waitForURL('http://127.0.0.1:18999/login');
    await page.fill('#username', 'viewer_ui');
    await page.fill('#password', 'ViewerUiPass123!');
    await page.click('#btn-submit-login');
    await page.waitForURL('http://127.0.0.1:18999/');

    await expect(page.locator('#nav-plugins')).not.toBeVisible();
    await expect(page.locator('#nav-users')).not.toBeVisible();
    for (const route of ['/settings', '/settings/backup', '/settings/users', '/plugins', '/plugins/mop.hello']) {
      await page.goto(route);
      await page.waitForURL('http://127.0.0.1:18999/');
    }
    await page.goto('/hello');
    await expect(page.locator('mop-plugin-hello')).toBeVisible({ timeout: 10000 });
  });
});
