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

  test('host settings discovers systemd and Docker candidates and adds them to the draft', async ({ page }) => {
    await ensureLoggedIn(page);

    await page.goto('/settings');
    await expect(page.locator('#host-settings-page')).toBeVisible({ timeout: 10000 });

    // Systemd candidates: metadata-only discovery, search, and add to draft.
    await page.click('#btn-load-systemd-candidates');
    const systemdPanel = page.locator('#systemd-candidates-panel');
    await expect(systemdPanel).toBeVisible({ timeout: 10000 });
    await expect(systemdPanel.locator('.candidate-row').filter({ hasText: 'mop.service' })).toContainText(
      'mop administration console'
    );
    const systemdSearch = systemdPanel.locator('.candidate-search');
    await systemdSearch.fill('postgresql');
    await expect(systemdPanel.locator('.candidate-row')).toHaveCount(1);
    await expect(systemdPanel.locator('.candidate-row')).toContainText('postgresql.service');
    await systemdSearch.fill('');

    const mopRow = systemdPanel.locator('.candidate-row').filter({ hasText: 'mop.service' });
    await mopRow.locator('button').click();
    await expect(mopRow.locator('button')).toHaveText('追加済み');
    await expect(mopRow.locator('button')).toBeDisabled();
    const systemdSelected = page.locator('#systemd-selected-list');
    await expect(systemdSelected).toContainText('mop.service');
    await expect(systemdSelected.locator('.candidate-row')).toHaveCount(1);
    await expect(page.locator('[id="btn-remove-systemd-mop.service"]')).toBeVisible();
    await expect(page.locator('#polkit-command-panel')).toBeVisible();
    await expect(page.locator('#polkit-command-text')).toContainText('polkit-rules');
    await expect(page.locator('#btn-save-host-config')).toBeEnabled();

    // Docker candidates: metadata-only discovery, search, and add to draft.
    await page.click('#btn-load-docker-candidates');
    const dockerPanel = page.locator('#docker-candidates-panel');
    await expect(dockerPanel).toBeVisible({ timeout: 10000 });
    const dockerSearch = dockerPanel.locator('.candidate-search');
    await dockerSearch.fill('postgres');
    const postgresRow = dockerPanel
      .locator('.candidate-row')
      .filter({ has: page.locator('.candidate-name', { hasText: /^postgres$/ }) });
    await expect(postgresRow).toContainText('exited');
    await postgresRow.locator('button').click();
    await expect(postgresRow.locator('button')).toHaveText('追加済み');
    const dockerSelected = page.locator('#docker-selected-list');
    await expect(dockerSelected).toContainText('postgres');
    await expect(dockerSelected.locator('.candidate-row')).toHaveCount(1);
    await expect(page.locator('#btn-remove-docker-postgres')).toBeVisible();

    // Save the draft and apply through the existing host settings flow.
    await page.click('#btn-save-host-config');
    await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました', {
      timeout: 10000,
    });
    await page.click('#btn-apply-host-config');
    await expect(page.locator('.banner-success')).toContainText('設定ファイルを更新しました', {
      timeout: 10000,
    });

    const saved = fs.readFileSync(configPath, 'utf8');
    expect(saved).toContain('mop.service');
    expect(saved).toContain('postgres');
  });

  test('admin deletes terminal job history with confirmation and keeps active protection messaging', async ({ page }) => {
    test.setTimeout(90000);
    await ensureLoggedIn(page);

    // Create a fresh terminal job through the hello plugin.
    await page.goto('/hello');
    const hello = page.locator('mop-plugin-hello');
    await expect(hello).toBeVisible({ timeout: 10000 });
    await hello.locator('#btn-ping').click();
    await expect(hello.locator('#output')).toContainText('ジョブを送信しました:', {
      timeout: 10000,
    });

    const jobsRes = await page.request.get('/api/v1/jobs');
    expect(jobsRes.ok()).toBeTruthy();
    const jobsJson = (await jobsRes.json()) as Array<{ id: string }>;
    const jobId = jobsJson[0].id;

    await page.goto('/jobs');
    const jobCard = page.locator(`#job-card-${jobId}`);
    await expect(jobCard).toBeVisible({ timeout: 10000 });
    await expect(jobCard.locator('[data-test="job-status"]')).toContainText('SUCCEEDED', {
      timeout: 25000,
    });
    await expect(jobCard.locator('[data-test="job-trigger"]')).toContainText('手動');

    // Trigger filter hides manual jobs when only automatic jobs are requested.
    await page.locator('#job-trigger-filter').selectOption('automatic');
    await expect(jobCard).toHaveCount(0);
    await page.locator('#job-trigger-filter').selectOption('manual');
    await expect(jobCard).toBeVisible({ timeout: 10000 });
    await page.locator('#job-trigger-filter').selectOption('all');
    await expect(jobCard).toBeVisible({ timeout: 10000 });

    const deleteBtn = jobCard.locator('.job-delete-btn');
    await expect(deleteBtn).toBeVisible();
    await deleteBtn.click();
    const modal = page.locator('#job-delete-modal');
    await expect(modal).toBeVisible();
    await expect(modal).toContainText(jobId);
    await expect(modal).toContainText('監査ログは保持されます');

    // Cancel leaves the history intact.
    await page.click('#btn-cancel-job-delete');
    await expect(modal).toHaveCount(0);
    await expect(jobCard).toBeVisible();

    // Confirm removes the terminal job and shows a success notice.
    await deleteBtn.click();
    await expect(modal).toBeVisible();
    await page.click('#btn-confirm-job-delete');
    await expect(page.locator('#jobs-success-notice')).toContainText('ジョブ履歴を削除しました', {
      timeout: 10000,
    });
    await expect(jobCard).toHaveCount(0);

    // Bulk deletion uses its own confirmation and explains protected jobs.
    await page.goto('/hello');
    await expect(hello).toBeVisible({ timeout: 10000 });
    await hello.locator('#btn-ping').click();
    await expect(hello.locator('#output')).toContainText('ジョブを送信しました:', {
      timeout: 10000,
    });
    const secondJobsRes = await page.request.get('/api/v1/jobs');
    expect(secondJobsRes.ok()).toBeTruthy();
    const secondJobs = (await secondJobsRes.json()) as Array<{ id: string }>;
    const secondJobId = secondJobs[0].id;

    await page.goto('/jobs');
    const secondCard = page.locator(`#job-card-${secondJobId}`);
    await expect(secondCard).toBeVisible({ timeout: 10000 });
    await expect(secondCard.locator('[data-test="job-status"]')).toContainText('SUCCEEDED', {
      timeout: 25000,
    });
    await page.click('#btn-clear-job-history');
    await expect(modal).toBeVisible();
    await expect(modal).toContainText('実行中・待機中のジョブと、通知の送信待ちのジョブは残します');
    await page.click('#btn-confirm-job-delete');
    await expect(page.locator('#jobs-success-notice')).toContainText('件', { timeout: 10000 });
    await expect(secondCard).toHaveCount(0);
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
    await expect(hello).toContainText('Hello プラグイン (mop.hello)');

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
