/**
 * Mop Download Plugin UI - Web Component Custom Element (<mop-plugin-download>)
 * Isolated from host internals (no import of Vue, Pinia, or Vue Router).
 * Context: { pluginId, apiBaseUrl, currentUser, theme, callRpc, showNotification }
 */

const PLUGIN_MESSAGES_EN = {
  'HTTP/HTTPS URL からファイルをダウンロードして保存します': 'Download files from HTTP/HTTPS URLs and save them locally',
  'ダウンロードの実行には operator 以上の権限が必要です。一覧の閲覧のみ可能です。': 'Downloading requires the operator role or higher. You can only view the list.',
  'ダウンロード URL (http / https):': 'Download URL (http / https):',
  'ファイル名 (任意、省略時はサーバー/URL から決定):': 'File name (optional; determined from the server or URL when omitted):',
  'ダウンロード開始': 'Start download',
  'ダウンロードジョブ': 'Download jobs',
  '更新': 'Refresh',
  'ジョブを読み込み中...': 'Loading jobs...',
  '実行結果 / エラー': 'Result / error',
  '準備完了。URL を入力してダウンロードを開始してください。': 'Ready. Enter a URL to start a download.',
  'エラー: ダウンロードの実行には operator 以上の権限が必要です': 'Error: downloading requires the operator role or higher',
  'エラー: ダウンロード URL を入力してください': 'Error: enter a download URL',
  'download.url ジョブを送信中...': 'Submitting download.url job...',
  'ジョブ送信完了:\n': 'Job submitted successfully:\n',
  'download.url ジョブを送信しました': 'Submitted the download.url job',
  'ジョブ送信エラー:\n': 'Failed to submit job:\n',
  'キャンセル': 'Cancel',
  'ジョブ {0} のキャンセルを要求しました': 'Requested cancellation of job {0}',
  'キャンセルエラー:\n': 'Cancellation error:\n',
  'ジョブ一覧の取得に失敗しました: {0}': 'Failed to load jobs: {0}',
  'ダウンロードジョブはまだありません': 'No download jobs yet',
  '処理待ち...': 'Waiting to process...',
  '(URL 不明)': '(unknown URL)',
  'ジョブ ID: {0} / 作成者: {1} / {2}': 'Job ID: {0} / Created by: {1} / {2}',
};
const DOWNLOAD_POLL_INTERVAL_MS = 5000;

class MopPluginDownload extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
    this._localeHandler = this.onLocaleChange.bind(this);
    this._outputText = undefined;
    this._context = null;
    this._themeHandler = this.onThemeChange.bind(this);
    this._visibilityHandler = this.onVisibilityChange.bind(this);
    this._pollTimer = null;
    this._jobs = [];
    this._jobDetails = new Map();
    this._refreshing = false;
  }

  get context() {
    return this._context;
  }

  set context(val) {
    this._context = val;
    this.render();
    if (this.isConnected) {
      this.startPolling();
    }
  }

  connectedCallback() {
    window.addEventListener('mop:theme', this._themeHandler);
    window.addEventListener('mop:locale', this._localeHandler);
    document.addEventListener('visibilitychange', this._visibilityHandler);
    this.render();
    this.startPolling();
  }

  disconnectedCallback() {
    window.removeEventListener('mop:theme', this._themeHandler);
    window.removeEventListener('mop:locale', this._localeHandler);
    document.removeEventListener('visibilitychange', this._visibilityHandler);
    this.stopPolling();
  }

  onVisibilityChange() {
    if (document.hidden) {
      this.stopPolling();
    } else if (this.isConnected) {
      this.startPolling();
    }
  }

  onThemeChange(e) {
    if (this._context && e.detail && e.detail.theme) {
      this._context.theme = e.detail.theme;
      this.updateTheme();
    }
  }

  updateTheme() {
    const root = this.shadowRoot.querySelector('.download-plugin-container');
    if (root && this._context) {
      root.setAttribute('data-theme', this._context.theme || 'dark');
    }
  }

  canOperate() {
    const role = this._context && this._context.currentUser && this._context.currentUser.role;
    return role === 'admin' || role === 'operator';
  }

  startPolling() {
    this.stopPolling();
    if (document.hidden) return;
    this.refreshJobs();
    this._pollTimer = setInterval(() => {
      if (!document.hidden) {
        this.refreshJobs();
      }
    }, DOWNLOAD_POLL_INTERVAL_MS);
  }

  stopPolling() {
    if (this._pollTimer !== null) {
      clearInterval(this._pollTimer);
      this._pollTimer = null;
    }
  }


  get currentLocale() {
    const raw = (this._context && this._context.locale) || document.documentElement.lang || (typeof navigator !== 'undefined' && navigator.language) || 'ja';
    return String(raw).toLowerCase().startsWith('ja') ? 'ja' : 'en';
  }

  pick(ja, en) {
    return this.currentLocale === 'ja' ? ja : en;
  }

  tr(ja, params) {
    const template = this.currentLocale === 'en' ? (PLUGIN_MESSAGES_EN[ja] ?? ja) : ja;
    return String(template).replace(/\{(\d+)\}/g, (match, index) => {
      if (!params) return match;
      const value = params[index] !== undefined ? params[index] : params[Number(index)];
      return value !== undefined ? String(value) : match;
    });
  }

  onLocaleChange(e) {
    const next = e && e.detail && e.detail.locale;
    if (next !== 'ja' && next !== 'en') return;
    if (this._context) this._context.locale = next;
    const state = this.captureUiState();
    this.render();
    this.restoreUiState(state);
    this.afterLocaleRender();
  }

  captureUiState() {
    const root = this.shadowRoot;
    const fields = {};
    if (root) {
      root.querySelectorAll('input[id], textarea[id], select[id]').forEach((el) => {
        if (el.type === 'file') return;
        fields[el.id] = { value: el.value, checked: !!el.checked, type: el.type };
      });
    }
    const doctor = root && root.getElementById('doctor-results');
    const removeModal = root && root.getElementById('remove-modal');
    return {
      fields,
      activeTab: this._activeTab,
      doctor: doctor ? {
        display: doctor.style.display,
        statusHtml: root.getElementById('doctor-status-line')?.innerHTML || '',
        checksHtml: root.getElementById('doctor-checks-list')?.innerHTML || '',
      } : null,
      removeOpen: !!(removeModal && removeModal.classList.contains('open')),
    };
  }

  restoreUiState(state) {
    if (!state || !this.shadowRoot) return;
    for (const [id, saved] of Object.entries(state.fields || {})) {
      const el = this.shadowRoot.getElementById(id);
      if (!el) continue;
      if (saved.type === 'checkbox' || saved.type === 'radio') el.checked = saved.checked;
      else el.value = saved.value;
    }
    if (state.activeTab && typeof this.switchTab === 'function') this.switchTab(state.activeTab);
    if (state.doctor) {
      const box = this.shadowRoot.getElementById('doctor-results');
      const status = this.shadowRoot.getElementById('doctor-status-line');
      const checks = this.shadowRoot.getElementById('doctor-checks-list');
      if (box) box.style.display = state.doctor.display;
      if (status) status.innerHTML = state.doctor.statusHtml;
      if (checks) checks.innerHTML = state.doctor.checksHtml;
    }
    if (state.removeOpen) {
      const modal = this.shadowRoot.getElementById('remove-modal');
      if (modal) modal.classList.add('open');
      const torrent = this._pendingRemove && typeof this.findTorrent === 'function' ? this.findTorrent(this._pendingRemove) : null;
      const nameEl = this.shadowRoot.getElementById('remove-modal-name');
      if (torrent && nameEl) nameEl.textContent = torrent.name || torrent.info_hash || this._pendingRemove;
    }
  }

  afterLocaleRender() {
    if (this._jobsLoaded) this.renderJobs();
  }

  render() {
    if (!this.shadowRoot) return;

    const theme = (this._context && this._context.theme) || 'dark';
    const operable = this.canOperate();

    this.shadowRoot.innerHTML = `
      <style>
        :host {
          display: block;
          font-family: inherit;
          color: var(--dl-text, #e3e7e2);
        }
        * { box-sizing: border-box; }
        .download-plugin-container {
          --dl-bg: var(--bg-surface, #171a18);
          --dl-panel: var(--bg-surface-raised, #1e221f);
          --dl-inset: var(--bg-app, #111412);
          --dl-hover: var(--bg-surface-hover, #272c28);
          --dl-border: var(--border-subtle, #2b302c);
          --dl-border-strong: var(--border-medium, #414841);
          --dl-text: var(--text-main, #e3e7e2);
          --dl-muted: var(--text-muted, #9aa39b);
          --dl-accent: var(--primary, #62b28a);
          --dl-accent-bg: var(--primary-surface, rgba(98, 178, 138, 0.14));
          --dl-accent-text: var(--primary-button-text, #0b1710);
          --dl-danger: var(--danger, #e2756b);
          --dl-danger-bg: var(--danger-surface, rgba(226, 117, 107, 0.14));
          --dl-success: var(--success, #6cbd8b);
          --dl-success-bg: var(--success-surface, rgba(108, 189, 139, 0.14));
          --dl-warning: var(--warning, #d6a85f);
          --dl-warning-bg: var(--warning-surface, rgba(214, 168, 95, 0.14));
          background: var(--dl-bg);
          color: var(--dl-text);
          border: 1px solid var(--dl-border);
          border-radius: var(--radius-md, 6px);
          padding: 1rem;
          display: flex;
          flex-direction: column;
          gap: 1rem;
        }
        .download-plugin-container[data-theme="light"] {
          --dl-bg: var(--bg-surface, #fafbf9);
          --dl-panel: var(--bg-surface-raised, #f2f4f1);
          --dl-inset: var(--bg-app, #eceeea);
          --dl-hover: var(--bg-surface-hover, #e5e8e3);
          --dl-border: var(--border-subtle, #d4d9d3);
          --dl-border-strong: var(--border-medium, #aab2a9);
          --dl-text: var(--text-main, #1d2420);
          --dl-muted: var(--text-muted, #555f58);
          --dl-accent: var(--primary, #24734d);
          --dl-accent-bg: var(--primary-surface, rgba(36, 115, 77, 0.1));
          --dl-accent-text: var(--primary-button-text, #ffffff);
          --dl-danger: var(--danger, #a53b32);
          --dl-danger-bg: var(--danger-surface, rgba(165, 59, 50, 0.1));
          --dl-success: var(--success, #246d3e);
          --dl-success-bg: var(--success-surface, rgba(36, 109, 62, 0.1));
          --dl-warning: var(--warning, #8a5a12);
          --dl-warning-bg: var(--warning-surface, rgba(138, 90, 18, 0.1));
        }
        .header {
          display: flex;
          align-items: flex-start;
          justify-content: space-between;
          gap: 0.75rem;
          flex-wrap: wrap;
          padding-bottom: 0.75rem;
          border-bottom: 1px solid var(--dl-border);
        }
        .title-group {
          display: flex;
          align-items: center;
          gap: 0.65rem;
          min-width: 0;
        }
        .icon {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          width: 30px;
          height: 30px;
          flex-shrink: 0;
          border-radius: var(--radius-sm, 4px);
          border: 1px solid var(--dl-border-strong);
          background: var(--dl-accent-bg);
          color: var(--dl-accent);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-weight: 700;
          font-size: 0.85rem;
        }
        h2 { margin: 0; font-size: 1.02rem; font-weight: 650; line-height: 1.3; }
        h3 { margin: 0; font-size: 0.88rem; font-weight: 650; }
        p { margin: 0; color: var(--dl-muted); font-size: 0.78rem; line-height: 1.45; }
        .title-group p { margin-top: 0.15rem; font-size: 0.76rem; }
        .notice {
          padding: 0.55rem 0.7rem;
          border-radius: var(--radius-sm, 4px);
          font-size: 0.78rem;
          background: var(--dl-warning-bg);
          border: 1px solid color-mix(in srgb, var(--dl-warning) 40%, transparent);
          color: var(--dl-warning);
        }
        .form-card {
          display: flex;
          flex-direction: column;
          gap: 0.75rem;
          padding: 0.85rem;
          border-radius: var(--radius-md, 6px);
          background: var(--dl-panel);
          border: 1px solid var(--dl-border);
        }
        .form-group { display: flex; flex-direction: column; gap: 0.3rem; min-width: 0; }
        label { font-size: 0.76rem; font-weight: 600; color: var(--dl-muted); }
        input[type="text"], input[type="url"] {
          width: 100%;
          min-height: 34px;
          background: var(--dl-inset);
          border: 1px solid var(--dl-border-strong);
          border-radius: var(--radius-sm, 4px);
          padding: 0.45rem 0.6rem;
          color: var(--dl-text);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.78rem;
          outline: none;
        }
        input[type="text"]:focus, input[type="url"]:focus {
          border-color: var(--dl-accent);
          box-shadow: 0 0 0 2px var(--dl-accent-bg);
        }
        input:disabled { opacity: 0.55; cursor: not-allowed; }
        .actions-row { display: flex; gap: 0.45rem; align-items: center; flex-wrap: wrap; }
        button {
          font-family: inherit;
          font-size: 0.78rem;
          font-weight: 600;
          border-radius: var(--radius-sm, 4px);
          padding: 0.45rem 0.75rem;
          cursor: pointer;
          border: 1px solid var(--dl-border-strong);
          background: var(--dl-panel);
          color: var(--dl-text);
          transition: background-color 0.15s ease, border-color 0.15s ease;
        }
        button.btn-primary {
          background: var(--dl-accent);
          color: var(--dl-accent-text);
          border-color: var(--dl-accent);
        }
        button.btn-primary:hover:not(:disabled) { filter: brightness(1.06); }
        button.btn-secondary { background: var(--dl-panel); }
        button.btn-secondary:hover:not(:disabled) { background: var(--dl-hover); }
        button:disabled { opacity: 0.5; cursor: not-allowed; }
        button:focus-visible, input:focus-visible {
          outline: 2px solid var(--dl-accent);
          outline-offset: 2px;
        }
        .jobs-header {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: 0.5rem;
        }
        .jobs-list { display: flex; flex-direction: column; gap: 0.55rem; }
        .job-row {
          display: flex;
          flex-direction: column;
          gap: 0.45rem;
          padding: 0.75rem;
          border-radius: var(--radius-md, 6px);
          background: var(--dl-panel);
          border: 1px solid var(--dl-border);
          min-width: 0;
        }
        .job-top {
          display: flex;
          align-items: flex-start;
          justify-content: space-between;
          gap: 0.65rem;
          flex-wrap: wrap;
        }
        .job-title {
          font-size: 0.84rem;
          font-weight: 600;
          overflow-wrap: anywhere;
          min-width: 0;
          flex: 1;
        }
        .job-meta {
          font-size: 0.72rem;
          color: var(--dl-muted);
          overflow-wrap: anywhere;
          font-variant-numeric: tabular-nums;
        }
        .job-meta.job-error { color: var(--dl-danger); }
        .badge {
          display: inline-block;
          padding: 0.1rem 0.4rem;
          border-radius: var(--radius-sm, 4px);
          font-size: 0.66rem;
          font-weight: 700;
          letter-spacing: 0.03em;
          border: 1px solid transparent;
          font-family: var(--font-mono, ui-monospace, monospace);
        }
        .badge-running { background: var(--dl-accent-bg); color: var(--dl-accent); border-color: color-mix(in srgb, var(--dl-accent) 35%, transparent); }
        .badge-queued { background: var(--dl-warning-bg); color: var(--dl-warning); border-color: color-mix(in srgb, var(--dl-warning) 35%, transparent); }
        .badge-succeeded { background: var(--dl-success-bg); color: var(--dl-success); border-color: color-mix(in srgb, var(--dl-success) 35%, transparent); }
        .badge-failed { background: var(--dl-danger-bg); color: var(--dl-danger); border-color: color-mix(in srgb, var(--dl-danger) 35%, transparent); }
        .badge-canceled { background: var(--dl-inset); color: var(--dl-muted); border-color: var(--dl-border); }
        .progress-bar {
          height: 6px;
          border-radius: 3px;
          background: var(--dl-inset);
          border: 1px solid var(--dl-border);
          overflow: hidden;
        }
        .progress-fill {
          height: 100%;
          background: var(--dl-accent);
          transition: width 0.2s ease;
        }
        .output-box {
          background: var(--dl-inset);
          border: 1px solid var(--dl-border);
          border-radius: var(--radius-sm, 4px);
          padding: 0.65rem 0.75rem;
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.74rem;
          min-height: 56px;
          max-height: 220px;
          overflow-y: auto;
          white-space: pre-wrap;
          overflow-wrap: anywhere;
          color: var(--dl-muted);
        }
        .output-section { display: flex; flex-direction: column; gap: 0.35rem; }
        .output-label { font-size: 0.74rem; font-weight: 600; color: var(--dl-muted); }
        .empty {
          padding: 0.85rem;
          text-align: center;
          color: var(--dl-muted);
          font-size: 0.78rem;
          border: 1px dashed var(--dl-border);
          border-radius: var(--radius-md, 6px);
        }
        @media (max-width: 640px) {
          .download-plugin-container { padding: 0.75rem; }
          .job-top { flex-direction: column; }
        }
      </style>

      <div class="download-plugin-container" data-theme="${theme}">
        <div class="header">
          <div class="title-group">
            <span class="icon">D</span>
            <div>
              <h2>${this.pick('URL ダウンローダー (mop.download)', 'URL Downloader (mop.download)')}</h2>
              <p>${this.tr('HTTP/HTTPS URL からファイルをダウンロードして保存します')}</p>
            </div>
          </div>
        </div>

        ${operable ? '' : '<div class="notice" data-test="download-permission-notice">' + this.tr('ダウンロードの実行には operator 以上の権限が必要です。一覧の閲覧のみ可能です。') + '</div>'}

        <div class="form-card">
          <div class="form-group">
            <label for="download-url">${this.tr('ダウンロード URL (http / https):')}</label>
            <input type="url" id="download-url" data-test="download-url" placeholder="https://example.com/archive.zip" ${operable ? '' : 'disabled'} />
          </div>
          <div class="form-group">
            <label for="download-filename">${this.tr('ファイル名 (任意、省略時はサーバー/URL から決定):')}</label>
            <input type="text" id="download-filename" data-test="download-filename" placeholder="archive.zip" ${operable ? '' : 'disabled'} />
          </div>
          <div class="actions-row">
            <button id="btn-download-submit" data-test="btn-download-submit" class="btn-primary" ${operable ? '' : 'disabled'}>${this.tr('ダウンロード開始')}</button>
          </div>
        </div>

        <div class="jobs-header">
          <h3>${this.tr('ダウンロードジョブ')}</h3>
          <button id="btn-refresh-jobs" data-test="btn-refresh-jobs" class="btn-secondary">${this.tr('更新')}</button>
        </div>
        <div id="download-jobs" class="jobs-list" data-test="download-jobs">
          <div class="empty">${this.tr('ジョブを読み込み中...')}</div>
        </div>

        <div class="output-section">
          <p class="output-label">${this.tr('実行結果 / エラー')}</p>
          <div id="output" class="output-box" data-test="download-output" role="status">${this.tr('準備完了。URL を入力してダウンロードを開始してください。')}</div>
        </div>
      </div>
    `;

    this.bindEvents();
    if (this._outputText !== undefined) this.setOutput(this._outputText);
  }

  bindEvents() {
    this.shadowRoot.getElementById('btn-download-submit')?.addEventListener('click', () => this.submitDownload());
    this.shadowRoot.getElementById('download-url')?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && this.canOperate()) this.submitDownload();
    });
    this.shadowRoot.getElementById('btn-refresh-jobs')?.addEventListener('click', () => this.refreshJobs());
    this.shadowRoot.getElementById('download-jobs')?.addEventListener('click', (e) => {
      const target = e.target;
      if (target && target.getAttribute && target.getAttribute('data-action') === 'cancel') {
        const jobId = target.getAttribute('data-job-id');
        if (jobId) this.cancelJob(jobId);
      }
    });
  }

  setOutput(text) {
    this._outputText = text;
    const el = this.shadowRoot.getElementById('output');
    if (el) el.textContent = text;
  }

  async submitDownload() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext または callRpc が利用できません', 'Error: PluginContext or callRpc is not available'));
      return;
    }
    if (!this.canOperate()) {
      this.setOutput(this.tr('エラー: ダウンロードの実行には operator 以上の権限が必要です'));
      return;
    }
    const urlInput = this.shadowRoot.getElementById('download-url');
    const filenameInput = this.shadowRoot.getElementById('download-filename');
    const url = (urlInput?.value || '').trim();
    const filename = (filenameInput?.value || '').trim();
    if (!url) {
      this.setOutput(this.tr('エラー: ダウンロード URL を入力してください'));
      return;
    }

    const button = this.shadowRoot.getElementById('btn-download-submit');
    if (button) button.disabled = true;
    try {
      this.setOutput(this.tr('download.url ジョブを送信中...'));
      const params = { url };
      if (filename) params.filename = filename;
      const res = await this._context.callRpc('job.submit', {
        job_type: 'download.url',
        params,
      });
      this.setOutput(this.tr('ジョブ送信完了:\n') + JSON.stringify(res, null, 2));
      if (urlInput) urlInput.value = '';
      if (filenameInput) filenameInput.value = '';
      if (this._context.showNotification) {
        this._context.showNotification('success', this.tr('download.url ジョブを送信しました'));
      }
      await this.refreshJobs();
    } catch (e) {
      this.setOutput(this.tr('ジョブ送信エラー:\n') + (e.message || String(e)));
    } finally {
      if (button) button.disabled = !this.canOperate();
    }
  }

  async cancelJob(jobId) {
    if (!this._context || !this._context.callRpc) return;
    try {
      await this._context.callRpc('job.cancel', { job_id: jobId });
      this.setOutput(this.tr('ジョブ {0} のキャンセルを要求しました', [jobId]));
      await this.refreshJobs();
    } catch (e) {
      this.setOutput(this.tr('キャンセルエラー:\n') + (e.message || String(e)));
    }
  }

  async refreshJobs() {
    if (this._refreshing || !this.shadowRoot) return;
    this._refreshing = true;
    try {
      const res = await fetch('/api/v1/jobs', { credentials: 'include' });
      if (res.status === 401) {
        return;
      }
      if (!res.ok) {
        throw new Error(`Failed to fetch jobs (${res.status})`);
      }
      const all = await res.json();
      const jobs = (Array.isArray(all) ? all : [])
        .filter((j) => j.plugin_id === 'mop.download' || j.kind === 'download.url')
        .sort((a, b) => String(b.created_at).localeCompare(String(a.created_at)))
        .slice(0, 30);

      const details = new Map();
      await Promise.all(
        jobs.map(async (job) => {
          if (job.status !== 'running' && job.status !== 'queued') return;
          try {
            const dres = await fetch(`/api/v1/jobs/${encodeURIComponent(job.id)}`, {
              credentials: 'include',
            });
            if (!dres.ok) return;
            const detail = await dres.json();
            const events = Array.isArray(detail.events) ? detail.events : [];
            let progress = null;
            let message = null;
            for (const ev of events) {
              let pct = null;
              if (ev.data_json) {
                try {
                  const data = JSON.parse(ev.data_json);
                  if (typeof data.percent === 'number') pct = data.percent;
                } catch {}
              }
              if (pct !== null) {
                progress = pct;
                message = ev.message;
              }
            }
            if (progress !== null || message !== null) {
              details.set(job.id, { progress, message });
            }
          } catch {}
        })
      );
      this._jobs = jobs;
      this._jobDetails = details;
      this._jobsLoaded = true;
      this.renderJobs();
    } catch (e) {
      const container = this.shadowRoot?.getElementById('download-jobs');
      if (container && !this._jobs.length) {
        container.innerHTML = `<div class="empty">${this.escapeHtml(this.tr('ジョブ一覧の取得に失敗しました: {0}', [e.message || String(e)]))}</div>`;
      }
    } finally {
      this._refreshing = false;
    }
  }

  renderJobs() {
    const container = this.shadowRoot?.getElementById('download-jobs');
    if (!container) return;
    if (!this._jobs.length) {
      container.innerHTML = `<div class="empty" data-test="download-jobs-empty">${this.escapeHtml(this.tr('ダウンロードジョブはまだありません'))}</div>`;
      return;
    }

    const operable = this.canOperate();
    container.innerHTML = this._jobs
      .map((job) => {
        const detail = this._jobDetails.get(job.id);
        let params = {};
        try {
          params = JSON.parse(job.params_json || '{}');
          if (params.params && typeof params.params === 'object') params = params.params;
        } catch {}
        const url = params.url ? String(params.url) : this.tr('(URL 不明)');
        const filename = params.filename ? String(params.filename) : '';
        const isActive = job.status === 'running' || job.status === 'queued';
        const pct = detail && typeof detail.progress === 'number' ? detail.progress : null;
        const message = detail && detail.message ? detail.message : '';
        const cancelBtn =
          operable && isActive
            ? `<button class="btn-secondary" data-action="cancel" data-job-id="${this.escapeHtml(job.id)}" data-test="download-cancel-btn">${this.escapeHtml(this.tr('キャンセル'))}</button>`
            : '';
        return `
          <div class="job-row" data-test="download-job-row" data-job-id="${this.escapeHtml(job.id)}">
            <div class="job-top">
              <div class="job-title">${this.escapeHtml(filename || url)}</div>
              <div style="display: flex; gap: 8px; align-items: center;">
                <span class="badge badge-${this.escapeHtml(job.status)}" data-test="download-job-status">${this.escapeHtml(String(job.status).toUpperCase())}</span>
                ${cancelBtn}
              </div>
            </div>
            ${filename ? `<div class="job-meta">URL: ${this.escapeHtml(url)}</div>` : ''}
            ${
              isActive
                ? `<div class="progress-bar"><div class="progress-fill" style="width: ${pct !== null ? Math.max(0, Math.min(100, pct)) : 0}%"></div></div>
                   <div class="job-meta" data-test="download-job-progress">${this.escapeHtml(message || (pct !== null ? pct + '%' : this.tr('処理待ち...')))}</div>`
                : ''
            }
            ${job.error ? `<div class="job-meta job-error" data-test="download-job-error">${this.escapeHtml(job.error)}</div>` : ''}
            <div class="job-meta">${this.escapeHtml(this.tr('ジョブ ID: {0} / 作成者: {1} / {2}', [job.id, job.created_by || '', job.created_at || '']))}</div>
          </div>
        `;
      })
      .join('');
  }

  escapeHtml(value) {
    return String(value ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }
}

if (!customElements.get('mop-plugin-download')) {
  customElements.define('mop-plugin-download', MopPluginDownload);
}

export default MopPluginDownload;
