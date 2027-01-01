import { test, expect } from '@playwright/test';
import { execSync } from 'child_process';
import fs from 'fs';
import os from 'os';
import path from 'path';

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.12' } });

function createSampleVideo(filePath: string, durationSec: number = 1) {
  execSync(
    `ffmpeg -f lavfi -i testsrc=duration=${durationSec}:size=160x120:rate=10 -c:v libx264 "${filePath}" -y`,
    { stdio: 'ignore' }
  );
}

function createSlowSampleVideo(filePath: string) {
  execSync(
    `ffmpeg -f lavfi -i testsrc=duration=90:size=320x240:rate=10 -c:v libx264 -preset ultrafast "${filePath}" -y`,
    { stdio: 'ignore' }
  );
}

function createSampleMangaArchive(zipPath: string, pageCount: number = 6) {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'coexist-manga-pages-'));
  try {
    for (let i = 0; i < pageCount; i++) {
      const pagePath = path.join(tmpDir, `page_${String(i).padStart(2, '0')}.jpg`);
      execSync(
        `ffmpeg -f lavfi -i color=c=blue:s=64x64 -frames:v 1 -update 1 "${pagePath}" -y`,
        { stdio: 'ignore' }
      );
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

test.describe('M5/M7: Video Plugin Full Lifecycle, Schema-Form Settings & Coexistence E2E', () => {
  const testBaseDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mop-video-test-'));
  const videoWatchDir = path.join(testBaseDir, 'video_watch');
  const videoOutputDir = path.join(testBaseDir, 'video_output');
  const videoWorkDir = path.join(testBaseDir, 'video_work');

  const sharedWatchDir = path.join(testBaseDir, 'shared_watch');
  const mangaCoexistOutDir = path.join(testBaseDir, 'manga_coexist_out');
  const mangaCoexistWorkDir = path.join(testBaseDir, 'manga_coexist_work');
  const videoCoexistOutDir = path.join(testBaseDir, 'video_coexist_out');
  const videoCoexistWorkDir = path.join(testBaseDir, 'video_coexist_work');

  test.beforeAll(() => {
    fs.mkdirSync(videoWatchDir, { recursive: true });
    fs.mkdirSync(videoOutputDir, { recursive: true });
    fs.mkdirSync(videoWorkDir, { recursive: true });

    fs.mkdirSync(sharedWatchDir, { recursive: true });
    fs.mkdirSync(mangaCoexistOutDir, { recursive: true });
    fs.mkdirSync(mangaCoexistWorkDir, { recursive: true });
    fs.mkdirSync(videoCoexistOutDir, { recursive: true });
    fs.mkdirSync(videoCoexistWorkDir, { recursive: true });
  });

  test.afterAll(() => {
    try {
      fs.rmSync(testBaseDir, { recursive: true, force: true });
    } catch {}
  });

  test('mop.video: auto-start, schema-form validation rejection, transcode, and watcher conversion', async ({ page }) => {
    test.setTimeout(120000);

    // 1. Log in or complete initial setup
    await ensureLoggedIn(page);

    // 2. Navigate to Plugins View and scan; mop.video is first-party so it auto-starts
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');

    await page.click('#btn-refresh-plugins');
    const videoCard = page.locator('#plugin-card-mop-video');
    await expect(videoCard).toBeVisible({ timeout: 15000 });
    await expect(videoCard).toContainText('動画変換');
    await expect(videoCard).toContainText('v1.2.5');

    await waitPluginRunning(page, 'mop.video');
    await expect(page.locator('#btn-enable-mop-video')).toHaveCount(0);

    // 3. Open Custom Element UI and run Doctor diagnosis (ffmpeg & libx265)
    await page.click('#btn-open-ui-mop-video');
    await page.waitForURL('http://127.0.0.1:18999/video');

    const customEl = page.locator('mop-plugin-video');
    await expect(customEl).toBeVisible({ timeout: 10000 });
    await expect(customEl).toContainText('動画プラグイン (mop.video)');

    const doctorBtn = customEl.locator('#btn-run-doctor-header');
    await expect(doctorBtn).toBeVisible();
    await doctorBtn.click();

    const doctorResults = customEl.locator('#doctor-results');
    await expect(doctorResults).toBeVisible({ timeout: 10000 });
    await expect(doctorResults).toContainText('正常');
    const outputBox = customEl.locator('#output');
    await expect(outputBox).toContainText('"status": "ok"', { timeout: 10000 });
    await expect(outputBox).toContainText('libx265');

    // 4. Settings validation through the schema form: overlapping layout must be rejected
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');

    await openSettingsModal(page, 'mop.video');
    await expect(page.locator('#settings-json-input')).toHaveCount(0);

    await setPathList(page, 'watch_dirs', [path.join(testBaseDir, 'overlap')]);
    await setTextField(page, 'video_dir', path.join(testBaseDir, 'overlap/nested_video'));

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
    await expect(page).toHaveURL(/\/plugins\/mop\.(manga|video)$/);

    // 5. Fix the settings through the same form session and apply valid values
    await page.click('#tab-settings-edit');
    await setPathList(page, 'watch_dirs', [videoWatchDir]);
    await setTextField(page, 'video_dir', videoOutputDir);
    await setTextField(page, 'work_dir', videoWorkDir);
    await setIntField(page, 'workers', 1);
    await setTextField(page, 'preset', 'ultrafast');
    await setIntField(page, 'crf', 28);
    await setBoolField(page, 'overwrite', true);
    await setBoolField(page, 'scan_on_start', false);

    await saveDraftAndApply(page);

    await waitPluginRunning(page, 'mop.video');

    // 6. Manual transcode of synthetic video via UI
    const manualVideoPath = path.join(testBaseDir, 'manual_clip_01.mkv');
    createSampleVideo(manualVideoPath, 1);
    expect(fs.existsSync(manualVideoPath)).toBe(true);

    await page.click('#btn-open-ui-mop-video');
    await page.waitForURL('http://127.0.0.1:18999/video');

    const convertInput = customEl.locator('#convert-input');
    await expect(convertInput).toBeVisible();
    await convertInput.fill(manualVideoPath);

    const submitConvertBtn = customEl.locator('#btn-convert-submit');
    await submitConvertBtn.click();
    await expect(customEl.locator('#output')).toContainText('ジョブ送信完了:', { timeout: 10000 });

    // Verify job in Jobs view reaches SUCCEEDED
    await page.goto('/jobs');
    await page.waitForLoadState('networkidle');

    const jobCard = page.locator('.job-card').first();
    await expect(jobCard).toBeVisible({ timeout: 10000 });
    await expect(jobCard.locator('.job-kind')).toContainText('video.convert');
    await expect(jobCard.locator('[data-test="job-status"]')).toContainText('SUCCEEDED', { timeout: 30000 });

    // Verify MP4 output exists in videoOutputDir
    const expectedManualMp4 = path.join(videoOutputDir, 'manual_clip_01.mp4');
    await expect.poll(() => fs.existsSync(expectedManualMp4), { timeout: 15000 }).toBe(true);
    expect(fs.statSync(expectedManualMp4).size).toBeGreaterThan(0);

    // 7. Watcher automatic transcode
    const watcherVideoPath = path.join(videoWatchDir, 'auto_clip_02.mkv');
    createSampleVideo(watcherVideoPath, 1);
    expect(fs.existsSync(watcherVideoPath)).toBe(true);

    const expectedAutoMp4 = path.join(videoOutputDir, 'auto_clip_02.mp4');
    // Watcher waits for file stabilization, then encodes to HEVC MP4
    await expect.poll(() => fs.existsSync(expectedAutoMp4), { timeout: 30000 }).toBe(true);
    expect(fs.statSync(expectedAutoMp4).size).toBeGreaterThan(0);

    // Watcher transcodes are visible as automatic jobs.
    await page.goto('/jobs');
    await page.locator('#job-trigger-filter').selectOption('automatic');
    const autoVideoJob = page.locator('.job-card').filter({ hasText: 'video.convert' }).first();
    await expect(autoVideoJob).toBeVisible({ timeout: 10000 });
    await expect(autoVideoJob.locator('[data-test="job-trigger"]')).toContainText('自動');
  });

  test('Coexistence: mop.manga and mop.video simultaneously watch the same directory without conflict', async ({ page }) => {
    test.setTimeout(120000);

    // 1. Ensure logged in and navigate to Plugins View
    await ensureLoggedIn(page);
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');

    await page.click('#btn-refresh-plugins');
    const mangaCard = page.locator('#plugin-card-mop-manga');
    await expect(mangaCard).toBeVisible({ timeout: 15000 });
    const videoCard = page.locator('#plugin-card-mop-video');
    await expect(videoCard).toBeVisible({ timeout: 15000 });
    await waitPluginRunning(page, 'mop.manga');
    await waitPluginRunning(page, 'mop.video');

    // 2. Configure mop.manga to watch sharedWatchDir through the schema form
    const mangaSettingsBtn = page.locator('#btn-settings-mop-manga');
    await expect(mangaSettingsBtn).toBeVisible({ timeout: 10000 });
    await mangaSettingsBtn.click();

    await page.click('#tab-settings-edit');
    await setPathList(page, 'watch_dirs', [sharedWatchDir]);
    await setTextField(page, 'output_dir', mangaCoexistOutDir);
    await setTextField(page, 'unknown_dir', path.join(testBaseDir, 'manga_coexist_unknown'));
    await setTextField(page, 'work_dir', mangaCoexistWorkDir);
    await setIntField(page, 'workers', 1);
    await setBoolField(page, 'overwrite', true);
    await setBoolField(page, 'scan_on_start', false);

    await saveDraftAndApply(page);
    await waitPluginRunning(page, 'mop.manga');

    // 3. Configure mop.video to watch sharedWatchDir through the schema form
    const videoSettingsBtn = page.locator('#btn-settings-mop-video');
    await expect(videoSettingsBtn).toBeVisible();
    await videoSettingsBtn.click();

    await page.click('#tab-settings-edit');
    await setPathList(page, 'watch_dirs', [sharedWatchDir]);
    await setTextField(page, 'video_dir', videoCoexistOutDir);
    await setTextField(page, 'work_dir', videoCoexistWorkDir);
    await setIntField(page, 'workers', 1);
    await setTextField(page, 'preset', 'ultrafast');
    await setIntField(page, 'crf', 28);
    await setBoolField(page, 'overwrite', true);
    await setBoolField(page, 'scan_on_start', false);

    await saveDraftAndApply(page);
    await waitPluginRunning(page, 'mop.video');

    // 4. Place both a Manga ZIP archive and a Video MKV file into sharedWatchDir
    const mangaFile = path.join(sharedWatchDir, 'coexist_manga.zip');
    const videoFile = path.join(sharedWatchDir, 'coexist_video.mkv');
    createSampleMangaArchive(mangaFile, 6);
    createSampleVideo(videoFile, 1);

    expect(fs.existsSync(mangaFile)).toBe(true);
    expect(fs.existsSync(videoFile)).toBe(true);

    // Helpers to scan directory recursively
    const findByExt = (dir: string, ext: string) => {
      const found: string[] = [];
      const scan = (d: string) => {
        if (!fs.existsSync(d)) return;
        for (const f of fs.readdirSync(d, { withFileTypes: true })) {
          const full = path.join(d, f.name);
          if (f.isDirectory()) scan(full);
          else if (f.isFile() && f.name.endsWith(ext)) found.push(full);
        }
      };
      scan(dir);
      return found;
    };

    // 5. Verify outputs are generated in their respective directories
    await expect.poll(() => findByExt(mangaCoexistOutDir, '.cbz').length, { timeout: 40000 }).toBeGreaterThan(0);
    await expect.poll(() => findByExt(videoCoexistOutDir, '.mp4').length, { timeout: 40000 }).toBeGreaterThan(0);

    const cbzList = findByExt(mangaCoexistOutDir, '.cbz');
    const mp4List = findByExt(videoCoexistOutDir, '.mp4');
    expect(fs.statSync(cbzList[0]).size).toBeGreaterThan(0);
    expect(fs.statSync(mp4List[0]).size).toBeGreaterThan(0);

    // 6. Invariant check: input files in sharedWatchDir were NOT deleted or corrupted
    expect(fs.existsSync(mangaFile)).toBe(true);
    expect(fs.existsSync(videoFile)).toBe(true);
  });

  test('mop.video: stopping a running job via the Jobs UI cancels ffmpeg, cleans temp files, and keeps the original', async ({ page }) => {
    test.setTimeout(120000);
    await ensureLoggedIn(page);

    const slowInput = path.join(testBaseDir, 'slow_cancel_clip.mkv');
    const slowOutput = path.join(videoCoexistOutDir, 'slow_cancel_clip.mp4');
    createSlowSampleVideo(slowInput);
    expect(fs.existsSync(slowInput)).toBe(true);
    expect(fs.existsSync(slowOutput)).toBe(false);

    // Submit a deliberately slow transcode through the plugin RPC proxy.
    const submitRes = await page.request.post('/api/v1/plugins/mop.video/rpc', {
      headers: { origin: 'http://127.0.0.1:18999' },
      data: {
        jsonrpc: '2.0',
        id: 1,
        method: 'job.submit',
        params: {
          job_type: 'video.convert',
          params: { input: slowInput, preset: 'veryslow', crf: 28, delete_original: true },
        },
      },
    });
    expect(submitRes.ok()).toBeTruthy();
    const submitJson = (await submitRes.json()) as any;
    expect(submitJson.error).toBeUndefined();
    const jobId = submitJson.result.job_id as string;
    expect(jobId).toBeTruthy();

    await page.goto('/jobs');
    const jobCard = page.locator(`#job-card-${jobId}`);
    await expect(jobCard).toBeVisible({ timeout: 10000 });
    await expect(jobCard.locator('[data-test="job-status"]')).not.toContainText('SUCCEEDED');
    const stopBtn = page.locator(`#btn-stop-job-${jobId}`);
    await expect(stopBtn).toBeVisible({ timeout: 10000 });
    await expect(stopBtn).toContainText('停止');
    await stopBtn.click();

    const modal = page.locator('#job-stop-modal');
    await expect(modal).toBeVisible();
    await expect(modal).toContainText('一時ファイルは削除されます');
    await expect(modal).toContainText('既存の出力ファイル');
    await page.click('#btn-cancel-job-stop');
    await expect(modal).toHaveCount(0);
    await expect(jobCard).toBeVisible();

    await expect(stopBtn).toBeVisible();
    await stopBtn.click();
    await expect(modal).toBeVisible();
    await page.click('#btn-confirm-job-stop');
    await expect(page.locator('#jobs-success-notice')).toContainText('停止要求を送信しました', {
      timeout: 10000,
    });
    await expect(jobCard.locator('[data-test="job-status"]')).toContainText('CANCELED', {
      timeout: 30000,
    });

    // The original is kept, no final output is produced, and ffmpeg's temp file is removed.
    expect(fs.existsSync(slowInput)).toBe(true);
    expect(fs.existsSync(slowOutput)).toBe(false);
    const workEntries = fs.existsSync(videoCoexistWorkDir)
      ? fs.readdirSync(videoCoexistWorkDir)
      : [];
    expect(workEntries.filter((name) => name.startsWith('.tmp'))).toEqual([]);
  });
});
