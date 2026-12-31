import { test, expect } from '@playwright/test';

test.use({ extraHTTPHeaders: { 'x-forwarded-for': '10.0.0.10' } });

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

async function waitPluginRunning(page: any, pluginId: string, timeout = 15000) {
  const card = page.locator(`#plugin-card-${pluginId.replace(/\./g, '-')}`);
  await expect(card.locator('.badge-success')).toContainText('RUNNING', { timeout });
}

async function closeModal(page: any) {
  await page.click('#btn-back-plugins');
  await page.waitForURL('http://127.0.0.1:18999/plugins');
}

async function runHelloPing(page: any) {
  await page.click('#btn-open-ui-mop-hello');
  await page.waitForURL('http://127.0.0.1:18999/hello');
  const customEl = page.locator('mop-plugin-hello');
  await expect(customEl).toBeVisible({ timeout: 10000 });
  await expect(customEl).toContainText('Hello Plugin (mop.hello)');
  await customEl.locator('#btn-ping').click();
  await expect(customEl.locator('#output')).toContainText('Job submitted successfully:', {
    timeout: 10000,
  });
}

test.describe('M7 Plugin Lifecycle: Auto-start, Schema Form Settings, and Consent Modal', () => {
  test('first-party mop.hello auto-starts and the schema form applies a string setting', async ({ page }) => {
    test.setTimeout(120000);
    page.on('console', (msg) => console.log(`[Browser Console] ${msg.type()}: ${msg.text()}`));
    page.on('response', async (res) => {
      if (res.status() >= 400) {
        let text = '';
        try { text = await res.text(); } catch {}
        console.log(`[HTTP Error] ${res.status()} ${res.url()}: ${text}`);
      }
    });

    // 1. Log in or complete initial setup
    await ensureLoggedIn(page);

    // 2. Navigate to Plugins View and scan; first-party plugin must auto-start
    await page.click('#nav-plugins');
    await page.waitForURL('http://127.0.0.1:18999/plugins');

    await page.click('#btn-refresh-plugins');
    const pluginCard = page.locator('#plugin-card-mop-hello');
    await expect(pluginCard).toBeVisible({ timeout: 15000 });
    await expect(pluginCard).toContainText('Hello Plugin');
    await expect(pluginCard).toContainText('v1.1.5');

    // Auto-start: no consent modal / enable button needed for first-party plugins
    await waitPluginRunning(page, 'mop.hello');
    await expect(page.locator('#btn-enable-mop-hello')).toHaveCount(0);

    // 3. job.submit with a non-granted job_type is still rejected (capability check kept)
    const unauthJobRes = await page.request.post('/api/v1/plugins/mop.hello/rpc', {
      data: {
        jsonrpc: '2.0',
        method: 'job.submit',
        params: { job_type: 'unauthorized.job' },
        id: 99,
      },
      headers: {
        origin: 'http://127.0.0.1:18999',
      },
    });
    expect(unauthJobRes.status()).toBe(403);
    const unauthBody = await unauthJobRes.json();
    expect(unauthBody.error.message).toContain('CAPABILITY_REQUIRED');

    // 4. Open the settings modal: schema-driven form (raw JSON textarea removed)
    await openSettingsModal(page, 'mop.hello');
    const greetingField = page.locator('#settings-field-greeting');
    await expect(greetingField).toBeVisible({ timeout: 10000 });
    await expect(page.locator('#settings-json-input')).toHaveCount(0);
    await expect(greetingField).toHaveValue('Hello from mop plugin!');

    // 5. Edit greeting -> Save draft (draft must NOT change the running process)
    await greetingField.fill('Konnichiwa E2E!');
    await page.click('#btn-save-draft');
    await expect(page.locator('.banner-success')).toContainText('下書き設定を保存しました');

    // Show the diff preview
    await page.click('#tab-settings-diff');
    await expect(page.locator('#settings-diff-list')).toBeVisible();
    await expect(page.locator('[data-test="diff-draft"]')).toContainText('Konnichiwa E2E!');

    // Close without applying, then verify the runtime still uses the old greeting
    await closeModal(page);
    await runHelloPing(page);

    await page.click('#nav-jobs');
    await page.waitForURL('http://127.0.0.1:18999/jobs');
    const jobCard = page.locator('.job-card').first();
    await expect(jobCard.locator('[data-test="job-status"]')).toContainText('SUCCEEDED', {
      timeout: 10000,
    });
    await jobCard.click();
    const eventLogs = page.locator('[data-test="job-event-msg"]');
    await expect(
      eventLogs.filter({ hasText: 'Greeting configured: Hello from mop plugin!' })
    ).toBeVisible({ timeout: 5000 });

    // 6. Reopen settings (draft is shown again) and Apply
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');
    await openSettingsModal(page, 'mop.hello');
    const greetingReopen = page.locator('#settings-field-greeting');
    await expect(greetingReopen).toHaveValue('Konnichiwa E2E!');
    await page.click('#tab-settings-diff');
    await expect(page.locator('#settings-diff-list')).toBeVisible();
    await page.click('#btn-apply-settings');
    await page.waitForURL('http://127.0.0.1:18999/plugins', { timeout: 10000 });

    // Plugin restarts and is RUNNING again
    await waitPluginRunning(page, 'mop.hello');

    // 7. Verify the applied greeting is now used by a fresh job
    await page.goto('/hello');
    await page.waitForLoadState('networkidle');
    const customEl = page.locator('mop-plugin-hello');
    await expect(customEl).toBeVisible({ timeout: 10000 });
    await customEl.locator('#btn-ping').click();
    await expect(customEl.locator('#output')).toContainText('Job submitted successfully:', {
      timeout: 10000,
    });

    await page.click('#nav-jobs');
    await page.waitForURL('http://127.0.0.1:18999/jobs');
    const newestJobCard = page.locator('.job-card').first();
    await expect(newestJobCard.locator('[data-test="job-status"]')).toContainText('SUCCEEDED', {
      timeout: 10000,
    });
    await newestJobCard.click();
    const newEventLogs = page.locator('[data-test="job-event-msg"]');
    await expect(
      newEventLogs.filter({ hasText: 'Greeting configured: Konnichiwa E2E!' })
    ).toBeVisible({ timeout: 5000 });
  });

  test('third-party fixture still requires the manual capability consent modal', async ({ page }) => {
    test.setTimeout(60000);

    // 1. Log in and navigate to plugins
    await ensureLoggedIn(page);
    await page.goto('/plugins');
    await page.waitForLoadState('networkidle');

    await page.click('#btn-refresh-plugins');

    // 2. The non-trusted fixture must stay unapproved (enable button visible)
    const fixtureCard = page.locator('#plugin-card-org-example-hello');
    await expect(fixtureCard).toBeVisible({ timeout: 15000 });
    await expect(fixtureCard).toContainText('Third-Party Sample Plugin');
    await expect(fixtureCard).toContainText('v1.0.0');
    await expect(fixtureCard.locator('.badge').first()).toContainText('INSTALLED');

    // 3. Open the same capability consent modal and verify content
    const enableBtn = page.locator('#btn-enable-org-example-hello');
    await expect(enableBtn).toBeVisible();
    await enableBtn.click();

    const consentModal = page.locator('.modal-card');
    await expect(consentModal).toBeVisible();
    await expect(consentModal).toContainText('プラグインの有効化と権限承認');
    await expect(consentModal).toContainText('org.example.hello');
    await expect(consentModal).toContainText('hello.ping');

    // 4. Confirm enablement
    await page.click('#btn-confirm-enable');
    await expect(consentModal).not.toBeVisible();
    await waitPluginRunning(page, 'org.example.hello');
  });
});
