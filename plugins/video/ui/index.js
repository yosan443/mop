/**
 * Mop Video Plugin UI - Web Component Custom Element (<mop-plugin-video>)
 * Isolated from host internals (no import of Vue, Pinia, or Vue Router).
 * Context: { pluginId, apiBaseUrl, currentUser, theme, callRpc, showNotification }
 */
class MopPluginVideo extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
    this._context = null;
    this._activeTab = 'convert';
    this._themeHandler = this.onThemeChange.bind(this);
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
  }

  disconnectedCallback() {
    window.removeEventListener('mop:theme', this._themeHandler);
  }

  onThemeChange(e) {
    if (this._context && e.detail && e.detail.theme) {
      this._context.theme = e.detail.theme;
      this.updateTheme();
    }
  }

  updateTheme() {
    const root = this.shadowRoot.querySelector('.video-plugin-container');
    if (root && this._context) {
      root.setAttribute('data-theme', this._context.theme || 'dark');
    }
  }

  render() {
    if (!this.shadowRoot) return;

    const theme = (this._context && this._context.theme) || 'dark';

    this.shadowRoot.innerHTML = `
      <style>
        :host {
          display: block;
          font-family: var(--font-sans, system-ui, sans-serif);
          color: var(--mop-text, #ecefe9);
        }
        * { box-sizing: border-box; }
        .video-plugin-container {
          --pl-bg: var(--mop-surface, #171b18);
          --pl-raised: var(--mop-surface-raised, #1e231f);
          --pl-inset: var(--mop-bg, #111411);
          --pl-hover: var(--mop-surface-hover, #252b26);
          --pl-border: var(--mop-border, #2b322d);
          --pl-border-strong: var(--mop-border-strong, #3d4640);
          --pl-text: var(--mop-text, #ecefe9);
          --pl-muted: var(--mop-text-muted, #9da69e);
          --pl-dim: var(--mop-text-dim, #778078);
          --pl-accent: var(--mop-accent, #6aa88b);
          --pl-accent-soft: var(--mop-accent-soft, rgba(106, 168, 139, 0.13));
          --pl-accent-contrast: var(--mop-accent-contrast, #0c1711);
          --pl-success: var(--mop-success, #74b993);
          --pl-success-soft: var(--mop-success-soft, rgba(116, 185, 147, 0.12));
          --pl-warning: var(--mop-warning, #d2a35f);
          --pl-danger: var(--mop-danger, #df8077);
          background: var(--pl-bg);
          color: var(--pl-text);
          border: 1px solid var(--pl-border);
          border-radius: 8px;
          padding: 18px;
          display: flex;
          flex-direction: column;
          gap: 16px;
        }
        .video-plugin-container[data-theme="light"] {
          --pl-bg: #ffffff;
          --pl-raised: #f0f2ee;
          --pl-inset: #f3f4f1;
          --pl-hover: #e8ece6;
          --pl-border: #d9ded7;
          --pl-border-strong: #b9c2b9;
          --pl-text: #1a201c;
          --pl-muted: #566057;
          --pl-dim: #7b857d;
          --pl-accent: #4f8767;
          --pl-accent-soft: rgba(79, 135, 103, 0.10);
          --pl-accent-contrast: #ffffff;
          --pl-success: #3f825d;
          --pl-success-soft: rgba(63, 130, 93, 0.10);
          --pl-warning: #9a6b24;
          --pl-danger: #b44940;
        }
        .header {
          display: flex;
          align-items: flex-start;
          justify-content: space-between;
          gap: 12px;
          flex-wrap: wrap;
          padding-bottom: 12px;
          border-bottom: 1px solid var(--pl-border);
        }
        .title-group {
          display: flex;
          align-items: center;
          gap: 10px;
          min-width: 0;
        }
        .icon {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          width: 30px;
          height: 30px;
          flex-shrink: 0;
          border-radius: 4px;
          border: 1px solid var(--pl-border-strong);
          background: var(--pl-accent-soft);
          color: var(--pl-accent);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.82rem;
          font-weight: 700;
        }
        h2 {
          margin: 0;
          font-size: 1rem;
          font-weight: 650;
          line-height: 1.3;
        }
        h3 { margin: 0; font-size: 0.86rem; font-weight: 650; }
        p {
          margin: 0;
          color: var(--pl-muted);
          font-size: 0.78rem;
          line-height: 1.5;
        }
        .title-group p { margin-top: 2px; }
        .tab-bar {
          display: flex;
          gap: 4px;
          border-bottom: 1px solid var(--pl-border);
          padding-bottom: 8px;
          overflow-x: auto;
        }
        .tab-btn {
          background: transparent;
          border: 1px solid transparent;
          border-radius: 4px;
          color: var(--pl-muted);
          padding: 7px 11px;
          font-family: inherit;
          font-size: 0.78rem;
          font-weight: 500;
          white-space: nowrap;
          cursor: pointer;
          transition: background-color 140ms ease, color 140ms ease;
        }
        .tab-btn:hover { color: var(--pl-text); background: var(--pl-hover); }
        .tab-btn.active {
          color: var(--pl-accent);
          background: var(--pl-accent-soft);
          border-color: color-mix(in srgb, var(--pl-accent) 32%, transparent);
        }
        .tab-content {
          display: none;
          flex-direction: column;
          gap: 12px;
          padding: 14px;
          background: var(--pl-raised);
          border: 1px solid var(--pl-border);
          border-radius: 6px;
        }
        .tab-content.active { display: flex; }
        .form-group { display: flex; flex-direction: column; gap: 5px; }
        label { font-size: 0.78rem; font-weight: 500; color: var(--pl-text); }
        input[type="text"], input[type="password"] {
          width: 100%;
          min-height: 34px;
          background: var(--pl-inset);
          border: 1px solid var(--pl-border-strong);
          border-radius: 4px;
          padding: 7px 9px;
          color: var(--pl-text);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.78rem;
          outline: none;
        }
        input[type="text"]:focus, input[type="password"]:focus {
          border-color: var(--pl-accent);
          box-shadow: 0 0 0 2px var(--pl-accent-soft);
        }
        .checkbox-group {
          display: flex;
          align-items: center;
          gap: 8px;
          font-size: 0.78rem;
        }
        .checkbox-group input { accent-color: var(--pl-accent); }
        .actions-row { display: flex; gap: 8px; flex-wrap: wrap; align-items: center; }
        button.btn-primary, button.btn-secondary {
          font-family: inherit;
          font-size: 0.78rem;
          font-weight: 600;
          border-radius: 4px;
          padding: 8px 12px;
          cursor: pointer;
          border: 1px solid var(--pl-border-strong);
          transition: background-color 140ms ease, border-color 140ms ease;
        }
        button.btn-primary {
          background: var(--pl-accent);
          border-color: var(--pl-accent);
          color: var(--pl-accent-contrast);
        }
        button.btn-primary:hover:not(:disabled) { filter: brightness(1.05); }
        button.btn-secondary {
          background: var(--pl-raised);
          color: var(--pl-text);
        }
        button.btn-secondary:hover:not(:disabled) { background: var(--pl-hover); }
        button:disabled { opacity: 0.5; cursor: not-allowed; }
        button:focus-visible, input:focus-visible {
          outline: 2px solid var(--pl-accent);
          outline-offset: 2px;
        }
        .output-box {
          background: var(--pl-inset);
          border: 1px solid var(--pl-border);
          border-radius: 4px;
          padding: 10px 12px;
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.74rem;
          min-height: 80px;
          max-height: 260px;
          overflow-y: auto;
          white-space: pre-wrap;
          overflow-wrap: anywhere;
          color: var(--pl-muted);
        }
        .doctor-card {
          padding: 12px;
          border-radius: 6px;
          background: var(--pl-inset);
          border: 1px solid var(--pl-border);
          display: flex;
          flex-direction: column;
          gap: 8px;
          font-size: 0.78rem;
          overflow-wrap: anywhere;
        }
        .badge {
          display: inline-block;
          padding: 2px 7px;
          border-radius: 4px;
          font-size: 0.68rem;
          font-weight: 700;
          font-family: var(--font-mono, ui-monospace, monospace);
        }
        .badge-ok {
          background: var(--pl-success-soft);
          color: var(--pl-success);
          border: 1px solid color-mix(in srgb, var(--pl-success) 35%, transparent);
        }
        @media (max-width: 640px) {
          .video-plugin-container { padding: 12px; }
          .header { flex-direction: column; align-items: stretch; }
        }
      </style>

      <div class="video-plugin-container" data-theme="${theme}">
        <div class="header">
          <div class="title-group">
            <span class="icon">V</span>
            <div>
              <h2>Video Plugin (mop.video)</h2>
              <p>HEVC MP4 Transcoder & Directory Watcher</p>
            </div>
          </div>
          <div>
            <button id="btn-run-doctor-header" class="btn-secondary">FFmpeg 診断</button>
          </div>
        </div>

        <div class="tab-bar">
          <button class="tab-btn active" data-tab="convert" id="tab-convert">単一変換 (video.convert)</button>
          <button class="tab-btn" data-tab="batch" id="tab-batch">一括変換 (video.batch)</button>
          <button class="tab-btn" data-tab="inspect" id="tab-inspect">動画検査 (video.inspect)</button>
          <button class="tab-btn" data-tab="doctor" id="tab-doctor">FFmpeg 診断 (doctor)</button>
          <button class="tab-btn" data-tab="watcher" id="tab-watcher">監視・設定</button>
        </div>

        <!-- Tab 1: video.convert -->
        <div class="tab-content active" id="pane-convert">
          <div class="form-group">
            <label for="convert-input">入力ファイル / アーカイブパス (MKV / MP4 / AVI / ZIP 等):</label>
            <input type="text" id="convert-input" placeholder="/srv/incoming/video.mkv" />
          </div>
          <div class="form-group">
            <label for="convert-output">出力 MP4 パス (任意、省略時は video_dir に配置):</label>
            <input type="text" id="convert-output" placeholder="/srv/videos/output.mp4" />
          </div>
          <div class="form-group">
            <label for="convert-password">アーカイブパスワード (アーカイブ入力時のみ):</label>
            <input type="password" id="convert-password" placeholder="パスワード" />
          </div>
          <div class="checkbox-group">
            <input type="checkbox" id="convert-dry-run" />
            <label for="convert-dry-run">Dry Run (トランスコードを行わずファイル確認のみ実施)</label>
          </div>
          <div class="actions-row">
            <button id="btn-convert-submit" class="btn-primary">トランスコード実行</button>
          </div>
        </div>

        <!-- Tab 2: video.batch -->
        <div class="tab-content" id="pane-batch">
          <div class="form-group">
            <label for="batch-input">対象ディレクトリパス:</label>
            <input type="text" id="batch-input" placeholder="/srv/incoming" />
          </div>
          <div class="form-group">
            <label for="batch-password">アーカイブパスワード (任意):</label>
            <input type="password" id="batch-password" placeholder="パスワード" />
          </div>
          <div class="checkbox-group">
            <input type="checkbox" id="batch-dry-run" />
            <label for="batch-dry-run">Dry Run</label>
          </div>
          <div class="actions-row">
            <button id="btn-batch-submit" class="btn-primary">一括変換ジョブ実行</button>
          </div>
        </div>

        <!-- Tab 3: video.inspect -->
        <div class="tab-content" id="pane-inspect">
          <div class="form-group">
            <label for="inspect-input">検査動画 / アーカイブパス:</label>
            <input type="text" id="inspect-input" placeholder="/srv/incoming/video.mkv" />
          </div>
          <div class="form-group">
            <label for="inspect-password">パスワード (任意):</label>
            <input type="password" id="inspect-password" placeholder="パスワード" />
          </div>
          <div class="actions-row">
            <button id="btn-inspect-submit" class="btn-primary">検査実行</button>
          </div>
        </div>

        <!-- Tab 4: doctor -->
        <div class="tab-content" id="pane-doctor">
          <p>FFmpeg バイナリ、libx265 (HEVC) エンコーダ対応、およびディレクトリレイアウトを診断します。</p>
          <div class="actions-row">
            <button id="btn-run-doctor" class="btn-primary">FFmpeg 診断を実行</button>
          </div>
          <div id="doctor-results" class="doctor-card" style="display: none;">
            <div id="doctor-status-line"></div>
            <div id="doctor-checks-list"></div>
          </div>
        </div>

        <!-- Tab 5: watcher & config -->
        <div class="tab-content" id="pane-watcher">
          <p>常駐ウォッチャおよび動画変換設定を照会します。</p>
          <div class="actions-row">
            <button id="btn-inspect-meta" class="btn-primary">メタデータ (describe) を照会</button>
            <button id="btn-fetch-schema" class="btn-secondary">設定スキーマを照会</button>
          </div>
        </div>

        <div>
          <p style="margin-bottom: 6px; font-weight: 500;">実行結果ログ / RPC レスポンス:</p>
          <div id="output" class="output-box">準備完了。操作を選択してください。</div>
        </div>
      </div>
    `;

    this.bindEvents();
  }

  bindEvents() {
    // Tabs switching
    this.shadowRoot.querySelectorAll('.tab-btn').forEach((btn) => {
      btn.addEventListener('click', () => {
        const tab = btn.getAttribute('data-tab');
        this.switchTab(tab);
      });
    });

    // Header doctor button
    this.shadowRoot.getElementById('btn-run-doctor-header')?.addEventListener('click', () => {
      this.switchTab('doctor');
      this.runDoctor();
    });

    // Convert job
    this.shadowRoot.getElementById('btn-convert-submit')?.addEventListener('click', () => this.submitConvertJob());

    // Batch job
    this.shadowRoot.getElementById('btn-batch-submit')?.addEventListener('click', () => this.submitBatchJob());

    // Inspect job
    this.shadowRoot.getElementById('btn-inspect-submit')?.addEventListener('click', () => this.submitInspectJob());

    // Doctor
    this.shadowRoot.getElementById('btn-run-doctor')?.addEventListener('click', () => this.runDoctor());

    // Meta & Schema
    this.shadowRoot.getElementById('btn-inspect-meta')?.addEventListener('click', () => this.inspectMeta());
    this.shadowRoot.getElementById('btn-fetch-schema')?.addEventListener('click', () => this.fetchSchema());
  }

  switchTab(tabName) {
    this._activeTab = tabName;
    this.shadowRoot.querySelectorAll('.tab-btn').forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute('data-tab') === tabName);
    });
    this.shadowRoot.querySelectorAll('.tab-content').forEach((pane) => {
      pane.classList.toggle('active', pane.id === `pane-${tabName}`);
    });
  }

  setOutput(text) {
    const el = this.shadowRoot.getElementById('output');
    if (el) el.textContent = text;
  }

  async submitConvertJob() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput('Error: PluginContext or callRpc not available');
      return;
    }
    const input = this.shadowRoot.getElementById('convert-input')?.value?.trim();
    if (!input) {
      this.setOutput('エラー: 入力ファイルパスを指定してください');
      return;
    }
    const output = this.shadowRoot.getElementById('convert-output')?.value?.trim() || null;
    const password = this.shadowRoot.getElementById('convert-password')?.value || null;
    const dryRun = !!this.shadowRoot.getElementById('convert-dry-run')?.checked;

    try {
      this.setOutput('video.convert ジョブを送信中...');
      const res = await this._context.callRpc('job.submit', {
        job_type: 'video.convert',
        params: { input, output, password, dry_run: dryRun },
      });
      this.setOutput('ジョブ送信完了:\n' + JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('success', 'video.convert ジョブを送信しました');
      }
    } catch (e) {
      this.setOutput('ジョブ送信エラー:\n' + (e.message || String(e)));
    }
  }

  async submitBatchJob() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput('Error: PluginContext or callRpc not available');
      return;
    }
    const dir = this.shadowRoot.getElementById('batch-input')?.value?.trim();
    if (!dir) {
      this.setOutput('エラー: 対象ディレクトリパスを指定してください');
      return;
    }
    const password = this.shadowRoot.getElementById('batch-password')?.value || null;
    const dryRun = !!this.shadowRoot.getElementById('batch-dry-run')?.checked;

    try {
      this.setOutput('video.batch ジョブを送信中...');
      const res = await this._context.callRpc('job.submit', {
        job_type: 'video.batch',
        params: { dir, password, dry_run: dryRun },
      });
      this.setOutput('ジョブ送信完了:\n' + JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('success', 'video.batch ジョブを送信しました');
      }
    } catch (e) {
      this.setOutput('ジョブ送信エラー:\n' + (e.message || String(e)));
    }
  }

  async submitInspectJob() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput('Error: PluginContext or callRpc not available');
      return;
    }
    const input = this.shadowRoot.getElementById('inspect-input')?.value?.trim();
    if (!input) {
      this.setOutput('エラー: 検査対象パスを指定してください');
      return;
    }
    const password = this.shadowRoot.getElementById('inspect-password')?.value || null;

    try {
      this.setOutput('video.inspect ジョブを送信中...');
      const res = await this._context.callRpc('job.submit', {
        job_type: 'video.inspect',
        params: { input, password },
      });
      this.setOutput('ジョブ送信完了:\n' + JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('success', 'video.inspect ジョブを送信しました');
      }
    } catch (e) {
      this.setOutput('ジョブ送信エラー:\n' + (e.message || String(e)));
    }
  }

  async runDoctor() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput('Error: PluginContext or callRpc not available');
      return;
    }

    try {
      this.setOutput('FFmpeg 診断を実行中...');
      const res = await this._context.callRpc('doctor', null);
      this.setOutput('FFmpeg 診断結果:\n' + JSON.stringify(res, null, 2));

      const card = this.shadowRoot.getElementById('doctor-results');
      const statusLine = this.shadowRoot.getElementById('doctor-status-line');
      const checksList = this.shadowRoot.getElementById('doctor-checks-list');

      if (card && statusLine && checksList && res) {
        card.style.display = 'flex';
        statusLine.innerHTML = `<strong>総合ステータス:</strong> <span class="badge badge-ok">${res.status || 'ok'}</span>`;
        if (Array.isArray(res.checks)) {
          checksList.innerHTML = res.checks
            .map(
              (c) =>
                `<div style="padding: 4px 0;">• <strong>${c.name}</strong> [${c.status}]: ${c.message || ''}</div>`
            )
            .join('');
        }
      }
    } catch (e) {
      this.setOutput('FFmpeg 診断エラー:\n' + (e.message || String(e)));
    }
  }

  async inspectMeta() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput('Error: PluginContext not available');
      return;
    }
    try {
      this.setOutput('describe RPC を呼び出し中...');
      const res = await this._context.callRpc('describe', null);
      this.setOutput('describe レスポンス:\n' + JSON.stringify(res, null, 2));
    } catch (e) {
      this.setOutput('describe エラー:\n' + (e.message || String(e)));
    }
  }

  async fetchSchema() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput('Error: PluginContext not available');
      return;
    }
    try {
      this.setOutput('config.schema RPC を呼び出し中...');
      const res = await this._context.callRpc('config.schema', null);
      this.setOutput('config.schema レスポンス:\n' + JSON.stringify(res, null, 2));
    } catch (e) {
      this.setOutput('config.schema エラー:\n' + (e.message || String(e)));
    }
  }
}

if (!customElements.get('mop-plugin-video')) {
  customElements.define('mop-plugin-video', MopPluginVideo);
}

export default MopPluginVideo;
