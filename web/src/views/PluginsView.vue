<script setup lang="ts">
import { tr } from '../i18n';
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { useAuthStore } from '../stores/auth';
import {
  usePluginStore,
  PluginItem,
  PluginRuntimeStatus,
  parsePluginManifest,
  pluginPrimaryRoute,
  localizedPluginName,
  localizedPluginDescription,
} from '../stores/plugins';
import PluginCapabilityModal from '../components/PluginCapabilityModal.vue';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';

const authStore = useAuthStore();
const pluginStore = usePluginStore();
const isAdmin = computed(() => authStore.user?.role === 'admin');

const selectedPluginForEnable = ref<PluginItem | null>(null);
const showCapabilityModal = ref(false);
const enableLoading = ref(false);
const actionBanner = ref<{ type: 'success' | 'error'; text: string } | null>(null);
let pollTimer: number | undefined;

onMounted(() => {
  pluginStore.fetchPlugins();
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
  const manifest = parsePluginManifest(plugin);
  return !!(manifest?.ui && manifest.ui.entry && manifest.ui.element);
}

function uiRoute(plugin: PluginItem): string | null {
  return pluginPrimaryRoute(plugin);
}

function pluginIcon(plugin: PluginItem): string {
  return parsePluginManifest(plugin)?.ui?.nav?.icon ?? 'plugins';
}

function pluginDescription(plugin: PluginItem): string {
  return localizedPluginDescription(plugin);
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
    actionBanner.value = { type: 'success', text: tr('プラグイン {0} を有効化しました', { 0: (pluginId) }) };
  } catch (err: any) {
    actionBanner.value = { type: 'error', text: err.message || tr('プラグインの有効化に失敗しました') };
  } finally {
    enableLoading.value = false;
  }
}

async function handleDisable(plugin: PluginItem) {
  actionBanner.value = null;
  try {
    await pluginStore.disablePlugin(plugin.id);
    actionBanner.value = { type: 'success', text: tr('プラグイン {0} を無効化しました', { 0: (plugin.id) }) };
  } catch (err: any) {
    actionBanner.value = { type: 'error', text: err.message || tr('プラグインの無効化に失敗しました') };
  }
}

function getStatusBadgeClass(state: string) {
  switch (state) {
    case 'running': return 'badge-success';
    case 'enabled': return 'badge-primary';
    case 'degraded': return 'badge-warning';
    case 'disabled': return 'badge-muted';
    default: return 'badge-neutral';
  }
}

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
  if (dirs > 0) return tr('監視中: {0} ディレクトリ', { 0: (dirs) });
  return status.watching === true ? tr('監視中 (ディレクトリ未登録)') : tr('監視停止中');
}

function showRuntimeWatching(status: PluginRuntimeStatus): boolean {
  return typeof status.watching === 'boolean' || runtimeDirs(status) > 0;
}

function utcText(ts?: string | null): string {
  return typeof ts === 'string' && ts ? ts : '';
}
</script>

<template>
  <AppShell>
    <div class="page plugins-page">
      <PageHeader
        :title="tr('プラグイン')"
        :description="tr('インストール済みプラグインの状態、権限、設定')"
      >
        <template #actions>
          <router-link to="/" class="btn btn-secondary btn-sm" id="btn-back-dashboard">{{ tr('概要に戻る') }}</router-link>
          <button
            class="btn btn-secondary btn-sm"
            :disabled="pluginStore.loading"
            id="btn-refresh-plugins"
            @click="pluginStore.refreshPlugins"
          >
            <AppIcon name="refresh" :size="14" />
            {{ tr('再スキャン') }}
          </button>
        </template>
      </PageHeader>

      <div v-if="actionBanner" class="alert" :class="`alert-${actionBanner.type}`" role="status">
        <AppIcon :name="actionBanner.type === 'success' ? 'check' : 'warning'" :size="17" />
        <span>{{ actionBanner.text }}</span>
      </div>

      <div v-if="pluginStore.error" class="alert alert-error" role="alert">
        <AppIcon name="warning" :size="17" />
        <span>{{ pluginStore.error }}</span>
      </div>

      <div v-if="pluginStore.loading && !pluginStore.plugins.length" class="state-box">
        <div class="spinner"></div>
        <p>{{ tr('プラグインを読み込み中...') }}</p>
      </div>

      <div v-else-if="!pluginStore.plugins.length" class="state-box">
        <AppIcon name="plugins" :size="24" />
        <p>{{ tr('インストールされたプラグインはありません') }}</p>
      </div>

      <div v-else class="plugin-list" id="plugins-list">
        <article
          v-for="plugin in pluginStore.plugins"
          :key="plugin.id"
          class="plugin-card"
          :class="{ 'plugin-enabled': plugin.enabled }"
          :id="`plugin-card-${plugin.id.replaceAll('.', '-')}`"
        >
          <div class="plugin-main">
            <span class="plugin-icon"><AppIcon :name="pluginIcon(plugin)" :size="18" /></span>
            <div class="plugin-ident">
              <div class="plugin-title-line">
                <h3 class="plugin-name">{{ localizedPluginName(plugin) }}</h3>
                <span class="version-tag">v{{ plugin.version }}</span>
                <span class="badge" :class="getStatusBadgeClass(plugin.state)">
                  {{ plugin.state.toUpperCase() }}
                </span>
              </div>
              <div class="plugin-id">{{ plugin.id }}</div>
              <p v-if="pluginDescription(plugin)" class="plugin-desc">{{ pluginDescription(plugin) }}</p>

              <details v-if="plugin.permissions?.length" class="plugin-details">
                <summary>{{ tr('付与権限 (') }}{{  plugin.permissions.length  }})</summary>
                <div class="perms-tags">
                  <span
                    v-for="perm in plugin.permissions"
                    :key="`${perm.capability}:${perm.value_json}`"
                    class="perm-tag"
                  >
                    {{ perm.capability }}: {{ perm.value_json }}
                  </span>
                </div>
              </details>

              <div v-if="runtimeSectionVisible(plugin)" class="runtime-status" data-test="runtime-status">
                <div class="runtime-title">{{ tr('稼働状況') }}</div>
                <template v-if="plugin.runtime_status">
                  <div v-if="runtimeHasData(plugin.runtime_status)" class="runtime-line-group">
                    <div v-if="showRuntimeWatching(plugin.runtime_status)" data-test="runtime-watching">
                      {{ statusWatchingText(plugin.runtime_status) }}
                    </div>
                    <div v-if="utcText(plugin.runtime_status.last_event_at)" data-test="runtime-last-event">
                      {{ tr('直近イベント (UTC):') }} {{  utcText(plugin.runtime_status.last_event_at)  }}
                    </div>
                    <div
                      v-if="typeof plugin.runtime_status.files_processed === 'number'"
                      data-test="runtime-processed"
                    >
                      {{ tr('処理済みファイル:') }} {{  plugin.runtime_status.files_processed  }}
                    </div>
                    <div v-if="utcText(plugin.runtime_status.started_at)" data-test="runtime-started">
                      {{ tr('計測開始 (UTC):') }} {{  utcText(plugin.runtime_status.started_at)  }}
                    </div>
                    <div
                      v-if="plugin.runtime_status.error && !unsupportedRpcError(plugin.runtime_status.error)"
                      class="runtime-line runtime-error"
                      data-test="runtime-error"
                    >
                      {{ plugin.runtime_status.error }}
                    </div>
                  </div>
                  <div v-else class="runtime-line runtime-muted" data-test="runtime-unavailable">
                    {{ tr('このプラグインは稼働状況の詳細を提供していません。') }}
                  </div>
                </template>
                <div
                  v-else-if="plugin.runtime_status_error"
                  class="runtime-line runtime-warning"
                  data-test="runtime-status-error"
                >
                  {{ plugin.runtime_status_error }}
                </div>
              </div>
            </div>

            <div class="plugin-actions">
              <router-link
                v-if="hasUi(plugin) && uiRoute(plugin) && (plugin.state === 'running' || plugin.state === 'enabled')"
                :to="uiRoute(plugin) || '/'"
                class="btn btn-primary btn-sm"
                :id="`btn-open-ui-${plugin.id.replaceAll('.', '-')}`"
              >
                {{ tr('開く') }}
                <AppIcon name="chevron-right" :size="14" />
              </router-link>

              <router-link
                v-if="isAdmin"
                :to="`/plugins/${encodeURIComponent(plugin.id)}`"
                class="btn btn-secondary btn-sm"
                :id="`btn-settings-${plugin.id.replaceAll('.', '-')}`"
              >
                {{ tr('設定') }}
              </router-link>

              <button
                v-if="isAdmin && !plugin.enabled"
                class="btn btn-secondary btn-sm"
                :id="`btn-enable-${plugin.id.replaceAll('.', '-')}`"
                @click="openEnableModal(plugin)"
              >
                {{ tr('有効化') }}
              </button>

              <button
                v-if="isAdmin && plugin.enabled"
                class="btn btn-ghost btn-sm btn-danger-text"
                :id="`btn-disable-${plugin.id.replaceAll('.', '-')}`"
                @click="handleDisable(plugin)"
              >
                {{ tr('無効化') }}
              </button>
            </div>
          </div>
        </article>
      </div>
    </div>

    <PluginCapabilityModal
      v-if="selectedPluginForEnable"
      :plugin="selectedPluginForEnable"
      :is-open="showCapabilityModal"
      :loading="enableLoading"
      @close="showCapabilityModal = false"
      @confirm="handleConfirmEnable"
    />
  </AppShell>
</template>

<style scoped>
.plugins-page {
  max-width: 1120px;
}

.state-box {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding: 56px 20px;
  text-align: center;
  color: var(--mop-text-muted);
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  font-size: 13px;
}

.spinner {
  width: 26px;
  height: 26px;
  border: 2px solid var(--mop-border);
  border-top-color: var(--mop-accent);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
}

@keyframes spin {
  to { transform: rotate(360deg); }
}

.plugin-list {
  display: flex;
  flex-direction: column;
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  overflow: hidden;
}

.plugin-card {
  border-bottom: 1px solid var(--mop-border);
}

.plugin-card:last-child {
  border-bottom: none;
}

.plugin-main {
  display: flex;
  align-items: flex-start;
  gap: 14px;
  padding: 16px;
}

.plugin-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 34px;
  height: 34px;
  flex: 0 0 auto;
  border-radius: var(--mop-radius);
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border);
  color: var(--mop-text-muted);
}

.plugin-enabled .plugin-icon {
  background: var(--mop-accent-soft);
  border-color: transparent;
  color: var(--mop-accent);
}

.plugin-ident {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.plugin-title-line {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.plugin-name {
  font-size: 14.5px;
  font-weight: 650;
  margin: 0;
}

.version-tag {
  font-size: 11px;
  color: var(--mop-text-dim);
  font-family: var(--font-mono);
}

.plugin-id {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--mop-text-dim);
}

.plugin-desc {
  margin: 2px 0 0;
  font-size: 12.5px;
  color: var(--mop-text-muted);
  line-height: 1.5;
}

.plugin-details {
  margin-top: 6px;
  font-size: 12px;
  color: var(--mop-text-muted);
}

.plugin-details summary {
  cursor: pointer;
  width: fit-content;
  font-size: 11.5px;
}

.perms-tags {
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
  margin-top: 6px;
}

.perm-tag {
  background: var(--mop-bg);
  border: 1px solid var(--mop-border);
  font-size: 10.5px;
  font-family: var(--font-mono);
  padding: 2px 6px;
  border-radius: var(--mop-radius-sm);
  color: var(--mop-text-muted);
}

.runtime-status {
  margin-top: 8px;
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 8px 10px;
  background: var(--mop-bg);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  font-size: 11.5px;
  color: var(--mop-text-muted);
}

.runtime-title {
  font-size: 10.5px;
  font-weight: 600;
  color: var(--mop-text-dim);
}

.runtime-line-group {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-family: var(--font-mono);
  font-size: 11px;
  overflow-wrap: anywhere;
}

.runtime-muted {
  color: var(--mop-text-dim);
}

.runtime-warning {
  color: var(--mop-warning);
  overflow-wrap: anywhere;
}

.runtime-error {
  color: var(--mop-danger);
}

.plugin-actions {
  display: flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
  justify-content: flex-end;
  flex: 0 0 auto;
}

@media (max-width: 760px) {
  .plugin-main {
    flex-wrap: wrap;
  }

  .plugin-actions {
    width: 100%;
    padding-left: 48px;
    justify-content: flex-start;
  }
}
</style>
