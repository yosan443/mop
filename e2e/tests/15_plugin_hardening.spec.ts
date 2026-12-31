import { test, expect } from '@playwright/test';
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const mediaRoot = path.resolve(__dirname, '../../target/e2e-media');
const downloadsDir = path.join(mediaRoot, 'downloads');
const externalDir = path.join(mediaRoot, 'external-download');
const readonlyDir = path.join(mediaRoot, 'readonly-download');
const missingDir = path.join(mediaRoot, 'must-not-be-created');

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.15' } });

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

async function openSettings(page: any, pluginId: string) {
  await page.goto('/plugins');
  await page.waitForLoadState('networkidle');
  const btn = page.locator(`#btn-settings-${pluginId.replace(/\./g, '-')}`);
  await expect(btn).toBeVisible({ timeout: 10000 });
  await btn.click();
  await page.waitForURL(`http://127.0.0.1:18999/plugins/${pluginId}`);
  const pageRoot = page.locator('#plugin-settings-page');
  await expect(pageRoot).toBeVisible({ timeout: 10000 });
  return pageRoot;
}

async function saveAndApply(page: any) {
  await page.click('#btn-save-draft');
  await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました');
  await page.click('#tab-settings-diff');
  await page.click('#btn-apply-settings');
}

test.describe('Plugin hardening: directory policy, upload validation, queue, diagnostics and rollback', () => {
  test('dashboard exposes plugin shortcuts without emoji clutter', async ({ page }) => {
    await ensureLoggedIn(page);
    await page.goto('/');
    await expect(page.locator('#plugin-shortcuts')).toBeVisible({ timeout: 10000 });
    await expect(page.locator('#plugin-shortcut-mop-download')).toBeVisible();
    await expect(page.locator('#plugin-shortcut-mop-torrent')).toBeVisible();
    await page.locator('#plugin-shortcut-mop-torrent').click();
    await page.waitForURL('http://127.0.0.1:18999/torrent');
    await expect(page.locator('mop-plugin-torrent')).toBeVisible({ timeout: 10000 });
  });

  test('download settings reject missing dirs without creation, accept existing external dirs, and roll back doctor failures', async ({ page }) => {
    test.setTimeout(120000);
    await ensureLoggedIn(page);
    fs.rmSync(missingDir, { recursive: true, force: true });
    fs.chmodSync(readonlyDir, 0o755);

    // Missing directory is rejected and never auto-created.
    let modal = await openSettings(page, 'mop.download');
    const field = page.locator('#settings-field-download_dir');
    await expect(field).toBeVisible({ timeout: 10000 });
    await field.fill(missingDir);
    await saveAndApply(page);
    await expect(modal.locator('.banner-error')).toContainText('must already exist', { timeout: 10000 });
    await expect(modal.locator('.banner-error')).toContainText('never created automatically');
    expect(fs.existsSync(missingDir)).toBe(false);

    // Fix the draft to a write failure directory: validation passes, doctor
    // fails after restart, and the host restores the previous applied settings.
    await page.click('#tab-settings-edit');
    await field.fill(readonlyDir);
    fs.chmodSync(readonlyDir, 0o555);
    await page.click('#btn-save-draft');
    await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました');
    await page.click('#tab-settings-diff');
    await page.click('#btn-apply-settings');
    await expect(modal.locator('.banner-error')).toContainText('doctor check failed', { timeout: 30000 });
    await expect(modal.locator('.banner-error')).toContainText('Previous settings restored');
    fs.chmodSync(readonlyDir, 0o755);

    const settingsRes = await page.request.get('/api/v1/plugins/mop.download/settings');
    expect(settingsRes.ok()).toBe(true);
    const settingsBody = await settingsRes.json();
    const applied = settingsBody.applied ?? settingsBody.applied_settings ?? settingsBody;
    expect(JSON.stringify(applied)).not.toContain(readonlyDir);
    await page.click('#btn-back-plugins');
    await page.waitForURL('http://127.0.0.1:18999/plugins');

    // Existing external directory is accepted and applied.
    modal = await openSettings(page, 'mop.download');
    await page.locator('#settings-field-download_dir').fill(externalDir);
    await saveAndApply(page);
    await page.waitForURL('http://127.0.0.1:18999/plugins', { timeout: 30000 });
    await expect(
      page.locator('#plugin-card-mop-download .badge-success')
    ).toContainText('RUNNING', { timeout: 20000 });

    // Restore the default managed directory.
    modal = await openSettings(page, 'mop.download');
    await page.locator('#settings-field-download_dir').fill(downloadsDir);
    await saveAndApply(page);
    await page.waitForURL('http://127.0.0.1:18999/plugins', { timeout: 30000 });
    await expect(
      page.locator('#plugin-card-mop-download .badge-success')
    ).toContainText('RUNNING', { timeout: 20000 });
  });

  test('torrent upload validates .torrent bytes, queues additions, and exposes diagnostics', async ({ page }) => {
    test.setTimeout(120000);
    await ensureLoggedIn(page);
    await page.goto('/torrent');
    await page.waitForLoadState('networkidle');
    const customEl = page.locator('mop-plugin-torrent');
    await expect(customEl).toBeVisible({ timeout: 10000 });
    const input = customEl.locator('[data-test="torrent-file"]');
    await expect(input).toBeVisible();

    // Invalid upload is rejected before enqueueing.
    await input.setInputFiles({
      name: 'invalid.torrent',
      mimeType: 'application/x-bittorrent',
      buffer: Buffer.from('this is not a torrent'),
    });
    await customEl.locator('[data-test="btn-torrent-add"]').click();
    await expect(customEl.locator('[data-test="torrent-output"]')).toContainText('not a valid .torrent file', {
      timeout: 10000,
    });

    // Minimal valid single-file torrent.
    const pieces = Buffer.alloc(20, 0);
    const info = Buffer.concat([
      Buffer.from('d6:lengthi1e4:name12:test.torrent12:piece lengthi16384e6:pieces20:'),
      pieces,
      Buffer.from('e'),
    ]);
    const torrent = Buffer.concat([
      Buffer.from('d8:announce27:http://127.0.0.1:1/announce4:info'),
      info,
      Buffer.from('e'),
    ]);
    await input.setInputFiles({
      name: 'valid.torrent',
      mimeType: 'application/x-bittorrent',
      buffer: torrent,
    });
    await customEl.locator('[data-test="btn-torrent-add"]').click();
    await expect(customEl.locator('[data-test="torrent-output"]')).toContainText('追加リクエストを受け付けました', {
      timeout: 10000,
    });
    const additionRow = customEl.locator('[data-test="torrent-addition-row"]').first();
    await expect(additionRow).toBeVisible({ timeout: 10000 });
    await expect(additionRow.locator('[data-test="torrent-addition-status"]')).toContainText('追加済み', {
      timeout: 20000,
    });

    // Diagnostics endpoint reports uTP/transport state.
    const rpcRes = await page.request.post('/api/v1/plugins/mop.torrent/rpc', {
      data: {
        jsonrpc: '2.0',
        method: 'torrents.diagnostics',
        params: {},
        id: 1,
      },
      headers: { origin: 'http://127.0.0.1:18999' },
    });
    expect(rpcRes.ok()).toBe(true);
    const rpcBody = await rpcRes.json();
    expect(rpcBody.result.session_ready).toBe(true);
    expect(rpcBody.result.enable_utp).toBe(true);

    // The added torrent has a working diagnostics button in the UI.
    const diagBtn = customEl.locator('[data-test="torrent-diagnostics-btn"]').first();
    await expect(diagBtn).toBeVisible({ timeout: 15000 });
    await diagBtn.click();
    await expect(customEl.locator('[data-test="torrent-output"]')).toContainText('"enable_utp": true', {
      timeout: 10000,
    });

    // Dismiss the finished addition record.
    await additionRow.locator('[data-test="btn-dismiss-addition"]').click();
    await expect(additionRow).toHaveCount(0, { timeout: 10000 });
  });
});
