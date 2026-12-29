/**
 * Mop Download Plugin UI - Web Component Custom Element (<mop-plugin-download>)
 * Isolated from host internals (no import of Vue, Pinia, or Vue Router).
 * Context: { pluginId, apiBaseUrl, currentUser, theme, callRpc, showNotification }
 */
class MopPluginDownload extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
    this._context = null;
    this._themeHandler = this.onThemeChange.bind(this);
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
  }

  connectedCallback() {
    window.addEventListener('mop:theme', this._themeHandler);
    this.render();
    this.startPolling();
  }

  disconnectedCallback() {
    window.removeEventListener('mop:theme', this._themeHandler);
    this.stopPolling();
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
    this.refreshJobs();
    this._pollTimer = setInterval(() => this.refreshJobs(), 2000);
  }

  stopPolling() {
    if (this._pollTimer !== null) {
      clearInterval(this._pollTimer);
      this._pollTimer = null;
    }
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
          color: var(--text-color, #f1f5f9);
        }
        .download-plugin-container {
          background: rgba(30, 41, 59, 0.7);
          border: 1px solid rgba(255, 255, 255, 0.1);
          border-radius: 12px;
          padding: 24px;
          backdrop-filter: blur(12px);
          display: flex;
          flex-direction: column;
          gap: 20px;
        }
        .download-plugin-container[data-theme="light"] {
          background: rgba(255, 255, 255, 0.9);
          color: #0f172a;
          border-color: rgba(0, 0, 0, 0.1);
        }
        .header {
          display: flex;
          align-items: center;
          justify-content: space-between;
          border-bottom: 1px solid rgba(255, 255, 255, 0.08);
          padding-bottom: 16px;
        }
        .download-plugin-container[data-theme="light"] .header {
          border-bottom-color: rgba(0, 0, 0, 0.08);
        }
        .title-group {
          display: flex;
          align-items: center;
          gap: 12px;
        }
        .icon { font-size: 30px; }
        h2 {
          margin: 0;
          font-size: 1.25rem;
          font-weight: 600;
        }
        p {
          margin: 0;
          color: #94a3b8;
          font-size: 0.88rem;
        }
        .download-plugin-container[data-theme="light"] p {
          color: #64748b;
        }
        .form-card {
          display: flex;
          flex-direction: column;
          gap: 14px;
          padding: 16px;
          border-radius: 10px;
          background: rgba(255, 255, 255, 0.03);
          border: 1px solid rgba(255, 255, 255, 0.08);
        }
        .download-plugin-container[data-theme="light"] .form-card {
          background: #f8fafc;
          border-color: #e2e8f0;
        }
        .form-group {
          display: flex;
          flex-direction: column;
          gap: 6px;
        }
        label {
          font-size: 0.85rem;
          font-weight: 500;
        }
        input[type="text"], input[type="url"] {
          background: rgba(15, 23, 42, 0.6);
          border: 1px solid rgba(255, 255, 255, 0.12);
          border-radius: 6px;
          padding: 8px 12px;
          color: inherit;
          font-size: 0.9rem;
        }
        .download-plugin-container[data-theme="light"] input {
          background: #ffffff;
          border-color: #cbd5e1;
          color: #0f172a;
        }
        .actions-row {
          display: flex;
          gap: 12px;
          align-items: center;
        }
        button.btn-primary {
          background: linear-gradient(135deg, #8b5cf6, #7c3aed);
          color: white;
          border: none;
          border-radius: 8px;
          padding: 10px 18px;
          font-size: 0.9rem;
          font-weight: 500;
          cursor: pointer;
        }
        button.btn-primary:disabled {
          opacity: 0.5;
          cursor: not-allowed;
        }
        button.btn-secondary {
          background: rgba(255, 255, 255, 0.1);
          color: inherit;
          border: 1px solid rgba(255, 255, 255, 0.1);
          border-radius: 8px;
          padding: 6px 12px;
          font-size: 0.82rem;
          cursor: pointer;
        }
        .download-plugin-container[data-theme="light"] button.btn-secondary {
          background: #e2e8f0;
          border-color: #cbd5e1;
          color: #1e293b;
        }
        .notice {
          padding: 10px 12px;
          border-radius: 8px;
          font-size: 0.85rem;
          background: rgba(245, 158, 11, 0.15);
          border: 1px solid rgba(245, 158, 11, 0.35);
          color: #fbbf24;
        }
        .jobs-header {
          display: flex;
          align-items: center;
          justify-content: space-between;
        }
        .jobs-list {
          display: flex;
          flex-direction: column;
          gap: 10px;
        }
        .job-row {
          display: flex;
          flex-direction: column;
          gap: 6px;
          padding: 12px;
          border-radius: 8px;
          background: rgba(15, 23, 42, 0.5);
          border: 1px solid rgba(255, 255, 255, 0.07);
        }
        .download-plugin-container[data-theme="light"] .job-row {
          background: #ffffff;
          border-color: #e2e8f0;
        }
        .job-top {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: 12px;
        }
        .job-title {
          font-size: 0.88rem;
          font-weight: 500;
          word-break: break-all;
        }
        .job-meta {
          font-size: 0.78rem;
          color: #94a3b8;
          word-break: break-all;
        }
        .download-plugin-container[data-theme="light"] .job-meta {
          color: #64748b;
        }
        .badge {
          display: inline-block;
          padding: 2px 8px;
          border-radius: 4px;
          font-size: 0.72rem;
          font-weight: 600;
        }
        .badge-running { background: rgba(59, 130, 246, 0.2); color: #60a5fa; }
        .badge-queued { background: rgba(245, 158, 11, 0.2); color: #fbbf24; }
        .badge-succeeded { background: rgba(34, 197, 94, 0.2); color: #4ade80; }
        .badge-failed { background: rgba(239, 68, 68, 0.2); color: #f87171; }
        .badge-canceled { background: rgba(148, 163, 184, 0.2); color: #cbd5e1; }
        .progress-bar {
          height: 6px;
          border-radius: 3px;
          background: rgba(255, 255, 255, 0.08);
          overflow: hidden;
        }
        .progress-fill {
          height: 100%;
          background: linear-gradient(90deg, #8b5cf6, #a78bfa);
          transition: width 0.2s ease;
        }
        .output-box {
          background: rgba(15, 23, 42, 0.7);
          border: 1px solid rgba(255, 255, 255, 0.08);
          border-radius: 8px;
          padding: 14px;
          font-family: monospace;
          font-size: 0.85rem;
          min-height: 70px;
          white-space: pre-wrap;
          word-break: break-all;
          color: #a78bfa;
        }
        .download-plugin-container[data-theme="light"] .output-box {
          background: #f8fafc;
          border-color: #e2e8f0;
          color: #6d28d9;
        }
        .empty {
          padding: 14px;
          text-align: center;
          color: #94a3b8;
          font-size: 0.85rem;
        }
      </style>

      <div class="download-plugin-container" data-theme="${theme}">
        <div class="header">
          <div class="title-group">
            <span class="icon">⬇️</span>
            <div>
              <h2>URL Downloader (mop.download)</h2>
              <p>HTTP/HTTPS URL からファイルをダウンロードして保存します</p>
            </div>
          </div>
        </div>

        ${operable ? '' : '<div class="notice" data-test="download-permission-notice">ダウンロードの実行には operator 以上の権限が必要です。一覧の閲覧のみ可能です。</div>'}

        <div class="form-card">
          <div class="form-group">
            <label for="download-url">ダウンロード URL (http / https):</label>
            <input type="url" id="download-url" data-test="download-url" placeholder="https://example.com/archive.zip" ${operable ? '' : 'disabled'} />
          </div>
          <div class="form-group">
            <label for="download-filename">ファイル名 (任意、省略時はサーバー/URL から決定):</label>
            <input type="text" id="download-filename" data-test="download-filename" placeholder="archive.zip" ${operable ? '' : 'disabled'} />
          </div>
          <div class="actions-row">
            <button id="btn-download-submit" data-test="btn-download-submit" class="btn-primary" ${operable ? '' : 'disabled'}>ダウンロード開始</button>
          </div>
        </div>

        <div class="jobs-header">
          <h3 style="margin: 0; font-size: 1rem;">ダウンロードジョブ</h3>
          <button id="btn-refresh-jobs" data-test="btn-refresh-jobs" class="btn-secondary">更新</button>
        </div>
        <div id="download-jobs" class="jobs-list" data-test="download-jobs">
          <div class="empty">ジョブを読み込み中...</div>
        </div>

        <div>
          <p style="margin-bottom: 6px; font-weight: 500;">実行結果 / エラー:</p>
          <div id="output" class="output-box" data-test="download-output">準備完了。URL を入力してダウンロードを開始してください。</div>
        </div>
      </div>
    `;

    this.bindEvents();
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
    const el = this.shadowRoot.getElementById('output');
    if (el) el.textContent = text;
  }

  async submitDownload() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput('Error: PluginContext or callRpc not available');
      return;
    }
    if (!this.canOperate()) {
      this.setOutput('エラー: ダウンロードの実行には operator 以上の権限が必要です');
      return;
    }
    const urlInput = this.shadowRoot.getElementById('download-url');
    const filenameInput = this.shadowRoot.getElementById('download-filename');
    const url = (urlInput?.value || '').trim();
    const filename = (filenameInput?.value || '').trim();
    if (!url) {
      this.setOutput('エラー: ダウンロード URL を入力してください');
      return;
    }

    const button = this.shadowRoot.getElementById('btn-download-submit');
    if (button) button.disabled = true;
    try {
      this.setOutput('download.url ジョブを送信中...');
      const params = { url };
      if (filename) params.filename = filename;
      const res = await this._context.callRpc('job.submit', {
        job_type: 'download.url',
        params,
      });
      this.setOutput('ジョブ送信完了:\n' + JSON.stringify(res, null, 2));
      if (urlInput) urlInput.value = '';
      if (filenameInput) filenameInput.value = '';
      if (this._context.showNotification) {
        this._context.showNotification('success', 'download.url ジョブを送信しました');
      }
      await this.refreshJobs();
    } catch (e) {
      this.setOutput('ジョブ送信エラー:\n' + (e.message || String(e)));
    } finally {
      if (button) button.disabled = !this.canOperate();
    }
  }

  async cancelJob(jobId) {
    if (!this._context || !this._context.callRpc) return;
    try {
      await this._context.callRpc('job.cancel', { job_id: jobId });
      this.setOutput(`ジョブ ${jobId} のキャンセルを要求しました`);
      await this.refreshJobs();
    } catch (e) {
      this.setOutput('キャンセルエラー:\n' + (e.message || String(e)));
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
      this.renderJobs();
    } catch (e) {
      const container = this.shadowRoot?.getElementById('download-jobs');
      if (container && !this._jobs.length) {
        container.innerHTML = `<div class="empty">ジョブ一覧の取得に失敗しました: ${this.escapeHtml(e.message || String(e))}</div>`;
      }
    } finally {
      this._refreshing = false;
    }
  }

  renderJobs() {
    const container = this.shadowRoot?.getElementById('download-jobs');
    if (!container) return;
    if (!this._jobs.length) {
      container.innerHTML = '<div class="empty" data-test="download-jobs-empty">ダウンロードジョブはまだありません</div>';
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
        const url = params.url ? String(params.url) : '(URL 不明)';
        const filename = params.filename ? String(params.filename) : '';
        const isActive = job.status === 'running' || job.status === 'queued';
        const pct = detail && typeof detail.progress === 'number' ? detail.progress : null;
        const message = detail && detail.message ? detail.message : '';
        const cancelBtn =
          operable && isActive
            ? `<button class="btn-secondary" data-action="cancel" data-job-id="${this.escapeHtml(job.id)}" data-test="download-cancel-btn">キャンセル</button>`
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
                   <div class="job-meta" data-test="download-job-progress">${this.escapeHtml(message || (pct !== null ? pct + '%' : '処理待ち...'))}</div>`
                : ''
            }
            ${job.error ? `<div class="job-meta" style="color: #f87171;" data-test="download-job-error">${this.escapeHtml(job.error)}</div>` : ''}
            <div class="job-meta">ジョブ ID: ${this.escapeHtml(job.id)} / 作成者: ${this.escapeHtml(job.created_by || '')} / ${this.escapeHtml(job.created_at || '')}</div>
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
