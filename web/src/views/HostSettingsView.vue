<script setup lang="ts">
import { tr } from '../i18n';
import { apiError, errorText } from '../apiError';
import { computed, onMounted, ref } from 'vue';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';

interface HostConfig {
  server: { bind: string; public_url: string | null };
  database: { path: string };
  auth: { registration: 'first_user' | 'open' | 'closed'; min_password_len: number; session_hours: number };
  resources: {
    fake: boolean;
    systemd: { units: string[]; allow_actions: string[] };
    docker: { containers: string[]; label_selector: string; allow_actions: string[] };
  };
  limits: {
    logs: {
      history_lines_per_resource: number;
      ring_buffer_lines_per_resource: number;
      max_line_bytes: number;
      max_streams_per_user: number;
      max_streams_per_instance: number;
    };
    actions: { rate_limit_per_user_per_minute: number };
  };
  plugins: {
    dir: string;
    run_dir: string;
    crash_limit: number;
    crash_window_secs: number;
    use_systemd_transient: boolean;
  };
  backup: { dir: string };
  notifications: {
    webhook: {
      endpoint: string;
      topic: string | null;
      bearer_env: string | null;
      bearer_file: string | null;
    } | null;
  };
}

interface ConfigResponse {
  applied: HostConfig;
  draft: HostConfig | null;
  config_path: string | null;
  config_exists: boolean;
  restart_required: boolean;
}

interface SystemdCandidate {
  name: string;
  description: string;
  load_state: string;
  active_state: string;
  sub_state: string;
  allowlisted: boolean;
}

interface DockerCandidate {
  name: string;
  image: string;
  state: string;
  status: string;
  allowlisted: boolean;
}

const emptyConfig = (): HostConfig => ({
  server: { bind: '127.0.0.1:8787', public_url: null },
  database: { path: '/var/lib/mop/mop.db' },
  auth: { registration: 'first_user', min_password_len: 10, session_hours: 12 },
  resources: {
    fake: false,
    systemd: { units: [], allow_actions: ['start', 'stop', 'restart'] },
    docker: { containers: [], label_selector: 'mop.managed=true', allow_actions: ['start', 'stop', 'restart'] },
  },
  limits: {
    logs: {
      history_lines_per_resource: 500,
      ring_buffer_lines_per_resource: 5000,
      max_line_bytes: 65536,
      max_streams_per_user: 5,
      max_streams_per_instance: 50,
    },
    actions: { rate_limit_per_user_per_minute: 10 },
  },
  plugins: {
    dir: '/var/lib/mop/plugins',
    run_dir: '/run/mop',
    crash_limit: 5,
    crash_window_secs: 300,
    use_systemd_transient: false,
  },
  backup: { dir: '/var/lib/mop/backups' },
  notifications: { webhook: null },
});

const form = ref<HostConfig>(emptyConfig());
const webhookEnabled = ref(false);
const loading = ref(true);
const busy = ref(false);
const dirty = ref(false);
const hasDraft = ref(false);
const configPath = ref<string | null>(null);
const configExists = ref(false);
const restartRequired = ref(false);
const errorMessage = ref('');
const successMessage = ref('');
const changedKeys = ref<string[]>([]);
const restartScheduled = ref(false);
const polkitCopied = ref(false);

const systemdCandidates = ref<SystemdCandidate[]>([]);
const dockerCandidates = ref<DockerCandidate[]>([]);
const loadingSystemdCandidates = ref(false);
const loadingDockerCandidates = ref(false);
const systemdCandidatesLoaded = ref(false);
const dockerCandidatesLoaded = ref(false);
const systemdCandidateError = ref('');
const dockerCandidateError = ref('');
const systemdCandidateQuery = ref('');
const dockerCandidateQuery = ref('');

const actions = ['start', 'stop', 'restart'];

const canSave = computed(() => !busy.value && !loading.value && dirty.value);
const canApply = computed(() => !busy.value && !loading.value && hasDraft.value && !dirty.value);

const filteredSystemdCandidates = computed(() => {
  const query = systemdCandidateQuery.value.trim().toLowerCase();
  if (!query) return systemdCandidates.value;
  return systemdCandidates.value.filter((c) =>
    c.name.toLowerCase().includes(query) || c.description.toLowerCase().includes(query),
  );
});

const filteredDockerCandidates = computed(() => {
  const query = dockerCandidateQuery.value.trim().toLowerCase();
  if (!query) return dockerCandidates.value;
  return dockerCandidates.value.filter((c) =>
    c.name.toLowerCase().includes(query)
    || c.image.toLowerCase().includes(query)
    || c.status.toLowerCase().includes(query),
  );
});

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

function applyLoadedConfig(res: ConfigResponse) {
  const source = res.draft ?? res.applied;
  const cfg = clone(source);
  cfg.notifications = cfg.notifications ?? { webhook: null };
  form.value = cfg;
  webhookEnabled.value = !!cfg.notifications.webhook;
  if (!cfg.notifications.webhook) {
    cfg.notifications.webhook = { endpoint: '', topic: null, bearer_env: null, bearer_file: null };
  }
  configPath.value = res.config_path;
  configExists.value = res.config_exists;
  restartRequired.value = res.restart_required;
  hasDraft.value = !!res.draft;
  dirty.value = false;
  systemdCandidates.value = [];
  dockerCandidates.value = [];
  systemdCandidatesLoaded.value = false;
  dockerCandidatesLoaded.value = false;
  systemdCandidateError.value = '';
  dockerCandidateError.value = '';
  systemdCandidateQuery.value = '';
  dockerCandidateQuery.value = '';
}

function buildPayload(): HostConfig {
  const cfg = clone(form.value);
  cfg.server.public_url = cfg.server.public_url?.trim() ? cfg.server.public_url.trim() : null;
  const webhook = cfg.notifications.webhook;
  if (webhookEnabled.value && webhook) {
    cfg.notifications.webhook = {
      endpoint: webhook.endpoint.trim(),
      topic: webhook.topic?.trim() ? webhook.topic.trim() : null,
      bearer_env: webhook.bearer_env?.trim() ? webhook.bearer_env.trim() : null,
      bearer_file: webhook.bearer_file?.trim() ? webhook.bearer_file.trim() : null,
    };
  } else {
    cfg.notifications.webhook = null;
  }
  return cfg;
}

async function loadConfig() {
  loading.value = true;
  errorMessage.value = '';
  try {
    const res = await fetch('/api/v1/config', { credentials: 'include' });
    const data = await res.json();
    if (!res.ok) throw apiError(res.status, data, '設定の読み込みに失敗しました', 'Failed to load settings');
    applyLoadedConfig(data as ConfigResponse);
  } catch (err: any) {
    errorMessage.value = errorText(err, '設定の読み込みに失敗しました', 'Failed to load settings');
  } finally {
    loading.value = false;
  }
}

function markDirty() {
  dirty.value = true;
  successMessage.value = '';
}

function toggleAction(list: string[], action: string, checked: boolean) {
  const idx = list.indexOf(action);
  if (checked && idx === -1) list.push(action);
  if (!checked && idx !== -1) list.splice(idx, 1);
  markDirty();
}

function setWebhookEnabled(checked: boolean) {
  webhookEnabled.value = checked;
  markDirty();
}

const polkitCommand = computed(
  () => `sudo mop --config ${configPath.value || '/etc/mop/config.toml'} polkit-rules --output /etc/polkit-1/rules.d/50-mop.rules`,
);

function isSystemdInDraft(name: string) {
  return form.value.resources.systemd.units.includes(name);
}

function isDockerInDraft(name: string) {
  return form.value.resources.docker.containers.includes(name);
}

function addSystemdCandidate(name: string) {
  if (isSystemdInDraft(name)) return;
  form.value.resources.systemd.units.push(name);
  markDirty();
}

function removeSystemdCandidate(name: string) {
  const idx = form.value.resources.systemd.units.indexOf(name);
  if (idx === -1) return;
  form.value.resources.systemd.units.splice(idx, 1);
  markDirty();
}

function addDockerCandidate(name: string) {
  if (isDockerInDraft(name)) return;
  form.value.resources.docker.containers.push(name);
  markDirty();
}

function removeDockerCandidate(name: string) {
  const idx = form.value.resources.docker.containers.indexOf(name);
  if (idx === -1) return;
  form.value.resources.docker.containers.splice(idx, 1);
  markDirty();
}

async function copyPolkitCommand() {
  const command = polkitCommand.value;
  try {
    await navigator.clipboard.writeText(command);
  } catch {
    const textarea = document.createElement('textarea');
    textarea.value = command;
    textarea.style.position = 'fixed';
    textarea.style.opacity = '0';
    document.body.appendChild(textarea);
    textarea.select();
    document.execCommand('copy');
    textarea.remove();
  }
  polkitCopied.value = true;
  window.setTimeout(() => {
    polkitCopied.value = false;
  }, 2000);
}

async function loadSystemdCandidates() {
  loadingSystemdCandidates.value = true;
  systemdCandidateError.value = '';
  systemdCandidatesLoaded.value = true;
  try {
    const res = await fetch('/api/v1/config/candidates/systemd', { credentials: 'include' });
    const data = await res.json().catch(() => null);
    if (!res.ok) {
      throw apiError(res.status, data ?? {}, `Systemd 候補の取得に失敗しました (${res.status})`, `Failed to load systemd candidates (${res.status})`);
    }
    systemdCandidates.value = Array.isArray(data) ? data : [];
  } catch (err: any) {
    systemdCandidateError.value = errorText(err, 'Systemd 候補の取得に失敗しました', 'Failed to load systemd candidates');
  } finally {
    loadingSystemdCandidates.value = false;
  }
}

async function loadDockerCandidates() {
  loadingDockerCandidates.value = true;
  dockerCandidateError.value = '';
  dockerCandidatesLoaded.value = true;
  try {
    const res = await fetch('/api/v1/config/candidates/docker', { credentials: 'include' });
    const data = await res.json().catch(() => null);
    if (!res.ok) {
      throw apiError(res.status, data ?? {}, `Docker 候補の取得に失敗しました (${res.status})`, `Failed to load Docker candidates (${res.status})`);
    }
    dockerCandidates.value = Array.isArray(data) ? data : [];
  } catch (err: any) {
    dockerCandidateError.value = errorText(err, 'Docker 候補の取得に失敗しました', 'Failed to load Docker candidates');
  } finally {
    loadingDockerCandidates.value = false;
  }
}

async function handleSave() {
  if (!canSave.value) return;
  busy.value = true;
  errorMessage.value = '';
  successMessage.value = '';
  try {
    const payload = buildPayload();
    const res = await fetch('/api/v1/config', {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
      body: JSON.stringify({ config: payload }),
    });
    const data = await res.json();
    if (!res.ok) throw apiError(res.status, data, '下書き設定の保存に失敗しました', 'Failed to save the draft settings');
    hasDraft.value = true;
    dirty.value = false;
    successMessage.value = tr('下書き設定を保存しました。内容を確認して「設定を適用」を実行してください。');
  } catch (err: any) {
    errorMessage.value = errorText(err, '下書き設定の保存に失敗しました', 'Failed to save the draft settings');
  } finally {
    busy.value = false;
  }
}

async function handleApply() {
  if (!canApply.value) return;
  busy.value = true;
  errorMessage.value = '';
  successMessage.value = '';
  changedKeys.value = [];
  restartScheduled.value = false;
  try {
    const res = await fetch('/api/v1/config/apply', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
    });
    const data = await res.json();
    if (!res.ok) throw apiError(res.status, data, '設定の適用に失敗しました', 'Failed to apply settings');
    changedKeys.value = data.changed_keys ?? [];
    restartScheduled.value = !!data.restart_scheduled;
    hasDraft.value = false;
    dirty.value = false;
    restartRequired.value = !!data.restart_required;
    successMessage.value = !data.restart_required
      ? tr('設定を適用しました。')
      : restartScheduled.value
        ? tr('設定ファイルを更新し、mop サービスの再起動を予約しました。')
        : tr('設定ファイルを更新しました。サービスを手動で再起動すると反映されます。');
  } catch (err: any) {
    errorMessage.value = errorText(err, '設定の適用に失敗しました', 'Failed to apply settings');
  } finally {
    busy.value = false;
  }
}

onMounted(() => {
  void loadConfig();
  void loadSystemdCandidates();
  void loadDockerCandidates();
});
</script>

<template>
  <AppShell>
    <div class="page host-settings-page" id="host-settings-page">
      <PageHeader
        :title="tr('サーバー設定')"
        :description="tr('mop デーモンの設定ファイルを編集し、適用時に再起動します')"
      />

      <div v-if="configPath" class="config-location">
        <span class="label">{{ tr('設定ファイル') }}</span>
        <code>{{ configPath }}</code>
        <span v-if="!configExists" class="badge badge-warning">{{ tr('ファイルなし') }}</span>
        <span v-else-if="restartRequired" class="badge badge-warning">{{ tr('再起動待ち') }}</span>
      </div>

      <div v-if="!configExists && !loading" class="alert alert-warning">
        <AppIcon name="warning" :size="17" />
        <span>{{ tr('設定ファイルが存在しないため、この画面から適用できません。適用時に既存の config.toml が必要です。') }}</span>
      </div>

      <div v-if="errorMessage" class="banner banner-error" role="alert">
        <AppIcon name="warning" :size="17" />
        <span>{{ errorMessage }}</span>
      </div>

      <div v-if="successMessage" class="banner banner-success" role="status">
        <AppIcon name="check" :size="17" />
        <span>
          {{ successMessage }}
          <template v-if="restartScheduled"> {{ tr('再起動後にこの画面を再読み込みしてください。') }}</template>
        </span>
      </div>

      <div v-if="changedKeys.length > 0" class="changed-keys">
        <span class="label">{{ tr('変更された項目') }}</span>
        <code v-for="key in changedKeys" :key="key">{{ key }}</code>
      </div>

      <div v-if="loading" class="state-box">
        <div class="spinner"></div>
        <p>{{ tr('設定を読み込み中...') }}</p>
      </div>

      <form v-else class="settings-form" @input="markDirty" @change="markDirty" @submit.prevent="handleSave">
        <section class="settings-section">
          <h2>{{ tr('サーバー') }}</h2>
          <div class="field-grid">
            <div class="form-group">
              <label class="form-label" for="cfg-server-bind">{{ tr('バインドアドレス') }}</label>
              <input id="cfg-server-bind" v-model="form.server.bind" class="form-input mono" type="text" placeholder="127.0.0.1:8787" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-public-url">{{ tr('公開 URL') }}</label>
              <input id="cfg-public-url" v-model="form.server.public_url" class="form-input mono" type="text" placeholder="https://mop.example.com" />
              <span class="form-help">{{ tr('オリジンのみ (パス・クエリなし)。空欄で未設定。') }}</span>
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-db-path">{{ tr('データベースパス') }}</label>
              <input id="cfg-db-path" v-model="form.database.path" class="form-input mono" type="text" />
            </div>
          </div>
        </section>

        <section class="settings-section">
          <h2>{{ tr('認証') }}</h2>
          <div class="field-grid">
            <div class="form-group">
              <label class="form-label" for="cfg-registration">{{ tr('登録モード') }}</label>
              <select id="cfg-registration" v-model="form.auth.registration" class="input">
                <option value="first_user">{{ tr('最初のユーザーのみ') }}</option>
                <option value="open">{{ tr('誰でも登録可能') }}</option>
                <option value="closed">{{ tr('登録不可') }}</option>
              </select>
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-min-password">{{ tr('最小パスワード長') }}</label>
              <input id="cfg-min-password" v-model.number="form.auth.min_password_len" class="form-input mono" type="number" min="8" max="1024" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-session-hours">{{ tr('セッション有効時間 (時間)') }}</label>
              <input id="cfg-session-hours" v-model.number="form.auth.session_hours" class="form-input mono" type="number" min="1" max="8760" />
            </div>
          </div>
        </section>

        <section class="settings-section">
          <h2>{{ tr('リソース') }}</h2>
          <label class="checkbox-row">
            <input v-model="form.resources.fake" type="checkbox" />
            <span>{{ tr('モックバックエンドを使用する (テスト専用)') }}</span>
          </label>

          <div class="subsection">
            <div class="subsection-head">
              <h3>{{ tr('Systemd ユニット') }}</h3>
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                id="btn-load-systemd-candidates"
                :disabled="loadingSystemdCandidates"
                @click="loadSystemdCandidates"
              >
                <AppIcon name="search" :size="14" />
                {{ loadingSystemdCandidates ? tr('読み込み中...') : systemdCandidatesLoaded ? tr('再読み込み') : tr('候補を確認') }}
              </button>
            </div>

            <div class="selected-list-wrap">
              <div class="selected-list-head">
                <span class="form-label">{{ tr('管理対象ユニット') }}</span>
                <span class="candidate-count">{{ form.resources.systemd.units.length }} {{ tr('件') }}</span>
              </div>
              <div v-if="form.resources.systemd.units.length === 0" class="candidate-note" id="systemd-selected-empty">
                {{ tr('管理対象のユニットはありません。候補から追加してください。') }}
              </div>
              <ul v-else class="candidate-list selected-list" id="systemd-selected-list">
                <li v-for="name in form.resources.systemd.units" :key="name" class="candidate-row">
                  <span class="candidate-name">{{ name }}</span>
                  <button
                    type="button"
                    class="btn btn-secondary btn-xs"
                    :id="`btn-remove-systemd-${name}`"
                    @click="removeSystemdCandidate(name)"
                  >
                    {{ tr('解除') }}
                  </button>
                </li>
              </ul>
            </div>

            <div v-if="systemdCandidatesLoaded" class="candidate-panel" id="systemd-candidates-panel">
              <div v-if="systemdCandidateError" class="candidate-error" role="alert">
                <AppIcon name="warning" :size="15" />
                <span>{{ systemdCandidateError }}</span>
              </div>
              <div v-else-if="loadingSystemdCandidates" class="candidate-note">{{ tr('読み込み中...') }}</div>
              <template v-else>
                <div class="candidate-toolbar">
                  <input
                    v-model="systemdCandidateQuery"
                    type="search"
                    class="form-input candidate-search"
                    :placeholder="tr('ユニット名・説明で絞り込み')"
                    :aria-label="tr('Systemd 候補を絞り込み')"
                    @input.stop
                    @keydown.enter.prevent
                  />
                  <span class="candidate-count">{{ filteredSystemdCandidates.length }} {{ tr('件') }}</span>
                </div>
                <div v-if="filteredSystemdCandidates.length === 0" class="candidate-note">{{ tr('該当する候補がありません。') }}</div>
                <ul v-else class="candidate-list">
                  <li v-for="candidate in filteredSystemdCandidates" :key="candidate.name" class="candidate-row">
                    <div class="candidate-main">
                      <span class="candidate-name">{{ candidate.name }}</span>
                      <span class="candidate-meta">
                        <span class="candidate-state" :class="{ active: candidate.active_state === 'active' }">
                          {{ candidate.active_state }}/{{ candidate.sub_state }}
                        </span>
                        <span v-if="candidate.description" class="candidate-desc">{{ candidate.description }}</span>
                      </span>
                    </div>
                    <button
                      type="button"
                      class="btn btn-secondary btn-xs"
                      :disabled="isSystemdInDraft(candidate.name)"
                      @click="addSystemdCandidate(candidate.name)"
                    >
                      {{ isSystemdInDraft(candidate.name) ? tr('追加済み') : tr('追加') }}
                    </button>
                  </li>
                </ul>
                <p class="candidate-note">
                  {{ tr('候補はメタデータ表示のみです。「追加」は下書きの許可リストに加えるだけで、下書き保存と設定適用までは管理対象になりません。') }}
                </p>
              </template>
            </div>

            <div class="form-group">
              <span class="form-label">{{ tr('許可する操作') }}</span>
              <div class="checkbox-group">
                <label v-for="a in actions" :key="`sys-${a}`" class="checkbox-row">
                  <input
                    type="checkbox"
                    :checked="form.resources.systemd.allow_actions.includes(a)"
                    @change="toggleAction(form.resources.systemd.allow_actions, a, ($event.target as HTMLInputElement).checked)"
                  />
                  <span>{{ a }}</span>
                </label>
              </div>
            </div>

            <div class="polkit-callout" id="polkit-command-panel">
              <p class="form-help">
                {{ tr('追加したユニットの状態・ログは設定適用と mop の再起動後に表示されます。start/stop/restart を有効にするには、管理者が') }}
              </p>
              <div class="command-row">
                <code id="polkit-command-text">{{ polkitCommand }}</code>
                <button type="button" class="btn btn-secondary btn-xs" id="btn-copy-polkit-command" @click="copyPolkitCommand">
                  {{ polkitCopied ? tr('コピーしました') : tr('コピー') }}
                </button>
              </div>
              <p class="form-help">{{ tr('上記のコマンドを実行して polkit を再読み込みしてください。') }}</p>
            </div>
          </div>

          <div class="subsection">
            <div class="subsection-head">
              <h3>{{ tr('Docker コンテナ') }}</h3>
              <button
                type="button"
                class="btn btn-secondary btn-sm"
                id="btn-load-docker-candidates"
                :disabled="loadingDockerCandidates"
                @click="loadDockerCandidates"
              >
                <AppIcon name="search" :size="14" />
                {{ loadingDockerCandidates ? tr('読み込み中...') : dockerCandidatesLoaded ? tr('再読み込み') : tr('候補を確認') }}
              </button>
            </div>

            <div class="selected-list-wrap">
              <div class="selected-list-head">
                <span class="form-label">{{ tr('管理対象コンテナ') }}</span>
                <span class="candidate-count">{{ form.resources.docker.containers.length }} {{ tr('件') }}</span>
              </div>
              <div v-if="form.resources.docker.containers.length === 0" class="candidate-note" id="docker-selected-empty">
                {{ tr('管理対象のコンテナはありません。候補から追加してください。') }}
              </div>
              <ul v-else class="candidate-list selected-list" id="docker-selected-list">
                <li v-for="name in form.resources.docker.containers" :key="name" class="candidate-row">
                  <span class="candidate-name">{{ name }}</span>
                  <button
                    type="button"
                    class="btn btn-secondary btn-xs"
                    :id="`btn-remove-docker-${name}`"
                    @click="removeDockerCandidate(name)"
                  >
                    {{ tr('解除') }}
                  </button>
                </li>
              </ul>
            </div>

            <div v-if="dockerCandidatesLoaded" class="candidate-panel" id="docker-candidates-panel">
              <div v-if="dockerCandidateError" class="candidate-error" role="alert">
                <AppIcon name="warning" :size="15" />
                <span>{{ dockerCandidateError }}</span>
              </div>
              <div v-else-if="loadingDockerCandidates" class="candidate-note">{{ tr('読み込み中...') }}</div>
              <template v-else>
                <div class="candidate-toolbar">
                  <input
                    v-model="dockerCandidateQuery"
                    type="search"
                    class="form-input candidate-search"
                    :placeholder="tr('コンテナ名・イメージで絞り込み')"
                    :aria-label="tr('Docker 候補を絞り込み')"
                    @input.stop
                    @keydown.enter.prevent
                  />
                  <span class="candidate-count">{{ filteredDockerCandidates.length }} {{ tr('件') }}</span>
                </div>
                <div v-if="filteredDockerCandidates.length === 0" class="candidate-note">{{ tr('該当する候補がありません。') }}</div>
                <ul v-else class="candidate-list">
                  <li v-for="candidate in filteredDockerCandidates" :key="candidate.name" class="candidate-row">
                    <div class="candidate-main">
                      <span class="candidate-name">{{ candidate.name }}</span>
                      <span class="candidate-meta">
                        <span class="candidate-state" :class="{ active: candidate.state === 'running' }">
                          {{ candidate.state }}
                        </span>
                        <span class="candidate-desc">{{ candidate.image }}</span>
                        <span v-if="candidate.status" class="candidate-status">{{ candidate.status }}</span>
                      </span>
                    </div>
                    <button
                      type="button"
                      class="btn btn-secondary btn-xs"
                      :disabled="isDockerInDraft(candidate.name)"
                      @click="addDockerCandidate(candidate.name)"
                    >
                      {{ isDockerInDraft(candidate.name) ? tr('追加済み') : tr('追加') }}
                    </button>
                  </li>
                </ul>
                <p class="candidate-note">
                  {{ tr('候補はメタデータ表示のみです。「追加」は下書きの許可リストに加えるだけで、下書き保存と設定適用までは管理対象になりません。') }}
                </p>
              </template>
            </div>

            <div class="form-group">
              <label class="form-label" for="cfg-label-selector">{{ tr('管理ラベルセレクタ') }}</label>
              <input id="cfg-label-selector" v-model="form.resources.docker.label_selector" class="form-input mono" type="text" />
            </div>

            <div class="form-group">
              <span class="form-label">{{ tr('許可する操作') }}</span>
              <div class="checkbox-group">
                <label v-for="a in actions" :key="`docker-${a}`" class="checkbox-row">
                  <input
                    type="checkbox"
                    :checked="form.resources.docker.allow_actions.includes(a)"
                    @change="toggleAction(form.resources.docker.allow_actions, a, ($event.target as HTMLInputElement).checked)"
                  />
                  <span>{{ a }}</span>
                </label>
              </div>
            </div>
            <p class="form-help">
              {{ tr('Docker 候補の取得と操作には、mop サービスから Docker ソケットへ接続できる権限が必要です。追加したコンテナは設定適用と mop の再起動後に管理対象になります。') }}
            </p>
          </div>
        </section>

        <section class="settings-section">
          <h2>{{ tr('制限') }}</h2>
          <div class="field-grid three">
            <div class="form-group">
              <label class="form-label" for="cfg-log-history">{{ tr('履歴行数 / リソース') }}</label>
              <input id="cfg-log-history" v-model.number="form.limits.logs.history_lines_per_resource" class="form-input mono" type="number" min="1" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-log-ring">{{ tr('リングバッファ行数') }}</label>
              <input id="cfg-log-ring" v-model.number="form.limits.logs.ring_buffer_lines_per_resource" class="form-input mono" type="number" min="1" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-log-line-bytes">{{ tr('最大行バイト数') }}</label>
              <input id="cfg-log-line-bytes" v-model.number="form.limits.logs.max_line_bytes" class="form-input mono" type="number" min="64" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-streams-user">{{ tr('同時ストリーム数 / ユーザー') }}</label>
              <input id="cfg-streams-user" v-model.number="form.limits.logs.max_streams_per_user" class="form-input mono" type="number" min="1" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-streams-instance">{{ tr('同時ストリーム数 / インスタンス') }}</label>
              <input id="cfg-streams-instance" v-model.number="form.limits.logs.max_streams_per_instance" class="form-input mono" type="number" min="1" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-action-rate">{{ tr('操作レート上限 / 分') }}</label>
              <input id="cfg-action-rate" v-model.number="form.limits.actions.rate_limit_per_user_per_minute" class="form-input mono" type="number" min="1" max="10000" />
            </div>
          </div>
        </section>

        <section class="settings-section">
          <h2>{{ tr('プラグイン') }}</h2>
          <div class="field-grid three">
            <div class="form-group">
              <label class="form-label" for="cfg-plugins-dir">{{ tr('プラグインディレクトリ') }}</label>
              <input id="cfg-plugins-dir" v-model="form.plugins.dir" class="form-input mono" type="text" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-plugins-run">{{ tr('実行ディレクトリ') }}</label>
              <input id="cfg-plugins-run" v-model="form.plugins.run_dir" class="form-input mono" type="text" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-crash-limit">{{ tr('クラッシュ上限') }}</label>
              <input id="cfg-crash-limit" v-model.number="form.plugins.crash_limit" class="form-input mono" type="number" min="1" max="1000" />
            </div>
            <div class="form-group">
              <label class="form-label" for="cfg-crash-window">{{ tr('クラッシュ観測時間 (秒)') }}</label>
              <input id="cfg-crash-window" v-model.number="form.plugins.crash_window_secs" class="form-input mono" type="number" min="1" max="86400" />
            </div>
          </div>
          <label class="checkbox-row">
            <input v-model="form.plugins.use_systemd_transient" type="checkbox" />
            <span>{{ tr('systemd transient unit でプラグインを起動する') }}</span>
          </label>
        </section>

        <section class="settings-section">
          <h2>{{ tr('バックアップ') }}</h2>
          <div class="form-group">
            <label class="form-label" for="cfg-backup-dir">{{ tr('バックアップ保存先') }}</label>
            <input id="cfg-backup-dir" v-model="form.backup.dir" class="form-input mono" type="text" />
          </div>
        </section>

        <section class="settings-section">
          <h2>{{ tr('通知') }}</h2>
          <label class="checkbox-row">
            <input type="checkbox" :checked="webhookEnabled" @change="setWebhookEnabled(($event.target as HTMLInputElement).checked)" />
            <span>{{ tr('ジョブ完了を Webhook に通知する') }}</span>
          </label>
          <template v-if="webhookEnabled && form.notifications.webhook">
            <div class="field-grid">
              <div class="form-group">
                <label class="form-label" for="cfg-webhook-endpoint">{{ tr('通知先エンドポイント') }}</label>
                <input id="cfg-webhook-endpoint" v-model="form.notifications.webhook.endpoint" class="form-input mono" type="text" placeholder="https://ntfy.example.com" />
              </div>
              <div class="form-group">
                <label class="form-label" for="cfg-webhook-topic">{{ tr('トピック') }}</label>
                <input id="cfg-webhook-topic" v-model="form.notifications.webhook.topic" class="form-input mono" type="text" placeholder="mop" />
              </div>
              <div class="form-group">
                <label class="form-label" for="cfg-webhook-env">{{ tr('Bearer 環境変数名') }}</label>
                <input id="cfg-webhook-env" v-model="form.notifications.webhook.bearer_env" class="form-input mono" type="text" placeholder="MOP_WEBHOOK_TOKEN" />
                <span class="form-help">{{ tr('トークンそのものは保存しません。') }}</span>
              </div>
              <div class="form-group">
                <label class="form-label" for="cfg-webhook-file">{{ tr('Bearer トークンファイル') }}</label>
                <input id="cfg-webhook-file" v-model="form.notifications.webhook.bearer_file" class="form-input mono" type="text" placeholder="/etc/mop/webhook-token" />
              </div>
            </div>
            <p class="form-help">{{ tr('bearer_env と bearer_file はどちらか一方だけを設定してください。') }}</p>
          </template>
        </section>

        <div class="settings-footer">
          <button type="button" class="btn btn-secondary" :disabled="!canSave" id="btn-save-host-config" @click="handleSave">
            {{ tr('下書き保存') }}
          </button>
          <button type="button" class="btn btn-primary" :disabled="!canApply" id="btn-apply-host-config" @click="handleApply">
            {{ tr('設定を適用') }}
          </button>
        </div>
        <p class="footer-note">
          {{ tr('「設定を適用」は設定ファイルを書き換え、systemd 管理下では mop サービスを再起動します。適用前に下書き保存が必要です。') }}
        </p>
      </form>
    </div>
  </AppShell>
</template>

<style scoped>
.host-settings-page {
  max-width: 1040px;
}

.config-location,
.changed-keys {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  font-size: 12px;
  color: var(--mop-text-muted);
}

.label {
  font-weight: 600;
  color: var(--mop-text-muted);
}

.config-location code,
.changed-keys code {
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-sm);
  padding: 2px 6px;
  font-family: var(--font-mono);
  font-size: 11px;
  overflow-wrap: anywhere;
}

.state-box {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
  padding: 48px 16px;
  color: var(--mop-text-muted);
  font-size: 13px;
}

.spinner {
  width: 24px;
  height: 24px;
  border: 2px solid var(--mop-border);
  border-top-color: var(--mop-accent);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
}

@keyframes spin {
  to { transform: rotate(360deg); }
}

.settings-form {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.settings-section {
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  padding: 18px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.settings-section h2 {
  font-size: 14px;
  font-weight: 650;
  margin: 0;
  padding-bottom: 10px;
  border-bottom: 1px solid var(--mop-border);
}

.subsection {
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding-top: 6px;
}

.subsection h3 {
  font-size: 12.5px;
  font-weight: 650;
  color: var(--mop-text-muted);
  margin: 0;
}

.subsection-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  flex-wrap: wrap;
}

.candidate-panel {
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  background: var(--mop-bg);
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.candidate-toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
}

.candidate-search {
  flex: 1;
  min-width: 0;
  height: 32px;
  font-size: 12px;
}

.candidate-count {
  color: var(--mop-text-muted);
  font-size: 11.5px;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.candidate-list {
  list-style: none;
  margin: 0;
  padding: 0;
  max-height: 260px;
  overflow-y: auto;
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-sm);
  background: var(--mop-surface);
}

.candidate-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 8px 10px;
  border-bottom: 1px solid var(--mop-border);
}

.candidate-row:last-child {
  border-bottom: none;
}

.candidate-main {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.candidate-name {
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 600;
  overflow-wrap: anywhere;
}

.candidate-meta {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 6px 10px;
  font-size: 11px;
  color: var(--mop-text-muted);
  min-width: 0;
}

.candidate-state {
  font-family: var(--font-mono);
  color: var(--mop-text-muted);
  white-space: nowrap;
}

.candidate-state.active {
  color: var(--mop-success);
}

.candidate-desc,
.candidate-status {
  overflow-wrap: anywhere;
}

.candidate-status {
  color: var(--mop-text-dim);
}

.candidate-note {
  margin: 0;
  font-size: 11.5px;
  color: var(--mop-text-muted);
  line-height: 1.55;
}

.candidate-error {
  display: flex;
  align-items: flex-start;
  gap: 7px;
  font-size: 12px;
  color: var(--mop-danger);
  overflow-wrap: anywhere;
}

.form-help code {
  font-family: var(--font-mono);
  font-size: 11px;
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-sm);
  padding: 1px 4px;
  overflow-wrap: anywhere;
}

.field-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
}

.field-grid.three {
  grid-template-columns: repeat(3, minmax(0, 1fr));
}

.form-group {
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.checkbox-group {
  display: flex;
  gap: 16px;
  flex-wrap: wrap;
}

.checkbox-row {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12.5px;
  color: var(--mop-text);
  cursor: pointer;
}

.checkbox-row input {
  width: 15px;
  height: 15px;
  accent-color: var(--mop-accent);
}

.mono {
  font-family: var(--font-mono);
  font-size: 12px;
}

textarea.form-input {
  resize: vertical;
  min-height: 78px;
}

.settings-footer {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
  padding-top: 4px;
}

.footer-note {
  margin: 0;
  text-align: right;
  font-size: 11.5px;
  color: var(--mop-text-dim);
}

@media (max-width: 760px) {
  .field-grid,
  .field-grid.three {
    grid-template-columns: 1fr;
  }

  .settings-footer {
    flex-direction: column-reverse;
  }

  .settings-footer .btn {
    width: 100%;
  }

  .footer-note {
    text-align: left;
  }
}
</style>

<style scoped>
.selected-list-wrap {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.selected-list-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.selected-list {
  max-height: 180px;
}

.polkit-callout {
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  background: var(--mop-surface-inset, var(--mop-bg));
  padding: 10px 12px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.polkit-callout .form-help {
  margin: 0;
}

.command-row {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.command-row code {
  flex: 1;
  min-width: 220px;
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-sm);
  padding: 5px 8px;
  font-family: var(--font-mono);
  font-size: 11px;
  overflow-wrap: anywhere;
}
</style>
