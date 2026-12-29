<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { useAuthStore } from '../stores/auth';
import { usePluginStore, PluginItem, PluginRuntimeStatus } from '../stores/plugins';
import PluginSettingsModal from '../components/PluginSettingsModal.vue';
import PluginCapabilityModal from '../components/PluginCapabilityModal.vue';

const authStore = useAuthStore();
const pluginStore = usePluginStore();

const isAdmin = computed(() => authStore.user?.role === 'admin');

const selectedPluginForSettings = ref<PluginItem | null>(null);
const showSettingsModal = ref(false);

const selectedPluginForEnable = ref<PluginItem | null>(null);
const showCapabilityModal = ref(false);
const enableLoading = ref(false);

const actionBanner = ref<{ type: 'success' | 'error'; text: string } | null>(null);

let pollTimer: number | undefined;

onMounted(() => {
  pluginStore.fetchPlugins();
  // Bounded polling of the read-only GET /plugins list so status cards stay
  // fresh without touching POST actions or the action rate limiter.
  pollTimer = window.setInterval(() => {
    if (!document.hidden && !pluginStore.loading) {
      void pluginStore.fetchPlugins();
    }
  }, 5000);
});

onBeforeUnmount(() => {
  if (pollTimer !== undefined) {
    window.clearInterval(pollTimer);
    pollTimer = undefined;
  }
});

function hasUi(plugin: PluginItem): boolean {
  if (!plugin.manifest_json) return false;
  try {
    const m = JSON.parse(plugin.manifest_json);
    return !!(m.ui && m.ui.entry && m.ui.element);
  } catch {
    return false;
  }
}

function openSettings(plugin: PluginItem) {
  selectedPluginForSettings.value = plugin;
  showSettingsModal.value = true;
}

function openEnableModal(plugin: PluginItem) {
  selectedPluginForEnable.value = plugin;
  showCapabilityModal.value = true;
}

async function handleConfirmEnable() {
  if (!selectedPluginForEnable.value) return;
  enableLoading.value = true;
  actionBanner.value = null;
  const pluginId = selectedPluginForEnable.value.id;

  try {
    await pluginStore.enablePlugin(pluginId);
    showCapabilityModal.value = false;
    actionBanner.value = {
      type: 'success',
      text: `プラグイン '${pluginId}' を有効化し、プロセスを起動しました`,
    };
  } catch (err: any) {
    actionBanner.value = {
      type: 'error',
      text: err.message || 'プラグインの有効化に失敗しました',
    };
  } finally {
    enableLoading.value = false;
  }
}

async function handleDisable(plugin: PluginItem) {
  actionBanner.value = null;
  try {
    await pluginStore.disablePlugin(plugin.id);
    actionBanner.value = {
      type: 'success',
      text: `プラグイン '${plugin.id}' を無効化し、プロセスを停止しました`,
    };
  } catch (err: any) {
    actionBanner.value = {
      type: 'error',
      text: err.message || 'プラグインの無効化に失敗しました',
    };
  }
}

function getStatusBadgeClass(state: string) {
  switch (state) {
    case 'running':
      return 'badge-success';
    case 'enabled':
      return 'badge-primary';
    case 'degraded':
      return 'badge-warning';
    case 'disabled':
      return 'badge-muted';
    default:
      return 'badge-neutral';
  }
}

// --- Runtime status card helpers (runtime_status from SDK `status` RPC) ---

function runtimeDirs(status?: PluginRuntimeStatus | null): number {
  if (!status) return 0;
  const v = status.watched_dirs;
  if (typeof v === 'number') return Math.max(0, Math.floor(v));
  return 0;
}

function unsupportedRpcError(message?: string | null): boolean {
  if (!message) return true;
  return /method not found|method_not_found|-32601|unsupported/i.test(message);
}

function runtimeSectionVisible(plugin: PluginItem): boolean {
  return !!(plugin.runtime_status || plugin.runtime_status_error);
}

function runtimeHasData(status: PluginRuntimeStatus): boolean {
  if (typeof status.watching === 'boolean') return true;
  if (runtimeDirs(status) > 0) return true;
  if (typeof status.last_event_at === 'string' && status.last_event_at) return true;
  if (typeof status.files_processed === 'number') return true;
  if (typeof status.started_at === 'string' && status.started_at) return true;
  if (status.error && !unsupportedRpcError(status.error)) return true;
  return false;
}

function statusWatchingText(status: PluginRuntimeStatus): string {
  const dirs = runtimeDirs(status);
  if (dirs > 0) {
    return `監視中: ${dirs} ディレクトリ`;
  }
  return status.watching === true ? '監視中 (ディレクトリ未登録)' : '監視停止中';
}

function showRuntimeWatching(status: PluginRuntimeStatus): boolean {
  return typeof status.watching === 'boolean' || runtimeDirs(status) > 0;
}

function utcText(ts?: string | null): string {
  return typeof ts === 'string' && ts ? ts : '';
}
</script>

<template>
  <div class="plugins-layout">
    <!-- Header -->
    <header class="app-header">
      <div class="header-left">
        <router-link to="/" class="btn btn-secondary btn-sm" id="btn-back-dashboard">
          ← ダッシュボード
        </router-link>
        <div class="brand-title">
          <span class="brand-icon">🧩</span>
          <h2>プラグイン管理</h2>
        </div>
      </div>

      <div class="header-right">
        <router-link
          to="/jobs"
          class="btn btn-secondary btn-sm"
          id="nav-jobs"
        >
          📋 ジョブ
        </router-link>
        <button
          class="btn btn-secondary btn-sm"
          :disabled="pluginStore.loading"
          @click="pluginStore.refreshPlugins"
          id="btn-refresh-plugins"
        >
          🔄 再スキャン
        </button>
      </div>
    </header>

    <!-- Main Content -->
    <main class="main-content">
      <div v-if="actionBanner" class="banner" :class="`banner-${actionBanner.type}`">
        {{ actionBanner.text }}
      </div>

      <div v-if="pluginStore.error" class="banner banner-error">
        {{ pluginStore.error }}
      </div>

      <div v-if="pluginStore.loading && !pluginStore.plugins.length" class="loading-state">
        <div class="spinner"></div>
        <p>プラグイン情報を読み込み中...</p>
      </div>

      <div v-else-if="!pluginStore.plugins.length" class="empty-state">
        <div class="empty-icon">📦</div>
        <h3>インストールされたプラグインはありません</h3>
        <p>プラグインディレクトリ (<code>/var/lib/mop/plugins</code>) に配置してください。</p>
      </div>

      <div v-else class="plugins-grid" id="plugins-list">
        <div
          v-for="plugin in pluginStore.plugins"
          :key="plugin.id"
          class="plugin-card"
          :class="{ 'plugin-enabled': plugin.enabled }"
          :id="`plugin-card-${plugin.id.replaceAll('.', '-')}`"
        >
          <div class="card-header">
            <div class="plugin-title-group">
              <span class="plugin-avatar">🧩</span>
              <div>
                <h3 class="plugin-name">{{ plugin.name }}</h3>
                <span class="plugin-id">{{ plugin.id }}</span>
              </div>
            </div>
            <div class="badge-group">
              <span class="badge" :class="getStatusBadgeClass(plugin.state)">
                {{ plugin.state.toUpperCase() }}
              </span>
              <span class="version-tag">v{{ plugin.version }}</span>
            </div>
          </div>

          <!-- Permissions summary -->
          <div class="card-body">
            <div v-if="plugin.permissions?.length" class="perms-summary">
              <span class="perms-label">付与権限:</span>
              <div class="perms-tags">
                <span
                  v-for="perm in plugin.permissions"
                  :key="`${perm.capability}:${perm.value_json}`"
                  class="perm-tag"
                >
                  {{ perm.capability }}: {{ perm.value_json }}
                </span>
              </div>
            </div>

            <!-- Runtime status card (optional; driven by runtime_status) -->
            <div
              v-if="runtimeSectionVisible(plugin)"
              class="runtime-status"
              data-test="runtime-status"
            >
              <div class="runtime-title">稼働状況</div>
              <template v-if="plugin.runtime_status">
                <div v-if="runtimeHasData(plugin.runtime_status)" class="runtime-line-group">
                  <div
                    v-if="showRuntimeWatching(plugin.runtime_status)"
                    class="runtime-line"
                    data-test="runtime-watching"
                  >
                    {{ statusWatchingText(plugin.runtime_status) }}
                  </div>
                  <div
                    v-if="utcText(plugin.runtime_status.last_event_at)"
                    class="runtime-line"
                    data-test="runtime-last-event"
                  >
                    直近イベント (UTC): {{ utcText(plugin.runtime_status.last_event_at) }}
                  </div>
                  <div
                    v-if="typeof plugin.runtime_status.files_processed === 'number'"
                    class="runtime-line"
                    data-test="runtime-processed"
                  >
                    処理済みファイル: {{ plugin.runtime_status.files_processed }}
                    <span class="runtime-sub">(プロセス起動後)</span>
                  </div>
                  <div
                    v-if="utcText(plugin.runtime_status.started_at)"
                    class="runtime-line"
                    data-test="runtime-started"
                  >
                    計測開始 (UTC): {{ utcText(plugin.runtime_status.started_at) }}
                  </div>
                  <div
                    v-if="
                      plugin.runtime_status.error &&
                      !unsupportedRpcError(plugin.runtime_status.error)
                    "
                    class="runtime-line runtime-error"
                    data-test="runtime-error"
                  >
                    ⚠ {{ plugin.runtime_status.error }}
                  </div>
                </div>
                <div v-else class="runtime-line runtime-muted" data-test="runtime-unavailable">
                  このプラグインは稼働状況の詳細を提供していません。
                </div>
              </template>
              <div
                v-else-if="plugin.runtime_status_error"
                class="runtime-line runtime-warning"
                data-test="runtime-status-error"
              >
                ⚠ 稼働状況を取得できませんでした: {{ plugin.runtime_status_error }}
              </div>
            </div>
          </div>

          <!-- Actions -->
          <div class="card-footer">
            <div class="footer-left">
              <router-link
                v-if="hasUi(plugin) && (plugin.state === 'running' || plugin.state === 'enabled')"
                :to="`/plugins/${plugin.id}`"
                class="btn btn-primary btn-sm"
                :id="`btn-open-ui-${plugin.id.replaceAll('.', '-')}`"
              >
                🖥️ UI を開く
              </router-link>
            </div>

            <div class="footer-right">
              <button
                v-if="isAdmin"
                class="btn btn-secondary btn-sm"
                @click="openSettings(plugin)"
                :id="`btn-settings-${plugin.id.replaceAll('.', '-')}`"
              >
                ⚙️ 設定
              </button>

              <button
                v-if="isAdmin && !plugin.enabled"
                class="btn btn-success btn-sm"
                @click="openEnableModal(plugin)"
                :id="`btn-enable-${plugin.id.replaceAll('.', '-')}`"
              >
                ▶ 有効化
              </button>

              <button
                v-if="isAdmin && plugin.enabled"
                class="btn btn-danger btn-sm"
                @click="handleDisable(plugin)"
                :id="`btn-disable-${plugin.id.replaceAll('.', '-')}`"
              >
                ⏹ 無効化
              </button>
            </div>
          </div>
        </div>
      </div>
    </main>

    <!-- Modals -->
    <PluginSettingsModal
      v-if="selectedPluginForSettings"
      :plugin="selectedPluginForSettings"
      :is-open="showSettingsModal"
      @close="showSettingsModal = false"
      @applied="pluginStore.fetchPlugins"
    />

    <PluginCapabilityModal
      v-if="selectedPluginForEnable"
      :plugin="selectedPluginForEnable"
      :is-open="showCapabilityModal"
      :loading="enableLoading"
      @close="showCapabilityModal = false"
      @confirm="handleConfirmEnable"
    />
  </div>
</template>

<style scoped>
.plugins-layout {
  min-height: 100vh;
  background-color: var(--bg-app);
  display: flex;
  flex-direction: column;
}

.app-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 1rem 2rem;
  background-color: var(--bg-card);
  border-bottom: 1px solid var(--border-subtle);
}

.header-left {
  display: flex;
  align-items: center;
  gap: 1.5rem;
}

.brand-title {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.brand-title h2 {
  font-size: 1.25rem;
  font-weight: 600;
  margin: 0;
}

.main-content {
  padding: 2rem;
  max-width: 1200px;
  margin: 0 auto;
  width: 100%;
  flex: 1;
}

.banner {
  padding: 0.75rem 1.25rem;
  border-radius: var(--radius-md);
  margin-bottom: 1.5rem;
  font-size: 0.875rem;
}

.banner-success {
  background-color: rgba(34, 197, 94, 0.15);
  border: 1px solid var(--success);
  color: var(--success);
}

.banner-error {
  background-color: rgba(239, 68, 68, 0.15);
  border: 1px solid var(--danger);
  color: var(--danger);
}

.loading-state,
.empty-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  padding: 4rem 2rem;
  text-align: center;
  color: var(--text-muted);
}

.empty-icon {
  font-size: 3rem;
  margin-bottom: 1rem;
}

.spinner {
  width: 36px;
  height: 36px;
  border: 3px solid var(--border-subtle);
  border-top-color: var(--primary);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
  margin-bottom: 1rem;
}

.plugins-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(360px, 1fr));
  gap: 1.5rem;
}

.plugin-card {
  background-color: var(--bg-card);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  display: flex;
  flex-direction: column;
  transition: transform 0.15s ease, border-color 0.15s ease;
}

.plugin-card:hover {
  border-color: rgba(255, 255, 255, 0.2);
}

.card-header {
  padding: 1.25rem;
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 1rem;
  border-bottom: 1px solid var(--border-subtle);
}

.plugin-title-group {
  display: flex;
  align-items: center;
  gap: 0.75rem;
}

.plugin-avatar {
  font-size: 1.75rem;
}

.plugin-name {
  font-size: 1rem;
  font-weight: 600;
  margin: 0;
}

.plugin-id {
  font-size: 0.75rem;
  font-family: monospace;
  color: var(--text-muted);
}

.badge-group {
  display: flex;
  flex-direction: column;
  align-items: flex-end;
  gap: 0.35rem;
}

.version-tag {
  font-size: 0.75rem;
  color: var(--text-muted);
}

.card-body {
  padding: 1rem 1.25rem;
  flex: 1;
}

.perms-summary {
  display: flex;
  flex-direction: column;
  gap: 0.4rem;
}

.perms-label {
  font-size: 0.75rem;
  font-weight: 600;
  color: var(--text-muted);
}

.perms-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 0.35rem;
}

.perm-tag {
  background-color: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  font-size: 0.7rem;
  font-family: monospace;
  padding: 0.15rem 0.4rem;
  border-radius: 4px;
  color: var(--text-muted);
}

.runtime-status {
  margin-top: 0.9rem;
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  background-color: rgba(34, 197, 94, 0.05);
  padding: 0.6rem 0.75rem;
  display: flex;
  flex-direction: column;
  gap: 0.3rem;
}

.runtime-title {
  font-size: 0.7rem;
  font-weight: 700;
  text-transform: uppercase;
  letter-spacing: 0.06em;
  color: var(--text-muted);
}

.runtime-line {
  font-size: 0.78rem;
  color: var(--text-base);
  font-family: monospace;
  word-break: break-all;
}

.runtime-sub {
  color: var(--text-muted);
  font-family: var(--font-sans, sans-serif);
  font-size: 0.7rem;
}

.runtime-muted {
  color: var(--text-muted);
}

.runtime-warning {
  color: var(--warning);
}

.runtime-error {
  color: var(--danger);
}

.card-footer {
  padding: 0.875rem 1.25rem;
  display: flex;
  align-items: center;
  justify-content: space-between;
  border-top: 1px solid var(--border-subtle);
  background-color: rgba(0, 0, 0, 0.05);
}

.footer-right {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.btn-success {
  background-color: #16a34a;
  color: white;
  border: none;
}

.btn-success:hover {
  background-color: #15803d;
}

.btn-danger {
  background-color: #dc2626;
  color: white;
  border: none;
}

.btn-danger:hover {
  background-color: #b91c1c;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
