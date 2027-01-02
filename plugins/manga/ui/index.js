/**
 * Mop Manga Plugin UI - Web Component Custom Element (<mop-plugin-manga>)
 * Isolated from host internals (no import of Vue, Pinia, or Vue Router).
 * Context: { pluginId, apiBaseUrl, currentUser, theme, callRpc, showNotification }
 */

const PLUGIN_MESSAGES_EN = {
  'Dry Run（ファイル生成なし）': 'Dry run (no files are created)',
  'ヘルスチェック': 'Health check',
  '単一変換 (manga.convert)': 'Convert one (manga.convert)',
  '一括変換 (manga.batch)': 'Batch convert (manga.batch)',
  'アーカイブ検査 (manga.inspect)': 'Inspect archive (manga.inspect)',
  'ライブラリ整理 (manga.migrate_cook)': 'Organize library (manga.migrate_cook)',
  '既存の変換済み CBZ をシリーズごとのフォルダへ移動します。上書き・削除は行わず、競合したファイルは元の場所に残します。': 'Move existing converted CBZ files into per-series folders. Existing files are never overwritten or deleted; conflicts remain in place.',
  '移動計画を確認 (Dry Run)': 'Preview move plan (dry run)',
  'シリーズフォルダへ移動': 'Move into series folders',
  'manga.migrate_cook ジョブを送信中...': 'Submitting manga.migrate_cook job...',
  'manga.migrate_cook ジョブを送信しました': 'Submitted the manga.migrate_cook job',
  '進捗と結果はジョブ一覧で確認できます。': 'Progress and results are available in the Jobs list.',
  '既存の CBZ を移動します。上書きは行わず、競合ファイルは元の場所に残ります。続けますか？': 'Move existing CBZ files? Nothing is overwritten; conflicting files remain in place. Continue?',
  '診断 (doctor)': 'Diagnostics (doctor)',
  '監視・設定': 'Watcher & settings',
  '入力アーカイブパス (ZIP / CBZ / RAR / 7z / TAR / フォルダ):': 'Input archive path (ZIP / CBZ / RAR / 7z / TAR / folder):',
  '出力パス (任意、省略時は output_dir に配置):': 'Output path (optional; placed under output_dir when omitted):',
  'アーカイブパスワード (暗号化時のみ):': 'Archive password (only for encrypted archives):',
  'パスワード': 'Password',
  'Dry Run (ファイル生成を行わず検査のみ実施)': 'Dry run (validate only without writing files)',
  '変換ジョブ実行': 'Run conversion job',
  '対象ディレクトリパス:': 'Target directory path:',
  '共通アーカイブパスワード (任意):': 'Shared archive password (optional):',
  '一括変換ジョブ実行': 'Run batch conversion job',
  '検査アーカイブパス:': 'Archive to inspect:',
  'パスワード (任意):': 'Password (optional):',
  '検査実行': 'Run inspection',
  'プラグイン環境依存ライブラリ (libarchive / libvips / ffmpeg) および設定レイアウトを診断します。': 'Diagnose plugin dependency libraries (libarchive / libvips / ffmpeg) and the configured layout.',
  'Doctor 診断を実行': 'Run doctor diagnosis',
  '常駐ウォッチャおよびプラグインメタデータを照会します。': 'Inspect the watcher and plugin metadata.',
  'メタデータ (describe) を照会': 'Inspect metadata (describe)',
  '設定スキーマを照会': 'Inspect config schema',
  '実行結果ログ / RPC レスポンス:': 'Result log / RPC response:',
  '準備完了。操作を選択してください。': 'Ready. Choose an operation.',
  'エラー: 入力アーカイブパスを指定してください': 'Error: specify an input archive path',
  'manga.convert ジョブを送信中...': 'Submitting manga.convert job...',
  'ジョブ送信完了:\n': 'Job submitted successfully:\n',
  'manga.convert ジョブを送信しました': 'Submitted the manga.convert job',
  'ジョブ送信エラー:\n': 'Failed to submit job:\n',
  'エラー: 対象ディレクトリパスを指定してください': 'Error: specify a target directory path',
  'manga.batch ジョブを送信中...': 'Submitting manga.batch job...',
  'manga.batch ジョブを送信しました': 'Submitted the manga.batch job',
  'エラー: 検査対象アーカイブパスを指定してください': 'Error: specify the archive path to inspect',
  'manga.inspect ジョブを送信中...': 'Submitting manga.inspect job...',
  'manga.inspect ジョブを送信しました': 'Submitted the manga.inspect job',
  'Doctor 診断を実行中...': 'Running doctor diagnosis...',
  'Doctor 診断結果:\n': 'Doctor diagnosis result:\n',
  '総合ステータス:': 'Overall status:',
  'Doctor 診断エラー:\n': 'Doctor diagnosis error:\n',
  'describe RPC を呼び出し中...': 'Calling describe RPC...',
  'describe レスポンス:\n': 'describe response:\n',
  'describe エラー:\n': 'describe error:\n',
  'config.schema RPC を呼び出し中...': 'Calling config.schema RPC...',
  'config.schema レスポンス:\n': 'config.schema response:\n',
  'config.schema エラー:\n': 'config.schema error:\n',
};
class MopPluginManga extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
    this._localeHandler = this.onLocaleChange.bind(this);
    this._outputText = undefined;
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
    window.addEventListener('mop:locale', this._localeHandler);
    this.render();
  }

  disconnectedCallback() {
    window.removeEventListener('mop:theme', this._themeHandler);
    window.removeEventListener('mop:locale', this._localeHandler);
  }

  onThemeChange(e) {
    if (this._context && e.detail && e.detail.theme) {
      this._context.theme = e.detail.theme;
      this.updateTheme();
    }
  }

  updateTheme() {
    const root = this.shadowRoot.querySelector('.manga-plugin-container');
    if (root && this._context) {
      root.setAttribute('data-theme', this._context.theme || 'dark');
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
    if (this._lastDoctorResult) this._renderDoctorResult(this._lastDoctorResult);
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
        .manga-plugin-container {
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
        .manga-plugin-container[data-theme="light"] {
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
          .manga-plugin-container { padding: 12px; }
          .header { flex-direction: column; align-items: stretch; }
        }
      </style>

      <div class="manga-plugin-container" data-theme="${theme}">
        <div class="header">
          <div class="title-group">
            <span class="icon">M</span>
            <div>
              <h2>${this.pick('漫画プラグイン (mop.manga)', 'Manga Plugin (mop.manga)')}</h2>
              <p>${this.pick('WebP CBZ 変換とディレクトリ監視', 'WebP CBZ Converter & Directory Watcher')}</p>
            </div>
          </div>
          <div>
            <button id="btn-run-doctor-header" class="btn-secondary">${this.tr('ヘルスチェック')}</button>
          </div>
        </div>

        <div class="tab-bar">
          <button class="tab-btn active" data-tab="convert" id="tab-convert">${this.tr('単一変換 (manga.convert)')}</button>
          <button class="tab-btn" data-tab="batch" id="tab-batch">${this.tr('一括変換 (manga.batch)')}</button>
          <button class="tab-btn" data-tab="inspect" id="tab-inspect">${this.tr('アーカイブ検査 (manga.inspect)')}</button>
          <button class="tab-btn" data-tab="organize" id="tab-organize">${this.tr('ライブラリ整理 (manga.migrate_cook)')}</button>
          <button class="tab-btn" data-tab="doctor" id="tab-doctor">${this.tr('診断 (doctor)')}</button>
          <button class="tab-btn" data-tab="watcher" id="tab-watcher">${this.tr('監視・設定')}</button>
        </div>

        <!-- Tab 1: manga.convert -->
        <div class="tab-content active" id="pane-convert">
          <div class="form-group">
            <label for="convert-input">${this.tr('入力アーカイブパス (ZIP / CBZ / RAR / 7z / TAR / フォルダ):')}</label>
            <input type="text" id="convert-input" placeholder="/srv/incoming/sample.zip" />
          </div>
          <div class="form-group">
            <label for="convert-output">${this.tr('出力パス (任意、省略時は output_dir に配置):')}</label>
            <input type="text" id="convert-output" placeholder="/srv/output/sample.cbz" />
          </div>
          <div class="form-group">
            <label for="convert-password">${this.tr('アーカイブパスワード (暗号化時のみ):')}</label>
            <input type="password" id="convert-password" placeholder="${this.tr('パスワード')}" />
          </div>
          <div class="checkbox-group">
            <input type="checkbox" id="convert-dry-run" />
            <label for="convert-dry-run">${this.tr('Dry Run (ファイル生成を行わず検査のみ実施)')}</label>
          </div>
          <div class="actions-row">
            <button id="btn-convert-submit" class="btn-primary">${this.tr('変換ジョブ実行')}</button>
          </div>
        </div>

        <!-- Tab 2: manga.batch -->
        <div class="tab-content" id="pane-batch">
          <div class="form-group">
            <label for="batch-input">${this.tr('対象ディレクトリパス:')}</label>
            <input type="text" id="batch-input" placeholder="/srv/incoming" />
          </div>
          <div class="form-group">
            <label for="batch-password">${this.tr('共通アーカイブパスワード (任意):')}</label>
            <input type="password" id="batch-password" placeholder="${this.tr('パスワード')}" />
          </div>
          <div class="checkbox-group">
            <input type="checkbox" id="batch-dry-run" />
            <label for="batch-dry-run">${this.tr('Dry Run（ファイル生成なし）')}</label>
          </div>
          <div class="actions-row">
            <button id="btn-batch-submit" class="btn-primary">${this.tr('一括変換ジョブ実行')}</button>
          </div>
        </div>

        <!-- Tab 3: manga.inspect -->
        <div class="tab-content" id="pane-inspect">
          <div class="form-group">
            <label for="inspect-input">${this.tr('検査アーカイブパス:')}</label>
            <input type="text" id="inspect-input" placeholder="/srv/incoming/sample.zip" />
          </div>
          <div class="form-group">
            <label for="inspect-password">${this.tr('パスワード (任意):')}</label>
            <input type="password" id="inspect-password" placeholder="${this.tr('パスワード')}" />
          </div>
          <div class="actions-row">
            <button id="btn-inspect-submit" class="btn-primary">${this.tr('検査実行')}</button>
          </div>
        </div>

        <!-- Tab 4: manga.migrate_cook -->
        <div class="tab-content" id="pane-organize">
          <p>${this.tr('既存の変換済み CBZ をシリーズごとのフォルダへ移動します。上書き・削除は行わず、競合したファイルは元の場所に残します。')}</p>
          <p>${this.tr('進捗と結果はジョブ一覧で確認できます。')}</p>
          <div class="actions-row">
            <button id="btn-migrate-dryrun" class="btn-primary">${this.tr('移動計画を確認 (Dry Run)')}</button>
            <button id="btn-migrate-apply" class="btn-secondary">${this.tr('シリーズフォルダへ移動')}</button>
          </div>
        </div>

        <!-- Tab 5: doctor -->
        <div class="tab-content" id="pane-doctor">
          <p>${this.tr('プラグイン環境依存ライブラリ (libarchive / libvips / ffmpeg) および設定レイアウトを診断します。')}</p>
          <div class="actions-row">
            <button id="btn-run-doctor" class="btn-primary">${this.tr('Doctor 診断を実行')}</button>
          </div>
          <div id="doctor-results" class="doctor-card" style="display: none;">
            <div id="doctor-status-line"></div>
            <div id="doctor-checks-list"></div>
          </div>
        </div>

        <!-- Tab 6: watcher & config -->
        <div class="tab-content" id="pane-watcher">
          <p>${this.tr('常駐ウォッチャおよびプラグインメタデータを照会します。')}</p>
          <div class="actions-row">
            <button id="btn-inspect-meta" class="btn-primary">${this.tr('メタデータ (describe) を照会')}</button>
            <button id="btn-fetch-schema" class="btn-secondary">${this.tr('設定スキーマを照会')}</button>
          </div>
        </div>

        <div>
          <p style="margin-bottom: 6px; font-weight: 500;">${this.tr('実行結果ログ / RPC レスポンス:')}</p>
          <div id="output" class="output-box">${this.tr('準備完了。操作を選択してください。')}</div>
        </div>
      </div>
    `;

    this.bindEvents();
    if (this._outputText !== undefined) this.setOutput(this._outputText);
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

    // Cook migration
    this.shadowRoot.getElementById('btn-migrate-dryrun')?.addEventListener('click', () => this.submitMigrateJob(true));
    this.shadowRoot.getElementById('btn-migrate-apply')?.addEventListener('click', () => this.submitMigrateJob(false));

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
    this._outputText = text;
    const el = this.shadowRoot.getElementById('output');
    if (el) el.textContent = text;
  }

  async submitConvertJob() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext または callRpc が利用できません', 'Error: PluginContext or callRpc is not available'));
      return;
    }
    const input = this.shadowRoot.getElementById('convert-input')?.value?.trim();
    if (!input) {
      this.setOutput(this.tr('エラー: 入力アーカイブパスを指定してください'));
      return;
    }
    const output = this.shadowRoot.getElementById('convert-output')?.value?.trim() || null;
    const password = this.shadowRoot.getElementById('convert-password')?.value || null;
    const dryRun = !!this.shadowRoot.getElementById('convert-dry-run')?.checked;

    try {
      this.setOutput(this.tr('manga.convert ジョブを送信中...'));
      const res = await this._context.callRpc('job.submit', {
        job_type: 'manga.convert',
        params: { input, output, password, dry_run: dryRun },
      });
      this.setOutput(this.tr('ジョブ送信完了:\n') + JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('success', this.tr('manga.convert ジョブを送信しました'));
      }
    } catch (e) {
      this.setOutput(this.tr('ジョブ送信エラー:\n') + (e.message || String(e)));
    }
  }

  async submitBatchJob() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext または callRpc が利用できません', 'Error: PluginContext or callRpc is not available'));
      return;
    }
    const dir = this.shadowRoot.getElementById('batch-input')?.value?.trim();
    if (!dir) {
      this.setOutput(this.tr('エラー: 対象ディレクトリパスを指定してください'));
      return;
    }
    const password = this.shadowRoot.getElementById('batch-password')?.value || null;
    const dryRun = !!this.shadowRoot.getElementById('batch-dry-run')?.checked;

    try {
      this.setOutput(this.tr('manga.batch ジョブを送信中...'));
      const res = await this._context.callRpc('job.submit', {
        job_type: 'manga.batch',
        params: { dir, password, dry_run: dryRun },
      });
      this.setOutput(this.tr('ジョブ送信完了:\n') + JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('success', this.tr('manga.batch ジョブを送信しました'));
      }
    } catch (e) {
      this.setOutput(this.tr('ジョブ送信エラー:\n') + (e.message || String(e)));
    }
  }

  async submitInspectJob() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext または callRpc が利用できません', 'Error: PluginContext or callRpc is not available'));
      return;
    }
    const input = this.shadowRoot.getElementById('inspect-input')?.value?.trim();
    if (!input) {
      this.setOutput(this.tr('エラー: 検査対象アーカイブパスを指定してください'));
      return;
    }
    const password = this.shadowRoot.getElementById('inspect-password')?.value || null;

    try {
      this.setOutput(this.tr('manga.inspect ジョブを送信中...'));
      const res = await this._context.callRpc('job.submit', {
        job_type: 'manga.inspect',
        params: { input, password },
      });
      this.setOutput(this.tr('ジョブ送信完了:\n') + JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('success', this.tr('manga.inspect ジョブを送信しました'));
      }
    } catch (e) {
      this.setOutput(this.tr('ジョブ送信エラー:\n') + (e.message || String(e)));
    }
  }

  async submitMigrateJob(dryRun) {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext または callRpc が利用できません', 'Error: PluginContext or callRpc is not available'));
      return;
    }
    if (!dryRun) {
      const ok = window.confirm(this.tr('既存の CBZ を移動します。上書きは行わず、競合ファイルは元の場所に残ります。続けますか？'));
      if (!ok) return;
    }
    try {
      this.setOutput(this.tr('manga.migrate_cook ジョブを送信中...'));
      const res = await this._context.callRpc('job.submit', {
        job_type: 'manga.migrate_cook',
        params: { dry_run: !!dryRun },
      });
      this.setOutput(this.tr('ジョブ送信完了:\n') + JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('success', this.tr('manga.migrate_cook ジョブを送信しました'));
      }
    } catch (e) {
      this.setOutput(this.tr('ジョブ送信エラー:\n') + (e.message || String(e)));
    }
  }

  _doctorLabel(name) {
    if (this.currentLocale !== 'ja') return name;
    const labels = {
      layout: 'レイアウト',
      libarchive: 'libarchive',
      libvips: 'libvips',
      ffmpeg: 'ffmpeg',
    };
    return labels[name] || name;
  }

  _doctorStatus(status) {
    const key = String(status || 'ok').toLowerCase();
    if (this.currentLocale === 'ja') {
      const labels = { ok: '正常', warn: '警告', error: 'エラー', unknown: '不明' };
      return labels[key] || status;
    }
    return key;
  }

  _doctorMessage(message) {
    const msg = String(message || '');
    if (this.currentLocale !== 'ja') return msg;
    const exact = {
      'watch and output directories are valid and disjoint':
        '監視ディレクトリと出力ディレクトリは有効で重複していません',
      'At least one watch_dir must be configured':
        'watch_dir を 1 つ以上設定してください',
      'workers must be at least 1': 'workers は 1 以上にしてください',
      'ffmpeg not found (optional for mop.manga; video conversion handled by mop.video)':
        'ffmpeg が見つかりません（mop.manga では任意。動画変換は mop.video が担当）',
    };
    if (exact[msg]) return exact[msg];
    let m;
    if ((m = msg.match(/^version (.+)$/))) return `バージョン ${m[1]}`;
    if ((m = msg.match(/^failed to initialize libvips: (.+)$/))) {
      return `libvips の初期化に失敗しました: ${m[1]}`;
    }
    if ((m = msg.match(/^webp_quality must be between 1 and 100, got (\d+)$/))) {
      return `webp_quality は 1〜100 の範囲で指定してください（現在値: ${m[1]}）`;
    }
    if ((m = msg.match(/^directory \((.+)\) is inside watch dir \((.+)\); refusing to avoid a reprocessing loop$/))) {
      return `ディレクトリ (${m[1]}) が監視ディレクトリ (${m[2]}) の内側にあります。再処理ループを防ぐため設定できません`;
    }
    if ((m = msg.match(/^watch dir \((.+)\) is inside directory \((.+)\); refusing to avoid a reprocessing loop$/))) {
      return `監視ディレクトリ (${m[1]}) がディレクトリ (${m[2]}) の内側にあります。再処理ループを防ぐため設定できません`;
    }
    if ((m = msg.match(/^output_dir \((.+)\) and unknown_dir \((.+)\) must not overlap$/))) {
      return `output_dir (${m[1]}) と unknown_dir (${m[2]}) は重複できません`;
    }
    if ((m = msg.match(/^publish_dir \((.+)\) must not overlap watch dir \((.+)\)$/))) {
      return `publish_dir (${m[1]}) と監視ディレクトリ (${m[2]}) は重複できません`;
    }
    if ((m = msg.match(/^publish_dir \((.+)\) is inside directory \((.+)\); refusing to avoid a reprocessing loop$/))) {
      return `publish_dir (${m[1]}) がディレクトリ (${m[2]}) の内側にあります。再処理ループを防ぐため設定できません`;
    }
    if ((m = msg.match(/^directory \((.+)\) is inside publish_dir \((.+)\); refusing to avoid a reprocessing loop$/))) {
      return `ディレクトリ (${m[1]}) が publish_dir (${m[2]}) の内側にあります。再処理ループを防ぐため設定できません`;
    }
    return msg;
  }

  _doctorEscape(value) {
    return String(value ?? '').replace(/[&<>"']/g, (ch) => ({
      '&': '&amp;',
      '<': '&lt;',
      '>': '&gt;',
      '"': '&quot;',
      "'": '&#39;',
    })[ch]);
  }

  _renderDoctorResult(res) {
    const card = this.shadowRoot.getElementById('doctor-results');
    const statusLine = this.shadowRoot.getElementById('doctor-status-line');
    const checksList = this.shadowRoot.getElementById('doctor-checks-list');

    if (card && statusLine && checksList && res) {
      card.style.display = 'flex';
      const overall = this._doctorStatus(res.status || 'ok');
      statusLine.innerHTML = `<strong>${this.tr('総合ステータス:')}</strong> <span class="badge badge-ok">${this._doctorEscape(overall)}</span>`;
      if (Array.isArray(res.checks)) {
        checksList.innerHTML = res.checks
          .map((c) => {
            const label = this._doctorEscape(this._doctorLabel(c.name));
            const status = this._doctorEscape(this._doctorStatus(c.status));
            const message = this._doctorEscape(this._doctorMessage(c.message));
            return `<div style="padding: 4px 0;">• <strong>${label}</strong> [${status}]: ${message}</div>`;
          })
          .join('');
      }
    }
  }

  async runDoctor() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext または callRpc が利用できません', 'Error: PluginContext or callRpc is not available'));
      return;
    }

    try {
      this.setOutput(this.tr('Doctor 診断を実行中...'));
      const res = await this._context.callRpc('doctor', null);
      this.setOutput(this.tr('Doctor 診断結果:\n') + JSON.stringify(res, null, 2));

      this._lastDoctorResult = res;
      this._renderDoctorResult(res);
    } catch (e) {
      this.setOutput(this.tr('Doctor 診断エラー:\n') + (e.message || String(e)));
    }
  }

  async inspectMeta() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext が利用できません', 'Error: PluginContext is not available'));
      return;
    }
    try {
      this.setOutput(this.tr('describe RPC を呼び出し中...'));
      const res = await this._context.callRpc('describe', null);
      this.setOutput(this.tr('describe レスポンス:\n') + JSON.stringify(res, null, 2));
    } catch (e) {
      this.setOutput(this.tr('describe エラー:\n') + (e.message || String(e)));
    }
  }

  async fetchSchema() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext が利用できません', 'Error: PluginContext is not available'));
      return;
    }
    try {
      this.setOutput(this.tr('config.schema RPC を呼び出し中...'));
      const res = await this._context.callRpc('config.schema', null);
      this.setOutput(this.tr('config.schema レスポンス:\n') + JSON.stringify(res, null, 2));
    } catch (e) {
      this.setOutput(this.tr('config.schema エラー:\n') + (e.message || String(e)));
    }
  }
}

if (!customElements.get('mop-plugin-manga')) {
  customElements.define('mop-plugin-manga', MopPluginManga);
}

export default MopPluginManga;
