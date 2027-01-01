/**
 * Mop Torrent Plugin UI - Web Component Custom Element (<mop-plugin-torrent>)
 * Isolated from host internals (no import of Vue, Pinia, or Vue Router).
 * Context: { pluginId, apiBaseUrl, currentUser, theme, callRpc, showNotification }
 */

const PLUGIN_MESSAGES_EN = {
  'magnet リンク、.torrent URL、または .torrent ファイルから追加します (librqbit)': 'Add a magnet link, .torrent URL, or .torrent file (librqbit)',
  'torrent の追加・操作には operator 以上の権限が必要です。': 'Adding and controlling torrents requires the operator role or higher.',
  'magnet リンク': 'Magnet link',
  '.torrent ファイル (最大 10 MiB)': '.torrent file (up to 10 MiB)',
  'ここに .torrent をドロップ': 'Drop a .torrent file here',
  'または右のボタンから選択': 'or choose it with the file picker',
  'クリア': 'Clear',
  'torrent を追加': 'Add torrent',
  'magnet リンク、URL、ファイルのうち 1 つだけ指定してください。': 'Specify exactly one of: magnet link, URL, or file.',
  'torrent 一覧': 'Torrents',
  '更新': 'Refresh',
  'torrent 一覧を読み込み中...': 'Loading torrents...',
  'operator 以上の権限で表示できます': 'Visible with the operator role or higher',
  '追加キュー / エラー': 'Add queue / errors',
  'magnet 解決や URL 取得は非同期で処理されます': 'Magnet resolution and URL fetching are processed asynchronously',
  '追加待ちはありません': 'Nothing is waiting to be added',
  '実行結果 / エラー': 'Result / error',
  '準備完了。magnet リンク、.torrent URL、または .torrent ファイルを指定してください。': 'Ready. Specify a magnet link, .torrent URL, or .torrent file.',
  'torrent の削除': 'Remove torrent',
  'ダウンロード済みファイルも削除する': 'Also delete downloaded files',
  'ファイル削除は現在の download_dir、または設定変更前の既定保存先 (<managed root>/output) 配下にあることを検証してから実行されます。それ以外は拒否されます。': 'File deletion is allowed only after verifying the files are inside the current download_dir or the previous default destination (<managed root>/output). Anything else is rejected.',
  'キャンセル': 'Cancel',
  '削除する': 'Delete',
  'エラー: 空の .torrent ファイルは使用できません': 'Error: an empty .torrent file cannot be used',
  'エラー: .torrent ファイルは 10 MiB 以下にしてください': 'Error: the .torrent file must be 10 MiB or smaller',
  '{0} を読み込み中...': 'Loading {0}...',
  'ファイル内容が空です': 'The file is empty',
  '{0} を選択しました。torrent を追加を押してください。': 'Selected {0}. Press Add torrent to continue.',
  'エラー: .torrent ファイルの読み込みに失敗しました: {0}': 'Error: failed to read the .torrent file: {0}',
  'エラー: torrent の追加には operator 以上の権限が必要です': 'Error: adding torrents requires the operator role or higher',
  'エラー: magnet リンクまたは .torrent URL を入力してください（.torrent ファイルも選択できます）': 'Error: enter a magnet link or .torrent URL (you can also choose a .torrent file)',
  'エラー: magnet リンク、.torrent URL、.torrent ファイルはどちらか一方だけ入力してください': 'Error: specify only one of magnet link, .torrent URL, or .torrent file',
  'torrent を追加中...': 'Adding torrent...',
  'torrent 追加リクエストを受け付けました{0}。\n処理状況は「追加キュー / エラー」に表示されます。': 'Torrent add request accepted{0}.\nProgress is shown in "Add queue / errors".',
  'torrent の追加をキューに受け付けました': 'Queued the torrent addition',
  'torrent 追加エラー:\n': 'Torrent add error:\n',
  '{0} を実行中...': 'Running {0}...',
  '{0} を実行しました': 'Executed {0}',
  '{0} エラー:\n': '{0} error:\n',
  'torrent を削除中...': 'Removing torrent...',
  'torrent を削除しました': 'Removed the torrent',
  'torrent 削除エラー:\n': 'Torrent removal error:\n',
  'torrent 一覧の取得に失敗しました: {0}': 'Failed to load torrents: {0}',
  '追加キューの取得に失敗しました: {0}': 'Failed to load the add queue: {0}',
  '待機中': 'Pending',
  '処理中': 'Processing',
  '追加済み': 'Added',
  '失敗': 'Failed',
  '.torrent ファイル': '.torrent file',
  'トラッカー: {0}': 'Trackers: {0}',
  '閉じる': 'Dismiss',
  '追加キュー操作エラー:\n': 'Add queue action error:\n',
  '診断情報を取得中...': 'Fetching diagnostics...',
  '診断情報を実行結果欄に表示しました': 'Diagnostics were shown in the result output',
  '診断エラー:\n': 'Diagnostics error:\n',
  'torrent はまだありません': 'No torrents yet',
  '診断': 'Diagnose',
  '再開': 'Resume',
  '一時停止': 'Pause',
  '削除': 'Remove',
  '下り {0} / 上り {1} / ピア: {2}': 'Down {0} / Up {1} / Peers: {2}',
  '保存先: {0}': 'Destination: {0}',
};
const MAX_TORRENT_FILE_BYTES = 10 * 1024 * 1024;
const POLL_INTERVAL_MS = 20000;

class MopPluginTorrent extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
    this._localeHandler = this.onLocaleChange.bind(this);
    this._outputText = undefined;
    this._context = null;
    this._themeHandler = this.onThemeChange.bind(this);
    this._visibilityHandler = this.onVisibilityChange.bind(this);
    this._pollTimer = null;
    this._torrents = [];
    this._additions = [];
    this._pendingRemove = null;
    this._refreshing = false;
    this._selectedFile = null;
    this._fileReadToken = 0;
    this._adding = false;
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
    this._fileReadToken += 1;
  }

  onThemeChange(e) {
    if (this._context && e.detail && e.detail.theme) {
      this._context.theme = e.detail.theme;
      this.updateTheme();
    }
  }

  onVisibilityChange() {
    if (document.hidden) {
      this.stopPolling();
    } else if (this.isConnected) {
      this.startPolling();
    }
  }

  updateTheme() {
    const root = this.shadowRoot.querySelector('.torrent-plugin-container');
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
    if (!this.canOperate() || document.hidden) return;
    this.refreshTorrents();
    this._pollTimer = setInterval(() => {
      if (!document.hidden) {
        this.refreshTorrents();
      }
    }, POLL_INTERVAL_MS);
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
    if (this._selectedFile) this.updateFileInfo();
    if (this._torrentsLoaded) this.renderTorrents();
    if (this._additionsLoaded) this.renderAdditions();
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
          color: var(--tp-text);
        }
        * { box-sizing: border-box; }
        .torrent-plugin-container {
          --tp-bg: var(--bg-surface, #171a18);
          --tp-panel: var(--bg-surface-raised, #1e221f);
          --tp-inset: var(--bg-app, #111412);
          --tp-hover: var(--bg-surface-hover, #272c28);
          --tp-border: var(--border-subtle, #2b302c);
          --tp-border-strong: var(--border-medium, #414841);
          --tp-text: var(--text-main, #e3e7e2);
          --tp-muted: var(--text-muted, #9aa39b);
          --tp-dim: var(--text-dim, #778178);
          --tp-accent: var(--primary, #62b28a);
          --tp-accent-bg: var(--primary-surface, rgba(98, 178, 138, 0.14));
          --tp-accent-text: var(--primary-button-text, #0b1710);
          --tp-danger: var(--danger, #e2756b);
          --tp-danger-bg: var(--danger-surface, rgba(226, 117, 107, 0.14));
          --tp-success: var(--success, #6cbd8b);
          --tp-success-bg: var(--success-surface, rgba(108, 189, 139, 0.14));
          --tp-warning: var(--warning, #d6a85f);
          --tp-warning-bg: var(--warning-surface, rgba(214, 168, 95, 0.14));
          background: var(--tp-bg);
          color: var(--tp-text);
          border: 1px solid var(--tp-border);
          border-radius: var(--radius-md, 6px);
          padding: 1rem;
          display: flex;
          flex-direction: column;
          gap: 1rem;
        }
        .torrent-plugin-container[data-theme="light"] {
          --tp-bg: var(--bg-surface, #fafbf9);
          --tp-panel: var(--bg-surface-raised, #f2f4f1);
          --tp-inset: var(--bg-app, #eceeea);
          --tp-hover: var(--bg-surface-hover, #e5e8e3);
          --tp-border: var(--border-subtle, #d4d9d3);
          --tp-border-strong: var(--border-medium, #aab2a9);
          --tp-text: var(--text-main, #1d2420);
          --tp-muted: var(--text-muted, #555f58);
          --tp-dim: var(--text-dim, #6b756d);
          --tp-accent: var(--primary, #24734d);
          --tp-accent-bg: var(--primary-surface, rgba(36, 115, 77, 0.1));
          --tp-accent-text: var(--primary-button-text, #ffffff);
          --tp-danger: var(--danger, #a53b32);
          --tp-danger-bg: var(--danger-surface, rgba(165, 59, 50, 0.1));
          --tp-success: var(--success, #246d3e);
          --tp-success-bg: var(--success-surface, rgba(36, 109, 62, 0.1));
          --tp-warning: var(--warning, #8a5a12);
          --tp-warning-bg: var(--warning-surface, rgba(138, 90, 18, 0.1));
        }
        .header {
          display: flex;
          align-items: flex-start;
          justify-content: space-between;
          gap: 0.75rem;
          flex-wrap: wrap;
          padding-bottom: 0.75rem;
          border-bottom: 1px solid var(--tp-border);
        }
        .title-group {
          display: flex;
          align-items: center;
          gap: 0.65rem;
          min-width: 0;
        }
        .title-mark {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          width: 30px;
          height: 30px;
          flex-shrink: 0;
          border-radius: var(--radius-sm, 4px);
          border: 1px solid var(--tp-border-strong);
          background: var(--tp-accent-bg);
          color: var(--tp-accent);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-weight: 700;
          font-size: 0.85rem;
        }
        h2 { margin: 0; font-size: 1.02rem; font-weight: 650; line-height: 1.3; }
        h3 { margin: 0; font-size: 0.88rem; font-weight: 650; }
        p { margin: 0; }
        .subtitle { margin-top: 0.15rem; font-size: 0.76rem; color: var(--tp-muted); }
        .notice {
          padding: 0.55rem 0.7rem;
          border-radius: var(--radius-sm, 4px);
          font-size: 0.78rem;
          background: var(--tp-warning-bg);
          border: 1px solid color-mix(in srgb, var(--tp-warning) 40%, transparent);
          color: var(--tp-warning);
        }
        .form-card {
          display: flex;
          flex-direction: column;
          gap: 0.75rem;
          padding: 0.85rem;
          border-radius: var(--radius-md, 6px);
          background: var(--tp-panel);
          border: 1px solid var(--tp-border);
        }
        .form-row {
          display: grid;
          grid-template-columns: repeat(2, minmax(0, 1fr));
          gap: 0.75rem;
        }
        .form-group { display: flex; flex-direction: column; gap: 0.3rem; min-width: 0; }
        label { font-size: 0.76rem; font-weight: 600; color: var(--tp-muted); }
        input[type="text"] {
          width: 100%;
          min-height: 34px;
          background: var(--tp-inset);
          border: 1px solid var(--tp-border-strong);
          border-radius: var(--radius-sm, 4px);
          padding: 0.45rem 0.6rem;
          color: var(--tp-text);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.78rem;
          outline: none;
        }
        input[type="text"]:focus {
          border-color: var(--tp-accent);
          box-shadow: 0 0 0 2px var(--tp-accent-bg);
        }
        input[type="text"]:disabled { opacity: 0.55; cursor: not-allowed; }
        .file-section {
          display: flex;
          flex-direction: column;
          gap: 0.4rem;
        }
        .dropzone {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: 0.75rem;
          flex-wrap: wrap;
          padding: 0.7rem 0.8rem;
          border: 1px dashed var(--tp-border-strong);
          border-radius: var(--radius-sm, 4px);
          background: var(--tp-inset);
          cursor: pointer;
          transition: border-color 0.15s ease, background-color 0.15s ease;
        }
        .dropzone:hover,
        .dropzone.dragover {
          border-color: var(--tp-accent);
          background: var(--tp-accent-bg);
        }
        .dropzone-text {
          font-size: 0.76rem;
          color: var(--tp-muted);
          line-height: 1.4;
        }
        .dropzone-text strong { color: var(--tp-text); font-weight: 600; }
        input[type="file"] {
          max-width: 100%;
          font-size: 0.75rem;
          color: var(--tp-muted);
        }
        input[type="file"]::file-selector-button {
          background: var(--tp-panel);
          color: var(--tp-text);
          border: 1px solid var(--tp-border-strong);
          border-radius: var(--radius-sm, 4px);
          padding: 0.35rem 0.6rem;
          margin-right: 0.5rem;
          font-size: 0.75rem;
          cursor: pointer;
        }
        .file-info {
          display: none;
          align-items: center;
          justify-content: space-between;
          gap: 0.5rem;
          padding: 0.45rem 0.6rem;
          border: 1px solid var(--tp-border);
          border-radius: var(--radius-sm, 4px);
          background: var(--tp-panel);
          font-size: 0.75rem;
        }
        .file-info.visible { display: flex; }
        .file-info-name {
          font-family: var(--font-mono, ui-monospace, monospace);
          overflow-wrap: anywhere;
          min-width: 0;
        }
        .actions-row { display: flex; gap: 0.5rem; align-items: center; flex-wrap: wrap; }
        button {
          font-family: inherit;
          font-size: 0.78rem;
          font-weight: 600;
          border-radius: var(--radius-sm, 4px);
          padding: 0.45rem 0.75rem;
          cursor: pointer;
          border: 1px solid var(--tp-border-strong);
          background: var(--tp-panel);
          color: var(--tp-text);
          transition: background-color 0.15s ease, border-color 0.15s ease;
        }
        button:hover:not(:disabled) { background: var(--tp-hover); }
        button:disabled { opacity: 0.5; cursor: not-allowed; }
        button:focus-visible, input:focus-visible {
          outline: 2px solid var(--tp-accent);
          outline-offset: 2px;
        }
        button.btn-primary {
          background: var(--tp-accent);
          color: var(--tp-accent-text);
          border-color: var(--tp-accent);
        }
        button.btn-primary:hover:not(:disabled) { filter: brightness(1.06); }
        button.btn-secondary { background: var(--tp-panel); }
        button.btn-danger {
          background: var(--tp-danger-bg);
          color: var(--tp-danger);
          border-color: color-mix(in srgb, var(--tp-danger) 45%, transparent);
        }
        button.btn-danger:hover:not(:disabled) {
          background: color-mix(in srgb, var(--tp-danger) 22%, transparent);
        }
        button.btn-xs { padding: 0.28rem 0.5rem; font-size: 0.72rem; }
        .list-header {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: 0.5rem;
        }
        .torrent-list { display: flex; flex-direction: column; gap: 0.55rem; }
        .torrent-row {
          display: flex;
          flex-direction: column;
          gap: 0.5rem;
          padding: 0.75rem;
          border-radius: var(--radius-md, 6px);
          background: var(--tp-panel);
          border: 1px solid var(--tp-border);
          min-width: 0;
        }
        .torrent-top {
          display: flex;
          align-items: flex-start;
          justify-content: space-between;
          gap: 0.65rem;
          flex-wrap: wrap;
        }
        .torrent-title {
          font-size: 0.84rem;
          font-weight: 600;
          overflow-wrap: anywhere;
          min-width: 0;
          flex: 1;
        }
        .torrent-actions { display: flex; gap: 0.35rem; align-items: center; flex-wrap: wrap; }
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
        .badge-running { background: var(--tp-success-bg); color: var(--tp-success); border-color: color-mix(in srgb, var(--tp-success) 35%, transparent); }
        .badge-initializing { background: var(--tp-warning-bg); color: var(--tp-warning); border-color: color-mix(in srgb, var(--tp-warning) 35%, transparent); }
        .badge-paused { background: var(--tp-inset); color: var(--tp-muted); border-color: var(--tp-border); }
        .badge-error { background: var(--tp-danger-bg); color: var(--tp-danger); border-color: color-mix(in srgb, var(--tp-danger) 35%, transparent); }
        .badge-unknown { background: var(--tp-inset); color: var(--tp-muted); border-color: var(--tp-border); }
        .progress-bar {
          height: 6px;
          border-radius: 3px;
          background: var(--tp-inset);
          border: 1px solid var(--tp-border);
          overflow: hidden;
        }
        .progress-fill {
          height: 100%;
          background: var(--tp-accent);
          transition: width 0.2s ease;
        }
        .torrent-meta {
          font-size: 0.72rem;
          color: var(--tp-muted);
          overflow-wrap: anywhere;
          font-variant-numeric: tabular-nums;
        }
        .torrent-meta.strong { color: var(--tp-text); }
        .torrent-meta.error { color: var(--tp-danger); }
        .empty {
          padding: 0.85rem;
          text-align: center;
          color: var(--tp-muted);
          font-size: 0.78rem;
          border: 1px dashed var(--tp-border);
          border-radius: var(--radius-md, 6px);
        }
        .addition-row {
          display: flex;
          flex-direction: column;
          gap: 0.35rem;
          padding: 0.6rem 0.75rem;
          border-radius: var(--radius-sm, 4px);
          background: var(--tp-panel);
          border: 1px solid var(--tp-border);
          font-size: 0.74rem;
        }
        .addition-top { display: flex; align-items: center; justify-content: space-between; gap: 0.5rem; flex-wrap: wrap; }
        .addition-source { font-family: var(--font-mono, ui-monospace, monospace); color: var(--tp-muted); }
        .addition-meta { color: var(--tp-muted); overflow-wrap: anywhere; }
        .addition-meta.error { color: var(--tp-danger); }
        .badge-pending, .badge-adding { background: var(--tp-warning-bg); color: var(--tp-warning); border-color: color-mix(in srgb, var(--tp-warning) 35%, transparent); }
        .badge-added { background: var(--tp-success-bg); color: var(--tp-success); border-color: color-mix(in srgb, var(--tp-success) 35%, transparent); }
        .badge-failed { background: var(--tp-danger-bg); color: var(--tp-danger); border-color: color-mix(in srgb, var(--tp-danger) 35%, transparent); }
        .diagnostics-box { font-family: var(--font-mono, ui-monospace, monospace); white-space: pre-wrap; }
        .output-section { display: flex; flex-direction: column; gap: 0.35rem; }
        .output-label { font-size: 0.74rem; font-weight: 600; color: var(--tp-muted); }
        .output-box {
          background: var(--tp-inset);
          border: 1px solid var(--tp-border);
          border-radius: var(--radius-sm, 4px);
          padding: 0.65rem 0.75rem;
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.74rem;
          min-height: 56px;
          max-height: 180px;
          overflow-y: auto;
          white-space: pre-wrap;
          overflow-wrap: anywhere;
          color: var(--tp-muted);
        }
        .modal-overlay {
          position: fixed;
          inset: 0;
          background: rgba(7, 10, 8, 0.72);
          display: none;
          align-items: center;
          justify-content: center;
          z-index: 1000;
          padding: 1rem;
        }
        .modal-overlay.open { display: flex; }
        .modal-card {
          width: min(440px, 100%);
          background: var(--tp-bg);
          color: var(--tp-text);
          border: 1px solid var(--tp-border-strong);
          border-radius: var(--radius-md, 6px);
          padding: 1rem;
          display: flex;
          flex-direction: column;
          gap: 0.75rem;
        }
        .modal-card h3 { margin: 0; font-size: 0.95rem; }
        .modal-name {
          font-size: 0.78rem;
          color: var(--tp-muted);
          overflow-wrap: anywhere;
          font-family: var(--font-mono, ui-monospace, monospace);
        }
        .modal-check {
          display: flex;
          gap: 0.5rem;
          align-items: flex-start;
          font-size: 0.78rem;
          font-weight: 500;
          color: var(--tp-text);
        }
        .modal-check input { accent-color: var(--tp-danger); margin-top: 0.15rem; }
        .modal-note { font-size: 0.72rem; color: var(--tp-muted); line-height: 1.45; }
        .modal-actions { display: flex; justify-content: flex-end; gap: 0.5rem; flex-wrap: wrap; }
        @media (max-width: 640px) {
          .torrent-plugin-container { padding: 0.75rem; }
          .form-row { grid-template-columns: 1fr; }
          .dropzone { align-items: flex-start; flex-direction: column; }
        }
      </style>

      <div class="torrent-plugin-container" data-theme="${theme}">
        <div class="header">
          <div class="title-group">
            <span class="title-mark" aria-hidden="true">T</span>
            <div>
              <h2>${this.pick('Torrent クライアント (mop.torrent)', 'Torrent Client (mop.torrent)')}</h2>
              <p class="subtitle">${this.tr('magnet リンク、.torrent URL、または .torrent ファイルから追加します (librqbit)')}</p>
            </div>
          </div>
        </div>

        ${operable ? '' : '<div class="notice" data-test="torrent-permission-notice">' + this.tr('torrent の追加・操作には operator 以上の権限が必要です。') + '</div>'}

        <div class="form-card">
          <div class="form-row">
            <div class="form-group">
              <label for="torrent-magnet">${this.tr('magnet リンク')}</label>
              <input type="text" id="torrent-magnet" data-test="torrent-magnet" placeholder="magnet:?xt=urn:btih:..." ${operable ? '' : 'disabled'} autocomplete="off" />
            </div>
            <div class="form-group">
              <label for="torrent-url">.torrent URL (http / https)</label>
              <input type="text" id="torrent-url" data-test="torrent-url" placeholder="https://example.com/file.torrent" ${operable ? '' : 'disabled'} autocomplete="off" />
            </div>
          </div>

          <div class="file-section">
            <label for="torrent-file">${this.tr('.torrent ファイル (最大 10 MiB)')}</label>
            <div class="dropzone" id="torrent-dropzone" data-test="torrent-dropzone">
              <span class="dropzone-text"><strong>${this.tr('ここに .torrent をドロップ')}</strong> ${this.tr('または右のボタンから選択')}</span>
              <input type="file" id="torrent-file" data-test="torrent-file" accept=".torrent,application/x-bittorrent" ${operable ? '' : 'disabled'} />
            </div>
            <div class="file-info" id="torrent-file-info" data-test="torrent-file-info">
              <span class="file-info-name" id="torrent-file-info-name"></span>
              <button type="button" id="btn-torrent-file-clear" data-test="btn-torrent-file-clear" class="btn-secondary btn-xs">${this.tr('クリア')}</button>
            </div>
          </div>

          <div class="actions-row">
            <button id="btn-torrent-add" data-test="btn-torrent-add" type="button" class="btn-primary" ${operable ? '' : 'disabled'}>${this.tr('torrent を追加')}</button>
          </div>
          <p class="subtitle">${this.tr('magnet リンク、URL、ファイルのうち 1 つだけ指定してください。')}</p>
        </div>

        <div class="list-header">
          <h3>${this.tr('torrent 一覧')}</h3>
          <button id="btn-torrent-refresh" data-test="btn-torrent-refresh" type="button" class="btn-secondary btn-xs">${this.tr('更新')}</button>
        </div>
        <div id="torrent-list" class="torrent-list" data-test="torrent-list">
          <div class="empty">${operable ? this.tr('torrent 一覧を読み込み中...') : this.tr('operator 以上の権限で表示できます')}</div>
        </div>

        <div class="list-header" data-test="torrent-additions-header">
          <h3>${this.tr('追加キュー / エラー')}</h3>
          <span class="subtitle">${this.tr('magnet 解決や URL 取得は非同期で処理されます')}</span>
        </div>
        <div id="torrent-additions" class="torrent-list" data-test="torrent-additions">
          <div class="empty">${this.tr('追加待ちはありません')}</div>
        </div>

        <div class="output-section">
          <span class="output-label">${this.tr('実行結果 / エラー')}</span>
          <div id="output" class="output-box" data-test="torrent-output" role="status">${this.tr('準備完了。magnet リンク、.torrent URL、または .torrent ファイルを指定してください。')}</div>
        </div>

        <div id="remove-modal" class="modal-overlay" data-test="torrent-remove-modal">
          <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="remove-modal-title">
            <h3 id="remove-modal-title">${this.tr('torrent の削除')}</h3>
            <p id="remove-modal-name" class="modal-name"></p>
            <label class="modal-check">
              <input type="checkbox" id="torrent-delete-files" data-test="torrent-delete-files" />
              <span>${this.tr('ダウンロード済みファイルも削除する')}</span>
            </label>
            <p class="modal-note">${this.tr('ファイル削除は現在の download_dir、または設定変更前の既定保存先 (<managed root>/output) 配下にあることを検証してから実行されます。それ以外は拒否されます。')}</p>
            <div class="modal-actions">
              <button id="btn-remove-cancel" data-test="btn-remove-cancel" type="button" class="btn-secondary">${this.tr('キャンセル')}</button>
              <button id="btn-remove-confirm" data-test="btn-remove-confirm" type="button" class="btn-danger">${this.tr('削除する')}</button>
            </div>
          </div>
        </div>
      </div>
    `;

    this.bindEvents();
    if (this._outputText !== undefined) this.setOutput(this._outputText);
  }

  bindEvents() {
    this.shadowRoot.getElementById('btn-torrent-add')?.addEventListener('click', () => this.addTorrent());
    this.shadowRoot.getElementById('btn-torrent-refresh')?.addEventListener('click', () => this.refreshTorrents());
    this.shadowRoot.getElementById('btn-torrent-file-clear')?.addEventListener('click', () => this.clearSelectedFile());
    this.shadowRoot.getElementById('torrent-magnet')?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && this.canOperate()) this.addTorrent();
    });
    this.shadowRoot.getElementById('torrent-url')?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && this.canOperate()) this.addTorrent();
    });

    const fileInput = this.shadowRoot.getElementById('torrent-file');
    fileInput?.addEventListener('change', () => {
      const file = fileInput.files && fileInput.files[0] ? fileInput.files[0] : null;
      void this.handleFileSelection(file);
    });

    const dropzone = this.shadowRoot.getElementById('torrent-dropzone');
    if (dropzone) {
      dropzone.addEventListener('click', (e) => {
        if (!this.canOperate()) return;
        const target = e.target;
        if (!target || target === fileInput) return;
        if (target.getAttribute && target.getAttribute('type') === 'file') return;
        fileInput?.click();
      });
      dropzone.addEventListener('dragover', (e) => {
        e.preventDefault();
        if (this.canOperate()) dropzone.classList.add('dragover');
      });
      dropzone.addEventListener('dragleave', () => dropzone.classList.remove('dragover'));
      dropzone.addEventListener('drop', (e) => {
        e.preventDefault();
        dropzone.classList.remove('dragover');
        if (!this.canOperate()) return;
        const file = e.dataTransfer && e.dataTransfer.files ? e.dataTransfer.files[0] : null;
        if (file) void this.handleFileSelection(file);
      });
    }

    this.shadowRoot.getElementById('torrent-list')?.addEventListener('click', (e) => {
      const target = e.target;
      if (!target || !target.getAttribute) return;
      const action = target.getAttribute('data-action');
      const key = target.getAttribute('data-torrent-key');
      if (!action || !key) return;
      if (action === 'remove') {
        this.openRemoveModal(key);
      } else if (action === 'diagnose') {
        void this.showDiagnostics(key);
      } else if (action === 'pause') {
        void this.runTorrentAction('torrents.pause', key);
      } else if (action === 'resume') {
        void this.runTorrentAction('torrents.resume', key);
      }
    });
    this.shadowRoot.getElementById('torrent-additions')?.addEventListener('click', (e) => {
      const target = e.target;
      if (!target || !target.getAttribute) return;
      const dismissId = target.getAttribute('data-dismiss-add');
      if (dismissId) void this.dismissAddition(dismissId);
    });
    this.shadowRoot.getElementById('btn-remove-cancel')?.addEventListener('click', () => this.closeRemoveModal());
    this.shadowRoot.getElementById('btn-remove-confirm')?.addEventListener('click', () => void this.confirmRemove());
    this.shadowRoot.getElementById('remove-modal')?.addEventListener('click', (e) => {
      if (e.target && e.target.id === 'remove-modal') this.closeRemoveModal();
    });
  }

  setOutput(text) {
    this._outputText = text;
    const el = this.shadowRoot?.getElementById('output');
    if (el) el.textContent = text;
  }

  updateFileInfo() {
    const info = this.shadowRoot?.getElementById('torrent-file-info');
    const nameEl = this.shadowRoot?.getElementById('torrent-file-info-name');
    if (!info || !nameEl) return;
    if (this._selectedFile) {
      nameEl.textContent = `${this._selectedFile.name} (${this.formatBytes(this._selectedFile.size)})`;
      info.classList.add('visible');
    } else {
      nameEl.textContent = '';
      info.classList.remove('visible');
    }
  }

  clearSelectedFile(message) {
    this._fileReadToken += 1;
    this._selectedFile = null;
    const fileInput = this.shadowRoot?.getElementById('torrent-file');
    if (fileInput) fileInput.value = '';
    this.updateFileInfo();
    if (message) this.setOutput(message);
  }

  async handleFileSelection(file) {
    if (!this.canOperate()) return;
    if (!file) {
      this.clearSelectedFile();
      return;
    }
    const token = ++this._fileReadToken;
    if (file.size === 0) {
      this.clearSelectedFile(this.tr('エラー: 空の .torrent ファイルは使用できません'));
      return;
    }
    if (file.size > MAX_TORRENT_FILE_BYTES) {
      this.clearSelectedFile(this.tr('エラー: .torrent ファイルは 10 MiB 以下にしてください'));
      return;
    }
    this._selectedFile = null;
    this.updateFileInfo();
    this.setOutput(this.tr('{0} を読み込み中...', [file.name]));
    try {
      const base64 = await this.readFileAsBase64(file);
      if (token !== this._fileReadToken || !this.isConnected) return;
      if (!base64) throw new Error(this.tr('ファイル内容が空です'));
      this._selectedFile = { name: file.name, size: file.size, base64 };
      this.updateFileInfo();
      this.setOutput(this.tr('{0} を選択しました。torrent を追加を押してください。', [file.name]));
    } catch (e) {
      if (token !== this._fileReadToken || !this.isConnected) return;
      this.clearSelectedFile(this.tr('エラー: .torrent ファイルの読み込みに失敗しました: {0}', [e.message || String(e)]));
    }
  }

  readFileAsBase64(file) {
    return new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => {
        const result = typeof reader.result === 'string' ? reader.result : '';
        const comma = result.indexOf(',');
        resolve(comma >= 0 ? result.slice(comma + 1) : '');
      };
      reader.onerror = () => reject(reader.error || new Error('FileReader error'));
      reader.readAsDataURL(file);
    });
  }

  findTorrent(key) {
    return this._torrents.find((t) => this.torrentKey(t) === key);
  }

  torrentKey(t) {
    if (t && t.id !== null && t.id !== undefined) return String(t.id);
    return String(t && t.info_hash ? t.info_hash : '');
  }

  torrentIdValue(t) {
    if (t && t.id !== null && t.id !== undefined) return t.id;
    return t.info_hash;
  }

  async addTorrent() {
    if (!this._context || !this._context.callRpc) {
      this.setOutput(this.pick('エラー: PluginContext または callRpc が利用できません', 'Error: PluginContext or callRpc is not available'));
      return;
    }
    if (!this.canOperate()) {
      this.setOutput(this.tr('エラー: torrent の追加には operator 以上の権限が必要です'));
      return;
    }
    if (this._adding) return;

    const magnetInput = this.shadowRoot.getElementById('torrent-magnet');
    const urlInput = this.shadowRoot.getElementById('torrent-url');
    const magnet = (magnetInput?.value || '').trim();
    const torrentUrl = (urlInput?.value || '').trim();
    const hasFile = !!(this._selectedFile && this._selectedFile.base64);

    const sourceCount = (magnet ? 1 : 0) + (torrentUrl ? 1 : 0) + (hasFile ? 1 : 0);
    if (sourceCount === 0) {
      this.setOutput(this.tr('エラー: magnet リンクまたは .torrent URL を入力してください（.torrent ファイルも選択できます）'));
      return;
    }
    if (sourceCount > 1) {
      this.setOutput(this.tr('エラー: magnet リンク、.torrent URL、.torrent ファイルはどちらか一方だけ入力してください'));
      return;
    }

    const button = this.shadowRoot.getElementById('btn-torrent-add');
    this._adding = true;
    if (button) button.disabled = true;
    try {
      this.setOutput(this.tr('torrent を追加中...'));
      let params;
      if (magnet) {
        params = { magnet };
      } else if (torrentUrl) {
        params = { torrent_url: torrentUrl };
      } else {
        params = { torrent_file: this._selectedFile.base64 };
      }
      const res = await this._context.callRpc('torrents.add', params);
      const addId = res && res.add_id ? res.add_id : '';
      this.setOutput(this.tr('torrent 追加リクエストを受け付けました{0}。\n処理状況は「追加キュー / エラー」に表示されます。', [addId ? ` (add_id: ${addId})` : '']));
      if (magnetInput) magnetInput.value = '';
      if (urlInput) urlInput.value = '';
      this.clearSelectedFile();
      if (this._context.showNotification) {
        this._context.showNotification('success', this.tr('torrent の追加をキューに受け付けました'));
      }
      await this.refreshAll();
    } catch (e) {
      this.setOutput(this.tr('torrent 追加エラー:\n') + (e.message || String(e)));
    } finally {
      this._adding = false;
      if (button) button.disabled = !this.canOperate();
    }
  }

  async runTorrentAction(method, key) {
    if (!this.canOperate()) return;
    const torrent = this.findTorrent(key);
    if (!torrent) return;
    try {
      this.setOutput(this.tr('{0} を実行中...', [method]));
      await this._context.callRpc(method, { id: this.torrentIdValue(torrent) });
      this.setOutput(this.tr('{0} を実行しました', [method]));
      await this.refreshTorrents();
    } catch (e) {
      this.setOutput(this.tr('{0} エラー:\n', [method]) + (e.message || String(e)));
    }
  }

  openRemoveModal(key) {
    const torrent = this.findTorrent(key);
    if (!torrent || !this.canOperate()) return;
    this._pendingRemove = key;
    const nameEl = this.shadowRoot.getElementById('remove-modal-name');
    if (nameEl) nameEl.textContent = torrent.name || torrent.info_hash || key;
    const checkbox = this.shadowRoot.getElementById('torrent-delete-files');
    if (checkbox) checkbox.checked = false;
    const modal = this.shadowRoot.getElementById('remove-modal');
    if (modal) modal.classList.add('open');
  }

  closeRemoveModal() {
    this._pendingRemove = null;
    const modal = this.shadowRoot.getElementById('remove-modal');
    if (modal) modal.classList.remove('open');
  }

  async confirmRemove() {
    if (!this._pendingRemove) return;
    const key = this._pendingRemove;
    const torrent = this.findTorrent(key);
    const checkbox = this.shadowRoot.getElementById('torrent-delete-files');
    const deleteFiles = !!(checkbox && checkbox.checked);
    this.closeRemoveModal();
    if (!torrent) return;
    try {
      this.setOutput(this.tr('torrent を削除中...'));
      await this._context.callRpc('torrents.remove', {
        id: this.torrentIdValue(torrent),
        delete_files: deleteFiles,
      });
      this.setOutput(this.tr('torrent を削除しました'));
      await this.refreshTorrents();
    } catch (e) {
      this.setOutput(this.tr('torrent 削除エラー:\n') + (e.message || String(e)));
    }
  }

  async refreshTorrents() {
    return this.refreshAll();
  }

  async refreshAll() {
    if (this._refreshing || !this.shadowRoot || !this.canOperate() || !this._context || !this._context.callRpc) return;
    this._refreshing = true;
    try {
      try {
        const res = await this._context.callRpc('torrents.list', null);
        const list = res && Array.isArray(res.torrents) ? res.torrents : [];
        this._torrents = list;
        this._torrentsLoaded = true;
        this.renderTorrents();
      } catch (e) {
        if (!this._torrents.length) {
          const container = this.shadowRoot?.getElementById('torrent-list');
          if (container) {
            container.innerHTML = `<div class="empty" data-test="torrent-list-error">${this.escapeHtml(this.tr('torrent 一覧の取得に失敗しました: {0}', [e.message || String(e)]))}</div>`;
          }
        }
      }
      try {
        const res = await this._context.callRpc('torrents.additions', null);
        this._additions = res && Array.isArray(res.items) ? res.items : [];
        this._additionsLoaded = true;
        this.renderAdditions();
      } catch (e) {
        const container = this.shadowRoot?.getElementById('torrent-additions');
        if (container && !this._additions.length) {
          container.innerHTML = `<div class="empty" data-test="torrent-additions-error">${this.escapeHtml(this.tr('追加キューの取得に失敗しました: {0}', [e.message || String(e)]))}</div>`;
        }
      }
    } finally {
      this._refreshing = false;
    }
  }

  renderAdditions() {
    const container = this.shadowRoot?.getElementById('torrent-additions');
    if (!container) return;
    if (!this._additions.length) {
      container.innerHTML = `<div class="empty" data-test="torrent-additions-empty">${this.escapeHtml(this.tr('追加待ちはありません'))}</div>`;
      return;
    }
    container.innerHTML = this._additions
      .map((a) => {
        const status = String(a.status || 'pending').toLowerCase();
        const statusClass = /^[a-z0-9_-]+$/.test(status) ? status : 'pending';
        const labels = { pending: this.tr('待機中'), adding: this.tr('処理中'), added: this.tr('追加済み'), failed: this.tr('失敗') };
        const sourceLabels = { magnet: 'magnet', torrent_url: '.torrent URL', torrent_file: this.tr('.torrent ファイル') };
        const dismissable = status === 'failed' || status === 'added';
        const trackers = Array.isArray(a.trackers) && a.trackers.length
          ? `<div class="addition-meta">${this.escapeHtml(this.tr('トラッカー: {0}', [a.trackers.map((t) => this.escapeHtml(t)).join(', ')]))}</div>`
          : '';
        return `
          <div class="addition-row" data-test="torrent-addition-row" data-add-id="${this.escapeHtml(a.id)}">
            <div class="addition-top">
              <span class="addition-source">${this.escapeHtml(sourceLabels[a.source] || a.source || 'source')}${a.name ? ': ' + this.escapeHtml(a.name) : ''}</span>
              <span class="badge badge-${this.escapeHtml(statusClass)}" data-test="torrent-addition-status">${labels[status] || this.escapeHtml(status.toUpperCase())}</span>
              ${dismissable ? `<button type="button" class="btn-secondary btn-xs" data-dismiss-add="${this.escapeHtml(a.id)}" data-test="btn-dismiss-addition">${this.escapeHtml(this.tr('閉じる'))}</button>` : ''}
            </div>
            ${a.info_hash ? `<div class="addition-meta">info hash: ${this.escapeHtml(a.info_hash)}</div>` : ''}
            ${a.error ? `<div class="addition-meta error" data-test="torrent-addition-error">${this.escapeHtml(a.error)}</div>` : ''}
            ${trackers}
          </div>
        `;
      })
      .join('');
  }

  async dismissAddition(id) {
    try {
      await this._context.callRpc('torrents.dismiss', { id });
      await this.refreshAll();
    } catch (e) {
      this.setOutput(this.tr('追加キュー操作エラー:\n') + (e.message || String(e)));
    }
  }

  async showDiagnostics(key) {
    if (!this.canOperate()) return;
    const torrent = this.findTorrent(key);
    if (!torrent) return;
    try {
      this.setOutput(this.tr('診断情報を取得中...'));
      const res = await this._context.callRpc('torrents.diagnostics', { id: this.torrentIdValue(torrent) });
      this.setOutput(JSON.stringify(res, null, 2));
      if (this._context.showNotification) {
        this._context.showNotification('info', this.tr('診断情報を実行結果欄に表示しました'));
      }
    } catch (e) {
      this.setOutput(this.tr('診断エラー:\n') + (e.message || String(e)));
    }
  }

  renderTorrents() {
    const container = this.shadowRoot?.getElementById('torrent-list');
    if (!container) return;
    if (!this._torrents.length) {
      container.innerHTML = `<div class="empty" data-test="torrent-list-empty">${this.escapeHtml(this.tr('torrent はまだありません'))}</div>`;
      return;
    }
    const operable = this.canOperate();
    container.innerHTML = this._torrents
      .map((t) => {
        const key = this.torrentKey(t);
        const escapedKey = this.escapeHtml(key);
        const name = t.name || t.info_hash || key;
        const state = String(t.state || 'unknown').toLowerCase();
        const stateClass = /^[a-z0-9_-]+$/.test(state) ? state : 'unknown';
        const pct = typeof t.progress === 'number' ? Math.max(0, Math.min(100, t.progress)) : 0;
        const downloaded = this.formatBytes(t.downloaded_bytes || 0);
        const total = this.formatBytes(t.total_bytes || 0);
        const downRate = this.formatSpeed(t.download_bps || 0);
        const upRate = this.formatSpeed(t.upload_bps || 0);
        const peers = typeof t.peers === 'number' ? t.peers : 0;
        let actionButtons = '';
        if (operable) {
          actionButtons += `<button type="button" class="btn-secondary btn-xs" data-action="diagnose" data-torrent-key="${escapedKey}" data-test="torrent-diagnostics-btn">${this.escapeHtml(this.tr('診断'))}</button>`;
          if (state === 'paused') {
            actionButtons += `<button type="button" class="btn-secondary btn-xs" data-action="resume" data-torrent-key="${escapedKey}" data-test="torrent-resume-btn">${this.escapeHtml(this.tr('再開'))}</button>`;
          } else if (state === 'running' || state === 'initializing') {
            actionButtons += `<button type="button" class="btn-secondary btn-xs" data-action="pause" data-torrent-key="${escapedKey}" data-test="torrent-pause-btn">${this.escapeHtml(this.tr('一時停止'))}</button>`;
          }
          actionButtons += `<button type="button" class="btn-danger btn-xs" data-action="remove" data-torrent-key="${escapedKey}" data-test="torrent-remove-btn">${this.escapeHtml(this.tr('削除'))}</button>`;
        }
        return `
          <div class="torrent-row" data-test="torrent-row" data-torrent-key="${escapedKey}">
            <div class="torrent-top">
              <div class="torrent-title">${this.escapeHtml(name)}</div>
              <div class="torrent-actions">
                <span class="badge badge-${this.escapeHtml(stateClass)}" data-test="torrent-state">${this.escapeHtml(state.toUpperCase())}</span>
                ${actionButtons}
              </div>
            </div>
            <div class="progress-bar"><div class="progress-fill" style="width: ${pct}%"></div></div>
            <div class="torrent-meta strong" data-test="torrent-progress">${pct}% (${this.escapeHtml(downloaded)} / ${this.escapeHtml(total)})</div>
            <div class="torrent-meta">${this.escapeHtml(this.tr('下り {0} / 上り {1} / ピア: {2}', [downRate, upRate, peers]))}</div>
            ${t.output_folder ? `<div class="torrent-meta">${this.escapeHtml(this.tr('保存先: {0}', [t.output_folder]))}</div>` : ''}
            ${t.error ? `<div class="torrent-meta error" data-test="torrent-error">${this.escapeHtml(t.error)}</div>` : ''}
            <div class="torrent-meta">ID: ${escapedKey} / ${this.escapeHtml(t.info_hash || '')}</div>
          </div>
        `;
      })
      .join('');
  }

  formatBytes(bytes) {
    const value = Number(bytes) || 0;
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
    let v = value;
    let idx = 0;
    while (v >= 1024 && idx < units.length - 1) {
      v /= 1024;
      idx += 1;
    }
    return idx === 0 ? `${value} ${units[0]}` : `${v.toFixed(1)} ${units[idx]}`;
  }

  formatSpeed(bytesPerSec) {
    return `${this.formatBytes(bytesPerSec)}/s`;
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

if (!customElements.get('mop-plugin-torrent')) {
  customElements.define('mop-plugin-torrent', MopPluginTorrent);
}

export default MopPluginTorrent;
