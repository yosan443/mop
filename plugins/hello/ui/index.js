/**
 * Mop Hello Plugin UI - Web Component Custom Element
 * Completely isolated from host internals (no import of Vue, Pinia, or Vue Router).
 */

const PLUGIN_MESSAGES_EN = {
  'Hello プラグイン (mop.hello)': 'Hello Plugin (mop.hello)',
  'サンドボックス内で動作する Custom Element プラグインの動作確認': 'Verify a Custom Element plugin running inside the sandbox',
  'Ping ジョブを送信 (hello.ping)': 'Submit Ping job (hello.ping)',
  'ヘルスチェック': 'Health check',
  'プラグイン情報を照会': 'Inspect plugin metadata',
  'RPC 出力': 'RPC output',
  '準備完了。ボタンを押してプラグインバックエンドとの JSON-RPC 通信を確認してください。': 'Ready. Press a button to test JSON-RPC communication with the plugin backend.',
  'Ping ジョブを送信中...': 'Submitting Ping job...',
  'ジョブを送信しました:\n': 'Job submitted successfully:\n',
  'ジョブの送信に失敗しました:\n': 'Failed to submit job:\n',
  '診断を実行中...': 'Running doctor diagnosis...',
  '診断結果:\n': 'Doctor response:\n',
  '診断エラー:\n': 'Doctor error:\n',
  'プラグイン情報を取得中...': 'Querying describe...',
  'describe レスポンス:\n': 'Describe response:\n',
  'describe エラー:\n': 'Describe error:\n',
};
class MopPluginHello extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
    this._localeHandler = this.onLocaleChange.bind(this);
    this._outputText = undefined;
    this._context = null;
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
    const root = this.shadowRoot.querySelector('.hello-plugin-container');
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

  afterLocaleRender() {}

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
        .hello-plugin-container {
          --hl-bg: var(--mop-surface, #171b18);
          --hl-raised: var(--mop-surface-raised, #1e231f);
          --hl-inset: var(--mop-bg, #111411);
          --hl-hover: var(--mop-surface-hover, #252b26);
          --hl-border: var(--mop-border, #2b322d);
          --hl-border-strong: var(--mop-border-strong, #3d4640);
          --hl-text: var(--mop-text, #ecefe9);
          --hl-muted: var(--mop-text-muted, #9da69e);
          --hl-accent: var(--mop-accent, #6aa88b);
          --hl-accent-soft: var(--mop-accent-soft, rgba(106, 168, 139, 0.13));
          --hl-accent-contrast: var(--mop-accent-contrast, #0c1711);
          background: var(--hl-bg);
          color: var(--hl-text);
          border: 1px solid var(--hl-border);
          border-radius: 8px;
          padding: 18px;
          display: flex;
          flex-direction: column;
          gap: 16px;
        }
        .hello-plugin-container[data-theme="light"] {
          --hl-bg: #ffffff;
          --hl-raised: #f0f2ee;
          --hl-inset: #f3f4f1;
          --hl-hover: #e8ece6;
          --hl-border: #d9ded7;
          --hl-border-strong: #b9c2b9;
          --hl-text: #1a201c;
          --hl-muted: #566057;
          --hl-accent: #4f8767;
          --hl-accent-soft: rgba(79, 135, 103, 0.10);
          --hl-accent-contrast: #ffffff;
        }
        .header {
          display: flex;
          align-items: center;
          gap: 10px;
          padding-bottom: 12px;
          border-bottom: 1px solid var(--hl-border);
        }
        .icon {
          display: inline-flex;
          align-items: center;
          justify-content: center;
          width: 30px;
          height: 30px;
          flex-shrink: 0;
          border-radius: 4px;
          border: 1px solid var(--hl-border-strong);
          background: var(--hl-accent-soft);
          color: var(--hl-accent);
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.82rem;
          font-weight: 700;
        }
        h2 { margin: 0; font-size: 1rem; font-weight: 650; line-height: 1.3; }
        p { margin: 0; color: var(--hl-muted); font-size: 0.78rem; line-height: 1.5; }
        .title-group p { margin-top: 2px; }
        .actions { display: flex; flex-wrap: wrap; gap: 8px; }
        button {
          font-family: inherit;
          font-size: 0.78rem;
          font-weight: 600;
          border-radius: 4px;
          padding: 8px 12px;
          cursor: pointer;
          border: 1px solid var(--hl-border-strong);
          background: var(--hl-raised);
          color: var(--hl-text);
          transition: background-color 140ms ease;
        }
        button:hover:not(:disabled) { background: var(--hl-hover); }
        button.secondary { background: var(--hl-raised); }
        button:focus-visible { outline: 2px solid var(--hl-accent); outline-offset: 2px; }
        .output-section { display: flex; flex-direction: column; gap: 5px; }
        .output-label { font-size: 0.76rem; font-weight: 600; color: var(--hl-muted); }
        .output-box {
          background: var(--hl-inset);
          border: 1px solid var(--hl-border);
          border-radius: 4px;
          padding: 10px 12px;
          font-family: var(--font-mono, ui-monospace, monospace);
          font-size: 0.74rem;
          min-height: 84px;
          max-height: 260px;
          overflow-y: auto;
          white-space: pre-wrap;
          overflow-wrap: anywhere;
          color: var(--hl-muted);
        }
      </style>

      <div class="hello-plugin-container" data-theme="${theme}">
        <div class="header">
          <span class="icon">H</span>
          <div class="title-group">
            <h2>${this.tr('Hello プラグイン (mop.hello)')}</h2>
            <p>${this.tr('サンドボックス内で動作する Custom Element プラグインの動作確認')}</p>
          </div>
        </div>

        <div class="actions">
          <button id="btn-ping">${this.tr('Ping ジョブを送信 (hello.ping)')}</button>
          <button id="btn-doctor" class="secondary">${this.tr('ヘルスチェック')}</button>
          <button id="btn-describe" class="secondary">${this.tr('プラグイン情報を照会')}</button>
        </div>

        <div class="output-section">
          <span class="output-label">${this.tr('RPC 出力')}</span>
          <div id="output" class="output-box">${this.tr('準備完了。ボタンを押してプラグインバックエンドとの JSON-RPC 通信を確認してください。')}</div>
        </div>
      </div>
    `;

    this.shadowRoot.getElementById('btn-ping')?.addEventListener('click', () => this.sendPing());
    this.shadowRoot.getElementById('btn-doctor')?.addEventListener('click', () => this.runDoctor());
    this.shadowRoot.getElementById('btn-describe')?.addEventListener('click', () => this.inspectMeta());
    if (this._outputText !== undefined) this.setOutput(this._outputText);
  }

  setOutput(text) {
    this._outputText = text;
    const el = this.shadowRoot.getElementById('output');
    if (el) el.textContent = text;
  }

  async sendPing() {
    const output = this.shadowRoot.getElementById('output');
    if (!this._context || !this._context.callRpc) {
      if (output) output.textContent = this.pick('エラー: ホストから PluginContext または callRpc が提供されていません', 'Error: PluginContext or callRpc was not provided by the host');
      return;
    }

    try {
      if (output) output.textContent = this.tr('Ping ジョブを送信中...');
      const res = await this._context.callRpc('job.submit', {
        job_type: 'hello.ping',
        payload: { message: this.pick('UI から Ping', 'Ping from UI') }
      });
      if (output) output.textContent = this.tr('ジョブを送信しました:\n') + JSON.stringify(res, null, 2);
    } catch (e) {
      if (output) output.textContent = this.tr('ジョブの送信に失敗しました:\n') + (e.message || String(e));
    }
  }

  async runDoctor() {
    const output = this.shadowRoot.getElementById('output');
    if (!this._context || !this._context.callRpc) {
      if (output) output.textContent = this.pick('エラー: PluginContext が利用できません', 'Error: PluginContext is not available');
      return;
    }

    try {
      if (output) output.textContent = this.tr('診断を実行中...');
      const res = await this._context.callRpc('doctor', null);
      if (output) output.textContent = this.tr('診断結果:\n') + JSON.stringify(res, null, 2);
    } catch (e) {
      if (output) output.textContent = this.tr('診断エラー:\n') + (e.message || String(e));
    }
  }

  async inspectMeta() {
    const output = this.shadowRoot.getElementById('output');
    if (!this._context || !this._context.callRpc) {
      if (output) output.textContent = this.pick('エラー: PluginContext が利用できません', 'Error: PluginContext is not available');
      return;
    }

    try {
      if (output) output.textContent = this.tr('プラグイン情報を取得中...');
      const res = await this._context.callRpc('describe', null);
      if (output) output.textContent = this.tr('describe レスポンス:\n') + JSON.stringify(res, null, 2);
    } catch (e) {
      if (output) output.textContent = this.tr('describe エラー:\n') + (e.message || String(e));
    }
  }
}

if (!customElements.get('mop-plugin-hello')) {
  customElements.define('mop-plugin-hello', MopPluginHello);
}

export default MopPluginHello;
