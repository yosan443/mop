import { test, expect, Page } from '@playwright/test';
import { execSync } from 'child_process';
import fs from 'fs';
import os from 'os';
import path from 'path';

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.13' } });

function createSampleImage(filePath: string) {
  execSync(
    `ffmpeg -f lavfi -i color=c=blue:s=64x64 -frames:v 1 -update 1 "${filePath}" -y`,
    { stdio: 'ignore' }
  );
}

function createSampleMangaArchive(zipPath: string, pageCount: number = 6) {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'form-manga-pages-'));
  try {
    for (let i = 0; i < pageCount; i++) {
      const pagePath = path.join(tmpDir, `page_${String(i).padStart(2, '0')}.jpg`);
      createSampleImage(pagePath);
    }
    execSync(
      `python3 -c "import zipfile, os; zf = zipfile.ZipFile('${zipPath}', 'w'); [zf.write(os.path.join('${tmpDir}', f), f) for f in sorted(os.listdir('${tmpDir}'))]; zf.close()"`,
      { stdio: 'ignore' }
    );
  } finally {
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }
}

function getCbzFiles(dir: string): string[] {
  const found: string[] = [];
  const scan = (d: string) => {
    if (!fs.existsSync(d)) return;
    for (const f of fs.readdirSync(d, { withFileTypes: true })) {
      const full = path.join(d, f.name);
      if (f.isDirectory()) scan(full);
      else if (f.isFile() && f.name.endsWith('.cbz')) found.push(full);
    }
  };
  scan(dir);
  return found;
}

async function ensureLoggedIn(page: Page) {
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

async function openSettingsModal(page: Page, pluginId: string) {
  const btn = page.locator(`#btn-settings-${pluginId.replace(/\./g, '-')}`);
  await expect(btn).toBeVisible({ timeout: 10000 });
  await btn.click();
  await page.waitForURL(`http://127.0.0.1:18999/plugins/${pluginId}`);
  await expect(page.locator('#plugin-settings-page')).toBeVisible({ timeout: 10000 });
}

async function closeModal(page: Page) {
  await page.click('#btn-back-plugins');
  await page.waitForURL('http://127.0.0.1:18999/plugins');
}

async function waitPluginRunning(page: Page, pluginId: string, timeout = 15000) {
  const card = page.locator(`#plugin-card-${pluginId.replace(/\./g, '-')}`);
  await expect(card.locator('.badge-success')).toContainText('RUNNING', { timeout });
}

async function setTextField(page: Page, key: string, value: string) {
  const field = page.locator(`#settings-field-${key}`);
  await expect(field).toBeVisible();
  await field.fill(value);
}

async function setIntField(page: Page, key: string, value: number) {
  const field = page.locator(`#settings-field-${key}`);
  await expect(field).toBeVisible();
  await field.fill(String(value));
}

async function setBoolField(page: Page, key: string, checked: boolean) {
  const field = page.locator(`#settings-field-${key}`);
  await expect(field).toBeVisible();
  if (checked) {
    await field.check();
  } else {
    await field.uncheck();
  }
}

async function setPathList(page: Page, key: string, paths: string[]) {
  const rowInputs = page.locator(`[data-test="path-row-${key}"]`);
  const addBtn = page.locator(`[data-test="btn-add-${key}"]`);
  await expect(addBtn).toBeVisible();

  let current = await rowInputs.count();
  while (current > paths.length) {
    await page.locator(`[data-test="btn-remove-${key}-${current - 1}"]`).click();
    current -= 1;
  }
  while (current < paths.length) {
    await addBtn.click();
    current += 1;
  }
  for (let i = 0; i < paths.length; i++) {
    await rowInputs.nth(i).fill(paths[i]);
  }
}

async function saveDraft(page: Page) {
  await page.click('#btn-save-draft');
  await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました', {
    timeout: 10000,
  });
}

async function applyAndClose(page: Page) {
  await page.click('#btn-apply-settings');
  await page.waitForURL('http://127.0.0.1:18999/plugins', { timeout: 10000 });
}

async function getPluginSettings(page: Page, pluginId: string) {
  const res = await page.request.get(`/api/v1/plugins/${encodeURIComponent(pluginId)}/settings`);
  expect(res.ok()).toBeTruthy();
  return (await res.json()) as {
    applied: Record<string, any>;
    draft: Record<string, any>;
  };
}

async function applySettingsViaApi(page: Page, pluginId: string, settings: Record<string, any>) {
  const res = await page.request.put(`/api/v1/plugins/${encodeURIComponent(pluginId)}/settings`, {
    data: { settings },
  });
  expect(res.ok()).toBeTruthy();
  const applyRes = await page.request.post(
    `/api/v1/plugins/${encodeURIComponent(pluginId)}/settings/apply`
  );
  expect(applyRes.ok()).toBeTruthy();
}

test.describe('M7: Schema-Driven Settings Form and Runtime Status Card', () => {
  const testBaseDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mop-schema-form-'));
  const watchDir = path.join(testBaseDir, 'watch');
  const outputDir = path.join(testBaseDir, 'output');
  const unknownDir = path.join(testBaseDir, 'unknown');
  const workDir = path.join(testBaseDir, 'work');
  const publishDir = path.join(testBaseDir, 'published');

  test.beforeAll(() => {
    fs.mkdirSync(watchDir, { recursive: true });
    fs.mkdirSync(outputDir, { recursive: true });
    fs.mkdirSync(unknownDir, { recursive: true });
    fs.mkdirSync(workDir, { recursive: true });
    fs.mkdirSync(publishDir, { recursive: true });
  });

  test.afterAll(() => {
    try {
      fs.rmSync(testBaseDir, { recursive: true, force: true });
    } catch {}
  });

  test('schema form renders text, boolean, integer, and path-row editors with metadata', async ({ page }) => {
    await ensureLoggedIn(page);
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');
    await page.click('#btn-refresh-plugins');
    await waitPluginRunning(page, 'mop.manga');

    await openSettingsModal(page, 'mop.manga');

    // Raw JSON textarea is gone; the schema-driven form is rendered instead
    await expect(page.locator('#settings-json-input')).toHaveCount(0);

    // string -> text input
    const outputDirField = page.locator('#settings-field-output_dir');
    await expect(outputDirField).toBeVisible();
    await expect(outputDirField).toHaveAttribute('type', 'text');

    // boolean -> checkbox toggle
    const losslessField = page.locator('#settings-field-lossless');
    await expect(losslessField).toBeVisible();
    await expect(losslessField).toHaveAttribute('type', 'checkbox');

    // integer -> number input with constraints
    const workersField = page.locator('#settings-field-workers');
    await expect(workersField).toBeVisible();
    await expect(workersField).toHaveAttribute('type', 'number');

    // array of path strings -> row editor with add/remove
    await expect(page.locator('[data-test="btn-add-watch_dirs"]')).toBeVisible();
    await expect(page.locator('#plugin-settings-page')).toContainText(
      'Directories monitored for incoming manga archives'
    );

    // schema metadata (description / default) is displayed
    const workersDefault = page.locator('[data-test="default-workers"]');
    await expect(workersDefault).toBeVisible();
    await expect(workersDefault).toContainText('初期値');
    await expect(workersDefault).toContainText('2');

    // Add/remove path rows roundtrip in the editor
    const pathRows = page.locator('[data-test="path-row-watch_dirs"]');
    const initialRowCount = await pathRows.count();
    await page.locator('[data-test="btn-add-watch_dirs"]').click();
    await expect(pathRows).toHaveCount(initialRowCount + 1);
    await pathRows.nth(initialRowCount).fill(path.join(testBaseDir, 'draft_row'));
    await page.locator(`[data-test="btn-remove-watch_dirs-${initialRowCount}"]`).click();
    await expect(pathRows).toHaveCount(initialRowCount);

    await closeModal(page);
  });

  test('schema form preserves unknown keys and false/0/empty-array values across save and apply', async ({ page }) => {
    await ensureLoggedIn(page);
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');
    await waitPluginRunning(page, 'mop.manga');

    // Pre-seed applied settings through the API with unknown keys and falsy values
    const settings = {
      watch_dirs: [watchDir],
      output_dir: outputDir,
      unknown_dir: unknownDir,
      work_dir: workDir,
      workers: 2,
      scan_on_start: false,
      legacy_flag: false,
      legacy_zero: 0,
      legacy_tags: [],
    };
    await applySettingsViaApi(page, 'mop.manga', settings);
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');
    await waitPluginRunning(page, 'mop.manga');

    // Reopen through the form: unknown keys are visible as preserved keys
    await openSettingsModal(page, 'mop.manga');
    await expect(page.locator('[data-test="preserved-key-legacy_flag"]')).toBeVisible();
    await expect(page.locator('[data-test="preserved-key-legacy_zero"]')).toBeVisible();
    await expect(page.locator('[data-test="preserved-key-legacy_tags"]')).toBeVisible();
    await expect(page.locator('#settings-field-workers')).toHaveValue('2');

    // Edit a schema-known field, save a draft, and reopen (draft is the edit base)
    await setIntField(page, 'workers', 4);
    await setBoolField(page, 'overwrite', true);
    await saveDraft(page);
    await closeModal(page);

    await openSettingsModal(page, 'mop.manga');
    await expect(page.locator('#settings-field-workers')).toHaveValue('4');
    await expect(page.locator('[data-test="preserved-key-legacy_flag"]')).toBeVisible();

    // Apply: unknown keys and falsy values must survive into applied settings
    await applyAndClose(page);
    await waitPluginRunning(page, 'mop.manga');

    const after = await getPluginSettings(page, 'mop.manga');
    expect(after.applied.workers).toBe(4);
    expect(after.applied.overwrite).toBe(true);
    expect(after.applied.legacy_flag).toBe(false);
    expect(after.applied.legacy_zero).toBe(0);
    expect(after.applied.legacy_tags).toEqual([]);
    expect(after.applied.watch_dirs).toEqual([watchDir]);
  });

  test('optional nullable publish_dir is saved as null when the field is blank', async ({ page }) => {
    await ensureLoggedIn(page);
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');
    await waitPluginRunning(page, 'mop.manga');

    // Feature detection: only run when the manga config.schema declares publish_dir
    const schemaRes = await page.request.post('/api/v1/plugins/mop.manga/rpc', {
      data: { jsonrpc: '2.0', method: 'config.schema', id: 100, params: null },
      headers: { origin: 'http://127.0.0.1:18999' },
    });
    expect(schemaRes.ok()).toBeTruthy();
    const schemaBody = await schemaRes.json();
    const hasPublishDir = !!(schemaBody.result?.properties && schemaBody.result.properties.publish_dir);
    test.skip(!hasPublishDir, 'mop.manga schema does not declare publish_dir yet');

    // Configure publish_dir through the form and apply
    await openSettingsModal(page, 'mop.manga');
    const publishField = page.locator('#settings-field-publish_dir');
    await expect(publishField).toBeVisible();
    await expect(publishField).toHaveValue('');
    await publishField.fill(publishDir);
    await saveDraft(page);
    await applyAndClose(page);
    await waitPluginRunning(page, 'mop.manga');

    let settingsAfterPublish = await getPluginSettings(page, 'mop.manga');
    expect(settingsAfterPublish.applied.publish_dir).toBe(publishDir);

    // Blanking the nullable field must be stored as null (not an empty string)
    await openSettingsModal(page, 'mop.manga');
    const publishReopen = page.locator('#settings-field-publish_dir');
    await expect(publishReopen).toHaveValue(publishDir);
    await publishReopen.fill('');
    await saveDraft(page);
    await applyAndClose(page);
    await waitPluginRunning(page, 'mop.manga');

    settingsAfterPublish = await getPluginSettings(page, 'mop.manga');
    expect(settingsAfterPublish.applied.publish_dir).toBeNull();
  });

  test('status card shows watching count, UTC timestamps, and processed files; hello stays calm', async ({ page }) => {
    await ensureLoggedIn(page);
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');
    await waitPluginRunning(page, 'mop.manga');

    // Drop a real archive into the manga watch dir so the watcher produces an event
    const zipPath = path.join(watchDir, 'status_volume.zip');
    createSampleMangaArchive(zipPath, 6);
    await expect.poll(() => getCbzFiles(outputDir).length, { timeout: 40000 }).toBeGreaterThan(0);
    expect(fs.statSync(getCbzFiles(outputDir)[0]).size).toBeGreaterThan(0);

    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');

    // mop.manga exposes a runtime_status: watching count + processed files
    const mangaCard = page.locator('#plugin-card-mop-manga');
    await expect(mangaCard.locator('[data-test="runtime-status"]')).toBeVisible({ timeout: 15000 });
    await expect(mangaCard.locator('[data-test="runtime-watching"]')).toContainText('監視中');
    await expect(mangaCard.locator('[data-test="runtime-watching"]')).toContainText('1 ディレクトリ');
    await expect(mangaCard.locator('[data-test="runtime-processed"]')).toContainText(/処理済みファイル:\s*1\b/);

    const started = mangaCard.locator('[data-test="runtime-started"]');
    if (await started.isVisible()) {
      await expect(started).toContainText('(UTC)');
    }
    const lastEvent = mangaCard.locator('[data-test="runtime-last-event"]');
    if (await lastEvent.isVisible()) {
      await expect(lastEvent).toContainText('(UTC)');
    }

    // mop.hello does not implement the status RPC: it never reports a watcher
    // status, and an unavailable status must not surface as a failure.
    const helloCard = page.locator('#plugin-card-mop-hello');
    await expect(helloCard.locator('[data-test="runtime-watching"]')).toHaveCount(0);
    await expect(helloCard).not.toContainText('監視中');
    const helloStatusError = helloCard.locator('[data-test="runtime-status-error"]');
    if (await helloStatusError.isVisible()) {
      await expect(helloStatusError).toContainText(/method not found|対応していません|unavailable|unsupported/i);
    }
  });
});
