/**
 * Mop Hello Plugin UI - Web Component Custom Element
 * Completely isolated from host internals (no import of Vue, Pinia, or Vue Router).
 */
class MopPluginHello extends HTMLElement {
  constructor() {
    super();
    this.attachShadow({ mode: 'open' });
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
    const root = this.shadowRoot.querySelector('.hello-plugin-container');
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
            <h2>Hello Plugin (mop.hello)</h2>
            <p>サンドボックス内で動作する Custom Element プラグインの動作確認</p>
          </div>
        </div>

        <div class="actions">
          <button id="btn-ping">Ping ジョブを送信 (hello.ping)</button>
          <button id="btn-doctor" class="secondary">ヘルスチェック</button>
          <button id="btn-describe" class="secondary">プラグイン情報を照会</button>
        </div>

        <div class="output-section">
          <span class="output-label">RPC 出力</span>
          <div id="output" class="output-box">準備完了。ボタンを押してプラグインバックエンドとの JSON-RPC 通信を確認してください。</div>
        </div>
      </div>
    `;

    this.shadowRoot.getElementById('btn-ping')?.addEventListener('click', () => this.sendPing());
    this.shadowRoot.getElementById('btn-doctor')?.addEventListener('click', () => this.runDoctor());
    this.shadowRoot.getElementById('btn-describe')?.addEventListener('click', () => this.inspectMeta());
  }

  async sendPing() {
    const output = this.shadowRoot.getElementById('output');
    if (!this._context || !this._context.callRpc) {
      if (output) output.textContent = 'Error: PluginContext or callRpc not provided by host';
      return;
    }

    try {
      if (output) output.textContent = 'Submitting hello.ping job...';
      const res = await this._context.callRpc('job.submit', {
        job_type: 'hello.ping',
        payload: { message: 'Ping from UI' }
      });
      if (output) output.textContent = 'Job submitted successfully:\n' + JSON.stringify(res, null, 2);
    } catch (e) {
      if (output) output.textContent = 'Failed to submit job:\n' + (e.message || String(e));
    }
  }

  async runDoctor() {
    const output = this.shadowRoot.getElementById('output');
    if (!this._context || !this._context.callRpc) {
      if (output) output.textContent = 'Error: PluginContext not available';
      return;
    }

    try {
      if (output) output.textContent = 'Running doctor diagnosis...';
      const res = await this._context.callRpc('doctor', null);
      if (output) output.textContent = 'Doctor response:\n' + JSON.stringify(res, null, 2);
    } catch (e) {
      if (output) output.textContent = 'Doctor error:\n' + (e.message || String(e));
    }
  }

  async inspectMeta() {
    const output = this.shadowRoot.getElementById('output');
    if (!this._context || !this._context.callRpc) {
      if (output) output.textContent = 'Error: PluginContext not available';
      return;
    }

    try {
      if (output) output.textContent = 'Querying describe...';
      const res = await this._context.callRpc('describe', null);
      if (output) output.textContent = 'Describe response:\n' + JSON.stringify(res, null, 2);
    } catch (e) {
      if (output) output.textContent = 'Describe error:\n' + (e.message || String(e));
    }
  }
}

if (!customElements.get('mop-plugin-hello')) {
  customElements.define('mop-plugin-hello', MopPluginHello);
}

export default MopPluginHello;
