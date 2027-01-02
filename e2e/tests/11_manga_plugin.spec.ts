import { test, expect } from '@playwright/test';
import { execSync } from 'child_process';
import fs from 'fs';
import os from 'os';
import path from 'path';

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.11' } });

function createSampleImage(filePath: string) {
  execSync(
    `ffmpeg -f lavfi -i color=c=blue:s=64x64 -frames:v 1 -update 1 "${filePath}" -y`,
    { stdio: 'ignore' }
  );
}

function createSampleMangaArchive(zipPath: string, pageCount: number = 6) {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'manga-pages-'));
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
  await expect(page.locator('#plugin-settings-page')).toBeVisible({ timeout: 10000 });
}

async function waitPluginRunning(page: any, pluginId: string, timeout = 15000) {
  const card = page.locator(`#plugin-card-${pluginId.replace(/\./g, '-')}`);
  await expect(card.locator('.badge-success')).toContainText('RUNNING', { timeout });
}

// Schema-form field helpers (M7 form replaces the raw JSON textarea)
async function setTextField(page: any, key: string, value: string) {
  const field = page.locator(`#settings-field-${key}`);
  await expect(field).toBeVisible();
  await field.fill(value);
}

async function setIntField(page: any, key: string, value: number) {
  const field = page.locator(`#settings-field-${key}`);
  await expect(field).toBeVisible();
  await field.fill(String(value));
}

async function setBoolField(page: any, key: string, checked: boolean) {
  const field = page.locator(`#settings-field-${key}`);
  await expect(field).toBeVisible();
  if (checked) {
    await field.check();
  } else {
    await field.uncheck();
  }
}

async function setPathList(page: any, key: string, paths: string[]) {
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

async function saveDraftAndApply(page: any) {
  await page.click('#btn-save-draft');
  await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました', {
    timeout: 10000,
  });
  await page.click('#tab-settings-diff');
  await expect(page.locator('#settings-diff-list')).toBeVisible();
  await page.click('#btn-apply-settings');
  await page.waitForURL('http://127.0.0.1:18999/plugins', { timeout: 10000 });
}

test.describe('M5/M7: Manga Plugin Full Lifecycle, Schema-Form Settings & Watcher E2E', () => {
  const testBaseDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mop-manga-test-'));
  const watchDir = path.join(testBaseDir, 'watch');
  const outputDir = path.join(testBaseDir, 'output');
  const unknownDir = path.join(testBaseDir, 'unknown');
  const workDir = path.join(testBaseDir, 'work');

  test.beforeAll(() => {
    fs.mkdirSync(watchDir, { recursive: true });
    fs.mkdirSync(outputDir, { recursive: true });
    fs.mkdirSync(unknownDir, { recursive: true });
    fs.mkdirSync(workDir, { recursive: true });
  });

  test.afterAll(() => {
    try {
      fs.rmSync(testBaseDir, { recursive: true, force: true });
    } catch {}
  });

  test('mop.manga: auto-start, schema-form validation rejection, manual convert, and watcher conversion', async ({ page }) => {
    test.setTimeout(150000);

    // 1. Log in or complete initial setup
    await ensureLoggedIn(page);

    // 2. Navigate to Plugins View and scan; mop.manga is first-party so it auto-starts
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');

    await page.click('#btn-refresh-plugins');
    const mangaCard = page.locator('#plugin-card-mop-manga');
    await expect(mangaCard).toBeVisible({ timeout: 15000 });
    await expect(mangaCard).toContainText('漫画変換');
    await expect(mangaCard).toContainText('v1.2.6');

    await waitPluginRunning(page, 'mop.manga');
    await expect(page.locator('#btn-enable-mop-manga')).toHaveCount(0);

    // 3. Open the Custom Element UI and run Doctor diagnosis
    await page.click('#btn-open-ui-mop-manga');
    await page.waitForURL('http://127.0.0.1:18999/manga');

    const customEl = page.locator('mop-plugin-manga');
    await expect(customEl).toBeVisible({ timeout: 10000 });
    await expect(customEl).toContainText('漫画プラグイン (mop.manga)');

    const doctorBtn = customEl.locator('#btn-run-doctor-header');
    await expect(doctorBtn).toBeVisible();
    await doctorBtn.click();

    const doctorResults = customEl.locator('#doctor-results');
    await expect(doctorResults).toBeVisible({ timeout: 10000 });
    await expect(doctorResults).toContainText('正常');
    const outputBox = customEl.locator('#output');
    await expect(outputBox).toContainText('"status": "ok"', { timeout: 10000 });

    // 4. Settings validation through the schema form: overlapping layout must be rejected
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');

    await openSettingsModal(page, 'mop.manga');
    const jsonInput = page.locator('#settings-json-input');
    await expect(jsonInput).toHaveCount(0);

    await setPathList(page, 'watch_dirs', [path.join(testBaseDir, 'overlap')]);
    await setTextField(page, 'output_dir', path.join(testBaseDir, 'overlap/nested_out'));

    await page.click('#btn-save-draft');
    await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました', {
      timeout: 10000,
    });

    await page.click('#tab-settings-diff');
    await expect(page.locator('#settings-diff-list')).toBeVisible();

    await page.click('#btn-apply-settings');
    const errorBanner = page.locator('.banner-error');
    await expect(errorBanner).toBeVisible({ timeout: 10000 });
    await expect(errorBanner).toContainText('overlap');
    // Settings page stays open on apply failure
    await expect(page).toHaveURL(/\/plugins\/mop\.(manga|video)$/);

    // 5. Fix the settings through the same form session and apply valid values
    await page.click('#tab-settings-edit');
    await setPathList(page, 'watch_dirs', [watchDir]);
    await setTextField(page, 'output_dir', outputDir);
    await setTextField(page, 'unknown_dir', unknownDir);
    await setTextField(page, 'work_dir', workDir);
    await setIntField(page, 'workers', 1);
    await setBoolField(page, 'overwrite', true);
    await setBoolField(page, 'scan_on_start', false);

    await saveDraftAndApply(page);

    await waitPluginRunning(page, 'mop.manga');

    // 6. Manual conversion of a real ZIP archive via UI
    const manualZipPath = path.join(testBaseDir, 'manual_volume_01.zip');
    createSampleMangaArchive(manualZipPath, 6);
    expect(fs.existsSync(manualZipPath)).toBe(true);

    await page.click('#btn-open-ui-mop-manga');
    await page.waitForURL('http://127.0.0.1:18999/manga');

    const convertInput = customEl.locator('#convert-input');
    await expect(convertInput).toBeVisible();
    await convertInput.fill(manualZipPath);

    const submitConvertBtn = customEl.locator('#btn-convert-submit');
    await submitConvertBtn.click();
    await expect(customEl.locator('#output')).toContainText('ジョブ送信完了:', { timeout: 10000 });

    // Verify job in Jobs view reaches SUCCEEDED
    await page.goto('/jobs');
    await page.waitForLoadState('networkidle');

    const jobCard = page.locator('.job-card').first();
    await expect(jobCard).toBeVisible({ timeout: 10000 });
    await expect(jobCard.locator('.job-kind')).toContainText('manga.convert');
    await expect(jobCard.locator('[data-test="job-status"]')).toContainText('SUCCEEDED', { timeout: 25000 });

    // Helper to find any generated CBZ in directory tree
    const getCbzFiles = (dir: string) => {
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
    };

    // Verify CBZ output exists in outputDir
    await expect.poll(() => getCbzFiles(outputDir).length, { timeout: 20000 }).toBeGreaterThan(0);
    const cbzFiles = getCbzFiles(outputDir);
    expect(fs.statSync(cbzFiles[0]).size).toBeGreaterThan(0);

    // 7. Watcher automatic conversion
    const watcherZipPath = path.join(watchDir, 'auto_volume_02.zip');
    createSampleMangaArchive(watcherZipPath, 6);
    expect(fs.existsSync(watcherZipPath)).toBe(true);

    // Watcher waits for file stabilization, then processes to outputDir
    await expect.poll(() => getCbzFiles(outputDir).length, { timeout: 25000 }).toBeGreaterThan(1);
    const updatedCbzFiles = getCbzFiles(outputDir);
    expect(updatedCbzFiles.length).toBeGreaterThanOrEqual(2);
    for (const f of updatedCbzFiles) {
      expect(fs.statSync(f).size).toBeGreaterThan(0);
    }

    // Watcher conversions are visible as automatic jobs and can be filtered.
    await page.goto('/jobs');
    await page.locator('#job-trigger-filter').selectOption('automatic');
    const autoMangaJob = page.locator('.job-card').filter({ hasText: 'manga.convert' }).first();
    await expect(autoMangaJob).toBeVisible({ timeout: 10000 });
    await expect(autoMangaJob.locator('[data-test="job-trigger"]')).toContainText('自動');

    // 8. Batch conversion via UI (target directory with 1 file -> UI batch submit -> SUCCEEDED)
    const batchIncomingDir = path.join(testBaseDir, 'batch_incoming');
    fs.mkdirSync(batchIncomingDir, { recursive: true });
    const batchZipPath = path.join(batchIncomingDir, 'batch_volume_03.zip');
    createSampleMangaArchive(batchZipPath, 6);
    expect(fs.existsSync(batchZipPath)).toBe(true);

    await page.goto('/manga');
    await page.waitForLoadState('networkidle');

    const batchTabBtn = customEl.locator('#tab-batch');
    await expect(batchTabBtn).toBeVisible({ timeout: 10000 });
    await batchTabBtn.click();

    const batchInput = customEl.locator('#batch-input');
    await expect(batchInput).toBeVisible();
    await batchInput.fill(batchIncomingDir);

    const submitBatchBtn = customEl.locator('#btn-batch-submit');
    await submitBatchBtn.click();
    await expect(customEl.locator('#output')).toContainText('ジョブ送信完了:', { timeout: 10000 });

    // Verify batch job in Jobs view reaches SUCCEEDED
    await page.goto('/jobs');
    await page.waitForLoadState('networkidle');

    const batchJobCard = page.locator('.job-card').filter({ hasText: 'manga.batch' }).first();
    await expect(batchJobCard).toBeVisible({ timeout: 10000 });
    await expect(batchJobCard.locator('[data-test="job-status"]')).toContainText('SUCCEEDED', { timeout: 30000 });

    // Verify CBZ from batch exists in outputDir
    await expect.poll(() => getCbzFiles(outputDir).length, { timeout: 25000 }).toBeGreaterThan(2);
    const finalCbzFiles = getCbzFiles(outputDir);
    expect(finalCbzFiles.length).toBeGreaterThanOrEqual(3);
    for (const f of finalCbzFiles) {
      expect(fs.statSync(f).size).toBeGreaterThan(0);
    }
  });
});
