/**
 * Mop Torrent Plugin UI - Web Component Custom Element (<mop-plugin-torrent>)
 * Isolated from host internals (no import of Vue, Pinia, or Vue Router).
 * Context: { pluginId, apiBaseUrl, currentUser, theme, callRpc, showNotification }
 */
class MopPluginTorrent extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
    this._context = null;
    this._themeHandler = this.onThemeChange.bind(this);
    this._pollTimer = null;
    this._torrents = [];
    this._pendingRemove = null;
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
    if (!this.canOperate()) return;
    this.refreshTorrents();
    this._pollTimer = setInterval(() => this.refreshTorrents(), 2000);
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
        .torrent-plugin-container {
          background: rgba(30, 41, 59, 0.7);
          border: 1px solid rgba(255, 255, 255, 0.1);
          border-radius: 12px;
          padding: 24px;
          backdrop-filter: blur(12px);
          display: flex;
          flex-direction: column;
          gap: 20px;
        }
        .torrent-plugin-container[data-theme="light"] {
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
        .torrent-plugin-container[data-theme="light"] .header {
          border-bottom-color: rgba(0, 0, 0, 0.08);
        }
        .title-group {
          display: flex;
          align-items: center;
          gap: 12px;
        }
        .icon { font-size: 30px; }
        h2 { margin: 0; font-size: 1.25rem; font-weight: 600; }
        p { margin: 0; color: #94a3b8; font-size: 0.88rem; }
        .torrent-plugin-container[data-theme="light"] p { color: #64748b; }
        .form-card {
          display: flex;
          flex-direction: column;
          gap: 14px;
          padding: 16px;
          border-radius: 10px;
          background: rgba(255, 255, 255, 0.03);
          border: 1px solid rgba(255, 255, 255, 0.08);
        }
        .torrent-plugin-container[data-theme="light"] .form-card {
          background: #f8fafc;
          border-color: #e2e8f0;
        }
        .form-group { display: flex; flex-direction: column; gap: 6px; }
        label { font-size: 0.85rem; font-weight: 500; }
        input[type="text"] {
          background: rgba(15, 23, 42, 0.6);
          border: 1px solid rgba(255, 255, 255, 0.12);
          border-radius: 6px;
          padding: 8px 12px;
          color: inherit;
          font-size: 0.9rem;
        }
        .torrent-plugin-container[data-theme="light"] input[type="text"] {
          background: #ffffff;
          border-color: #cbd5e1;
          color: #0f172a;
        }
        .actions-row { display: flex; gap: 12px; align-items: center; }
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
        button.btn-primary:disabled { opacity: 0.5; cursor: not-allowed; }
        button.btn-secondary {
          background: rgba(255, 255, 255, 0.1);
          color: inherit;
          border: 1px solid rgba(255, 255, 255, 0.1);
          border-radius: 8px;
          padding: 6px 12px;
          font-size: 0.82rem;
          cursor: pointer;
        }
        .torrent-plugin-container[data-theme="light"] button.btn-secondary {
          background: #e2e8f0;
          border-color: #cbd5e1;
          color: #1e293b;
        }
        button.btn-danger {
          background: rgba(239, 68, 68, 0.2);
          color: #f87171;
          border: 1px solid rgba(239, 68, 68, 0.4);
          border-radius: 8px;
          padding: 6px 12px;
          font-size: 0.82rem;
          cursor: pointer;
        }
        .notice {
          padding: 10px 12px;
          border-radius: 8px;
          font-size: 0.85rem;
          background: rgba(245, 158, 11, 0.15);
          border: 1px solid rgba(245, 158, 11, 0.35);
          color: #fbbf24;
        }
        .list-header {
          display: flex;
          align-items: center;
          justify-content: space-between;
        }
        .torrent-list { display: flex; flex-direction: column; gap: 10px; }
        .torrent-row {
          display: flex;
          flex-direction: column;
          gap: 6px;
          padding: 12px;
          border-radius: 8px;
          background: rgba(15, 23, 42, 0.5);
          border: 1px solid rgba(255, 255, 255, 0.07);
        }
        .torrent-plugin-container[data-theme="light"] .torrent-row {
          background: #ffffff;
          border-color: #e2e8f0;
        }
        .torrent-top {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: 12px;
        }
        .torrent-title { font-size: 0.9rem; font-weight: 500; word-break: break-all; }
        .torrent-meta { font-size: 0.78rem; color: #94a3b8; word-break: break-all; }
        .torrent-plugin-container[data-theme="light"] .torrent-meta { color: #64748b; }
        .torrent-actions { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
        .badge {
          display: inline-block;
          padding: 2px 8px;
          border-radius: 4px;
          font-size: 0.72rem;
          font-weight: 600;
        }
        .badge-running { background: rgba(59, 130, 246, 0.2); color: #60a5fa; }
        .badge-initializing { background: rgba(245, 158, 11, 0.2); color: #fbbf24; }
        .badge-paused { background: rgba(148, 163, 184, 0.2); color: #cbd5e1; }
        .badge-error { background: rgba(239, 68, 68, 0.2); color: #f87171; }
        .badge-unknown { background: rgba(148, 163, 184, 0.2); color: #cbd5e1; }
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
        .empty {
          padding: 14px;
          text-align: center;
          color: #94a3b8;
          font-size: 0.85rem;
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
        .torrent-plugin-container[data-theme="light"] .output-box {
          background: #f8fafc;
          border-color: #e2e8f0;
          color: #6d28d9;
        }
        .modal-overlay {
          position: fixed;
          inset: 0;
          background: rgba(0, 0, 0, 0.55);
          display: none;
          align-items: center;
          justify-content: center;
          z-index: 1000;
        }
        .modal-overlay.open { display: flex; }
        .modal-card {
          width: min(440px, 90vw);
          background: #1e293b;
          color: #f1f5f9;
          border: 1px solid rgba(255, 255, 255, 0.12);
          border-radius: 12px;
          padding: 20px;
          display: flex;
          flex-direction: column;
          gap: 14px;
        }
        .modal-card h3 { margin: 0; font-size: 1.05rem; }
        .modal-actions { display: flex; justify-content: flex-end; gap: 10px; }
      </style>

      <div class="torrent-plugin-container" data-theme="${theme}">
        <div class="header">
          <div class="title-group">
            <span class="icon">🧲</span>
            <div>
              <h2>Torrent Client (mop.torrent)</h2>
              <p>magnet リンクまたは .torrent URL からダウンロードします (librqbit)</p>
            </div>
          </div>
        </div>

        ${operable ? '' : '<div class="notice" data-test="torrent-permission-notice">torrent の追加・操作には operator 以上の権限が必要です。</div>'}

        <div class="form-card">
          <div class="form-group">
            <label for="torrent-magnet">magnet リンク (どちらか一方):</label>
            <input type="text" id="torrent-magnet" data-test="torrent-magnet" placeholder="magnet:?xt=urn:btih:..." ${operable ? '' : 'disabled'} />
          </div>
          <div class="form-group">
            <label for="torrent-url">.torrent URL (http / https、どちらか一方):</label>
            <input type="text" id="torrent-url" data-test="torrent-url" placeholder="https://example.com/file.torrent" ${operable ? '' : 'disabled'} />
          </div>
          <div class="actions-row">
            <button id="btn-torrent-add" data-test="btn-torrent-add" class="btn-primary" ${operable ? '' : 'disabled'}>torrent を追加</button>
          </div>
        </div>

        <div class="list-header">
          <h3 style="margin: 0; font-size: 1rem;">torrent 一覧</h3>
          <button id="btn-torrent-refresh" data-test="btn-torrent-refresh" class="btn-secondary">更新</button>
        </div>
        <div id="torrent-list" class="torrent-list" data-test="torrent-list">
          <div class="empty">${operable ? 'torrent 一覧を読み込み中...' : 'operator 以上の権限で表示できます'}</div>
        </div>

        <div>
          <p style="margin-bottom: 6px; font-weight: 500;">実行結果 / エラー:</p>
          <div id="output" class="output-box" data-test="torrent-output">準備完了。magnet または .torrent URL を入力してください。</div>
        </div>

        <div id="remove-modal" class="modal-overlay" data-test="torrent-remove-modal">
          <div class="modal-card">
            <h3>torrent の削除</h3>
            <p id="remove-modal-name" style="color: #cbd5e1;"></p>
            <label style="display: flex; gap: 8px; align-items: flex-start; font-weight: 400;">
              <input type="checkbox" id="torrent-delete-files" data-test="torrent-delete-files" />
              <span>ダウンロード済みファイルも削除する</span>
            </label>
            <p style="font-size: 0.78rem; color: #94a3b8;">
              ファイル削除は download_dir 配下にあることを検証してから実行されます。削除できない場合は拒否されます。
            </p>
            <div class="modal-actions">
              <button id="btn-remove-cancel" data-test="btn-remove-cancel" class="btn-secondary">キャンセル</button>
              <button id="btn-remove-confirm" data-test="btn-remove-confirm" class="btn-danger">削除する</button>
            </div>
          </div>
        </div>
      </div>
    `;

    this.bindEvents();
  }

  bindEvents() {
    this.shadowRoot.getElementById('btn-torrent-add')?.addEventListener('click', () => this.addTorrent());
    this.shadowRoot.getElementById('btn-torrent-refresh')?.addEventListener('click', () => this.refreshTorrents());
    this.shadowRoot.getElementById('torrent-magnet')?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && this.canOperate()) this.addTorrent();
    });
    this.shadowRoot.getElementById('torrent-url')?.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && this.canOperate()) this.addTorrent();
    });
    this.shadowRoot.getElementById('torrent-list')?.addEventListener('click', (e) => {
      const target = e.target;
      if (!target || !target.getAttribute) return;
      const action = target.getAttribute('data-action');
      const key = target.getAttribute('data-torrent-key');
      if (!action || !key) return;
      if (action === 'remove') {
        this.openRemoveModal(key);
      } else if (action === 'pause') {
        this.runTorrentAction('torrents.pause', key);
      } else if (action === 'resume') {
        this.runTorrentAction('torrents.resume', key);
      }
    });
    this.shadowRoot.getElementById('btn-remove-cancel')?.addEventListener('click', () => this.closeRemoveModal());
    this.shadowRoot.getElementById('btn-remove-confirm')?.addEventListener('click', () => this.confirmRemove());
  }

  setOutput(text) {
    const el = this.shadowRoot.getElementById('output');
    if (el) el.textContent = text;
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
      this.setOutput('Error: PluginContext or callRpc not available');
      return;
    }
    if (!this.canOperate()) {
      this.setOutput('エラー: torrent の追加には operator 以上の権限が必要です');
      return;
    }
    const magnetInput = this.shadowRoot.getElementById('torrent-magnet');
    const urlInput = this.shadowRoot.getElementById('torrent-url');
    const magnet = (magnetInput?.value || '').trim();
    const torrentUrl = (urlInput?.value || '').trim();

    if (magnet && torrentUrl) {
      this.setOutput('エラー: magnet リンクと .torrent URL はどちらか一方だけ入力してください');
      return;
    }
    if (!magnet && !torrentUrl) {
      this.setOutput('エラー: magnet リンクまたは .torrent URL を入力してください');
      return;
    }

    const button = this.shadowRoot.getElementById('btn-torrent-add');
    if (button) button.disabled = true;
    try {
      this.setOutput('torrent を追加中...');
      const params = magnet ? { magnet } : { torrent_url: torrentUrl };
      const res = await this._context.callRpc('torrents.add', params);
      this.setOutput('torrent を追加しました:\n' + JSON.stringify(res, null, 2));
      if (magnetInput) magnetInput.value = '';
      if (urlInput) urlInput.value = '';
      if (this._context.showNotification) {
        this._context.showNotification('success', 'torrent を追加しました');
      }
      await this.refreshTorrents();
    } catch (e) {
      this.setOutput('torrent 追加エラー:\n' + (e.message || String(e)));
    } finally {
      if (button) button.disabled = !this.canOperate();
    }
  }

  async runTorrentAction(method, key) {
    if (!this.canOperate()) return;
    const torrent = this.findTorrent(key);
    if (!torrent) return;
    try {
      this.setOutput(`${method} を実行中...`);
      await this._context.callRpc(method, { id: this.torrentIdValue(torrent) });
      this.setOutput(`${method} を実行しました`);
      await this.refreshTorrents();
    } catch (e) {
      this.setOutput(`${method} エラー:\n` + (e.message || String(e)));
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
      this.setOutput('torrent を削除中...');
      await this._context.callRpc('torrents.remove', {
        id: this.torrentIdValue(torrent),
        delete_files: deleteFiles,
      });
      this.setOutput('torrent を削除しました');
      await this.refreshTorrents();
    } catch (e) {
      this.setOutput('torrent 削除エラー:\n' + (e.message || String(e)));
    }
  }

  async refreshTorrents() {
    if (this._refreshing || !this.shadowRoot || !this.canOperate()) return;
    this._refreshing = true;
    try {
      const res = await this._context.callRpc('torrents.list', null);
      const list = res && Array.isArray(res.torrents) ? res.torrents : [];
      this._torrents = list;
      this.renderTorrents();
    } catch (e) {
      if (!this._torrents.length) {
        const container = this.shadowRoot?.getElementById('torrent-list');
        if (container) {
          container.innerHTML = `<div class="empty" data-test="torrent-list-error">torrent 一覧の取得に失敗しました: ${this.escapeHtml(e.message || String(e))}</div>`;
        }
      }
    } finally {
      this._refreshing = false;
    }
  }

  renderTorrents() {
    const container = this.shadowRoot?.getElementById('torrent-list');
    if (!container) return;
    if (!this._torrents.length) {
      container.innerHTML = '<div class="empty" data-test="torrent-list-empty">torrent はまだありません</div>';
      return;
    }
    const operable = this.canOperate();
    container.innerHTML = this._torrents
      .map((t) => {
        const key = this.torrentKey(t);
        const name = t.name || t.info_hash || key;
        const state = String(t.state || 'unknown');
        const pct = typeof t.progress === 'number' ? Math.max(0, Math.min(100, t.progress)) : 0;
        const downloaded = this.formatBytes(t.downloaded_bytes || 0);
        const total = this.formatBytes(t.total_bytes || 0);
        const downRate = this.formatSpeed(t.download_bps || 0);
        const upRate = this.formatSpeed(t.upload_bps || 0);
        const peers = typeof t.peers === 'number' ? t.peers : 0;
        let actionButtons = '';
        if (operable) {
          if (state === 'paused') {
            actionButtons += `<button class="btn-secondary" data-action="resume" data-torrent-key="${this.escapeHtml(key)}" data-test="torrent-resume-btn">再開</button>`;
          } else if (state === 'running' || state === 'initializing') {
            actionButtons += `<button class="btn-secondary" data-action="pause" data-torrent-key="${this.escapeHtml(key)}" data-test="torrent-pause-btn">一時停止</button>`;
          }
          actionButtons += `<button class="btn-danger" data-action="remove" data-torrent-key="${this.escapeHtml(key)}" data-test="torrent-remove-btn">削除</button>`;
        }
        return `
          <div class="torrent-row" data-test="torrent-row" data-torrent-key="${this.escapeHtml(key)}">
            <div class="torrent-top">
              <div class="torrent-title">${this.escapeHtml(name)}</div>
              <div class="torrent-actions">
                <span class="badge badge-${this.escapeHtml(state)}" data-test="torrent-state">${this.escapeHtml(state.toUpperCase())}</span>
                ${actionButtons}
              </div>
            </div>
            <div class="progress-bar"><div class="progress-fill" style="width: ${pct}%"></div></div>
            <div class="torrent-meta" data-test="torrent-progress">${pct}% (${this.escapeHtml(downloaded)} / ${this.escapeHtml(total)})</div>
            <div class="torrent-meta">↓ ${this.escapeHtml(downRate)} / ↑ ${this.escapeHtml(upRate)} / ピア: ${peers}</div>
            ${t.error ? `<div class="torrent-meta" style="color: #f87171;" data-test="torrent-error">${this.escapeHtml(t.error)}</div>` : ''}
            <div class="torrent-meta">ID: ${this.escapeHtml(key)} / ${this.escapeHtml(t.info_hash || '')}</div>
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
