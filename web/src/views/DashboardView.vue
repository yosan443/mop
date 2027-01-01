<script setup lang="ts">
import { t, tr } from '../i18n';
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { useAuthStore } from '../stores/auth';
import { useResourceStore, Resource } from '../stores/resources';
import ConfirmActionModal from '../components/ConfirmActionModal.vue';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';
import {
  usePluginStore,
  parsePluginManifest,
  pluginPrimaryRoute,
  localizedPluginName,
  localizedPluginDescription,
  localizedPluginNavTitle,
} from '../stores/plugins';

const authStore = useAuthStore();
const resourceStore = useResourceStore();
const pluginStore = usePluginStore();

const showConfirmModal = ref(false);
const selectedResource = ref<Resource | null>(null);
const selectedAction = ref<'start' | 'stop' | 'restart'>('restart');
const actionLoading = ref(false);
const actionBanner = ref<{ type: 'success' | 'error'; text: string } | null>(null);

const isFakeBackend = computed(() => authStore.meta?.is_fake_backend ?? true);
const isOperator = computed(() => {
  const role = authStore.user?.role;
  return role === 'admin' || role === 'operator';
});

const pluginShortcuts = computed(() => {
  return pluginStore.uiPlugins
    .map((plugin) => {
      const route = pluginPrimaryRoute(plugin);
      const manifest = parsePluginManifest(plugin);
      if (!route) return null;
      return {
        id: plugin.id,
        name: localizedPluginName(plugin),
        version: plugin.version,
        route,
        navTitle: localizedPluginNavTitle(plugin),
        icon: manifest?.ui?.nav?.icon ?? 'plugins',
        description: localizedPluginDescription(plugin),
      };
    })
    .filter((item): item is NonNullable<typeof item> => item !== null);
});

function isManagedResource(r: Resource): boolean {
  if (r.kind === 'systemd_unit') return true;
  if (r.labels_json) {
    try {
      const val = JSON.parse(r.labels_json);
      if (val['mop.managed'] === 'false' || val['is_managed'] === false) return false;
      if (val['mop.managed'] === 'true' || val['is_managed'] === true) return true;
      if (typeof val['managed_count'] === 'number') return val['managed_count'] > 0;
      if (typeof val['managed_containers_count'] === 'number') {
        return val['managed_containers_count'] > 0;
      }
    } catch {
      // Ignore malformed display metadata and stay conservative.
    }
  }
  return true;
}

function getDependsOn(r: Resource): string[] {
  if (!r.labels_json) return [];
  try {
    const val = JSON.parse(r.labels_json);
    if (Array.isArray(val.depends_on)) return val.depends_on;
  } catch {
    // Ignore malformed display metadata.
  }
  return [];
}

function getContainerCounts(r: Resource): { total: number; managed: number } | null {
  if (!r.labels_json) return null;
  try {
    const val = JSON.parse(r.labels_json);
    if (val.type === 'compose_project') {
      return {
        total: val.containers_count ?? 0,
        managed: val.managed_containers_count ?? 0,
      };
    }
  } catch {
    // Ignore malformed display metadata.
  }
  return null;
}

const composeProjects = computed(() =>
  resourceStore.resources.filter((r) => r.kind === 'compose_project')
);

const composeServicesByProject = computed(() => {
  const map: Record<string, Resource[]> = {};
  for (const r of resourceStore.resources) {
    if (r.kind === 'compose_service') {
      const proj = r.group_name || 'default';
      if (!map[proj]) map[proj] = [];
      map[proj].push(r);
    }
  }
  return map;
});

const standardGroupedResources = computed(() => {
  const groups: Record<string, Resource[]> = {};
  for (const r of resourceStore.resources) {
    if (r.kind === 'compose_project' || r.kind === 'compose_service') continue;
    const group = r.group_name || tr('その他');
    if (!groups[group]) groups[group] = [];
    groups[group].push(r);
  }
  return groups;
});

const summary = computed(() => {
  const list = resourceStore.resources;
  let running = 0;
  let stopped = 0;
  let failed = 0;
  for (const r of list) {
    const st = resourceStore.details[r.id]?.status;
    if (st === 'running') running++;
    else if (st === 'stopped') stopped++;
    else if (st === 'failed' || st === 'degraded') failed++;
  }
  return { total: list.length, running, stopped, failed };
});

const abnormalResources = computed(() => {
  return resourceStore.resources.filter((r) => {
    const st = resourceStore.details[r.id]?.status;
    return st === 'failed' || st === 'degraded';
  });
});

function statusBadgeClass(status?: string) {
  switch (status) {
    case 'running':
      return 'badge-success';
    case 'stopped':
      return 'badge-neutral';
    case 'failed':
      return 'badge-error';
    case 'degraded':
    case 'restarting':
      return 'badge-warning';
    default:
      return 'badge-neutral';
  }
}

function statusText(status?: string) {
  return status || 'unknown';
}

function formatBytes(bytes?: number) {
  if (!bytes) return '-';
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) return `${(mb / 1024).toFixed(2)} GB`;
  return `${mb.toFixed(0)} MB`;
}

function formatUptime(secs?: number) {
  if (!secs) return '-';
  const hours = Math.floor(secs / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  if (hours > 0) return `${hours}h ${mins}m`;
  return `${mins}m`;
}

function primaryActionFor(r: Resource): 'start' | 'restart' {
  return resourceStore.details[r.id]?.status === 'stopped' ? 'start' : 'restart';
}

function safeId(id: string) {
  return id.replace(/[:/.]/g, '-');
}

function openAction(resource: Resource, action: 'start' | 'stop' | 'restart') {
  selectedResource.value = resource;
  selectedAction.value = action;
  showConfirmModal.value = true;
  actionBanner.value = null;
}

async function handleActionConfirm() {
  if (!selectedResource.value) return;
  const resId = selectedResource.value.id;
  const displayName = selectedResource.value.display_name || selectedResource.value.name;
  const action = selectedAction.value;
  showConfirmModal.value = false;
  actionLoading.value = true;
  actionBanner.value = null;

  try {
    const res = await resourceStore.executeAction(resId, action);
    actionBanner.value = {
      type: 'success',
      text: tr('{0} の {1} ジョブを受け付けました (Job ID: {2})', { 0: (displayName), 1: (action), 2: (res.job_id) }),
    };
    setTimeout(() => {
      resourceStore.fetchResourceDetail(resId);
    }, 600);
  } catch (err: any) {
    actionBanner.value = {
      type: 'error',
      text: err.message || tr('操作に失敗しました'),
    };
  } finally {
    actionLoading.value = false;
  }
}

onMounted(() => {
  if (pluginStore.plugins.length === 0) void pluginStore.fetchPlugins();
  resourceStore.fetchResources();
  resourceStore.connectEvents();
});

onUnmounted(() => {
  resourceStore.disconnectEvents();
});
</script>

<template>
  <AppShell>
    <div class="page">
      <PageHeader :title="tr('概要')" :description="tr('サーバー上のリソースと利用可能なツール')" />

      <div v-if="isFakeBackend" class="alert alert-warning" id="banner-fake-backend">
        <AppIcon name="warning" :size="17" />
        <span><strong>{{ tr('テストモード:') }}</strong> {{ tr('現在モックバックエンドで動作しています。本番環境では使用しません。') }}</span>
      </div>

      <div
        v-if="actionBanner"
        class="alert"
        :class="actionBanner.type === 'success' ? 'alert-success' : 'alert-error'"
        role="status"
      >
        <AppIcon :name="actionBanner.type === 'success' ? 'check' : 'warning'" :size="17" />
        <span>{{ actionBanner.text }}</span>
      </div>

      <div v-if="summary.failed > 0" class="alert alert-error" role="alert">
        <AppIcon name="warning" :size="17" />
        <span>
          {{  summary.failed  }} {{ tr('件のリソースが異常または縮退状態です。') }}
          <template v-if="abnormalResources.length">
            {{ abnormalResources.map((r) => r.display_name || r.name).join(t('、', ', ')) }}
          </template>
        </span>
      </div>

      <section v-if="pluginShortcuts.length > 0" class="shortcuts-section" id="plugin-shortcuts">
        <div class="section-heading">
          <h2 class="section-title">{{ tr('ツール') }}</h2>
          <router-link v-if="authStore.user?.role === 'admin'" to="/plugins">{{ tr('プラグイン管理') }}</router-link>
        </div>
        <div class="shortcut-grid">
          <router-link
            v-for="plugin in pluginShortcuts"
            :key="plugin.id"
            :to="plugin.route"
            class="shortcut-card"
            :id="`plugin-shortcut-${safeId(plugin.id)}`"
            data-test="plugin-shortcut"
          >
            <span class="shortcut-icon"><AppIcon :name="plugin.icon" :size="19" /></span>
            <span class="shortcut-body">
              <span class="shortcut-name">{{ plugin.navTitle }}</span>
              <span v-if="plugin.description" class="shortcut-desc">{{ plugin.description }}</span>
              <span class="shortcut-meta">{{ plugin.id }} · v{{ plugin.version }}</span>
            </span>
            <AppIcon name="chevron-right" :size="16" class="shortcut-arrow" />
          </router-link>
        </div>
      </section>

      <section class="overview-strip" :aria-label="tr('リソース概要')">
        <div class="overview-item">
          <span class="stat-label">{{ tr('リソース') }}</span>
          <span class="stat-val" id="stat-total">{{ summary.total }}</span>
        </div>
        <div class="overview-item stat-running">
          <span class="stat-label">{{ tr('稼働中') }}</span>
          <span class="stat-val" id="stat-running">{{ summary.running }}</span>
        </div>
        <div class="overview-item stat-stopped">
          <span class="stat-label">{{ tr('停止中') }}</span>
          <span class="stat-val" id="stat-stopped">{{ summary.stopped }}</span>
        </div>
        <div class="overview-item stat-failed">
          <span class="stat-label">{{ tr('要確認') }}</span>
          <span class="stat-val" id="stat-failed">{{ summary.failed }}</span>
        </div>
      </section>

      <section v-if="composeProjects.length > 0" class="resources-section" id="section-compose-projects">
        <div class="section-heading">
          <h2 class="section-title">{{ tr('Docker Compose プロジェクト') }}</h2>
          <span class="section-count">{{  composeProjects.length  }} {{ tr('プロジェクト') }}</span>
        </div>

        <div
          v-for="proj in composeProjects"
          :key="proj.id"
          class="compose-project"
          :id="`resource-card-${safeId(proj.id)}`"
        >
          <div class="resource-row project-row">
            <div class="resource-main">
              <div class="resource-ident">
                <span class="resource-name">{{ proj.display_name || proj.name }}</span>
                <code class="resource-raw">{{ proj.id }}</code>
              </div>
              <div class="resource-meta">
                <span class="badge" :class="statusBadgeClass(resourceStore.details[proj.id]?.status)">
                  {{ statusText(resourceStore.details[proj.id]?.status) }}
                </span>
                <span v-if="getContainerCounts(proj)" class="badge badge-scope">
                  {{ tr('{0}/{1} 管理対象', { 0: getContainerCounts(proj)?.managed ?? 0, 1: getContainerCounts(proj)?.total ?? 0 }) }}
                </span>
              </div>
            </div>
            <div class="resource-actions">
              <router-link
                :to="`/resources/${encodeURIComponent(proj.id)}`"
                class="btn btn-sm btn-ghost"
                :id="`btn-detail-${safeId(proj.id)}`"
              >
                {{ tr('詳細・ログ') }}
              </router-link>
              <div v-if="isOperator" class="card-actions-footer">
                <button
                  v-if="isManagedResource(proj)"
                  class="btn btn-sm btn-secondary"
                  :id="`btn-restart-${safeId(proj.id)}`"
                  :disabled="actionLoading"
                  @click="openAction(proj, 'restart')"
                >
                  {{ tr('再起動') }}
                </button>
              </div>
            </div>
          </div>

          <div class="service-list" :aria-label="tr('サービス')">
            <div
              v-for="svc in composeServicesByProject[proj.name] || []"
              :key="svc.id"
              class="resource-row service-row"
              :id="`resource-card-${safeId(svc.id)}`"
            >
              <div class="service-indent" aria-hidden="true"></div>
              <div class="resource-main">
                <div class="resource-ident">
                  <span class="resource-name service-name">{{ svc.name }}</span>
                  <code class="resource-raw">{{ svc.id }}</code>
                </div>
                <div class="resource-meta">
                  <span class="badge" :class="statusBadgeClass(resourceStore.details[svc.id]?.status)">
                    {{ statusText(resourceStore.details[svc.id]?.status) }}
                  </span>
                  <span v-if="!isManagedResource(svc)" class="badge badge-unmanaged" :id="`badge-unmanaged-${safeId(svc.id)}`">
                    {{ tr('未管理') }}
                  </span>
                  <span v-else class="badge badge-managed">{{ tr('管理対象') }}</span>
                  <span v-if="getDependsOn(svc).length > 0" class="depends-row">
                    <span class="depends-label">depends_on:</span>
                    <span v-for="dep in getDependsOn(svc)" :key="dep" class="badge badge-dep">{{ dep }}</span>
                  </span>
                </div>
              </div>
              <div class="resource-actions">
                <router-link
                  :to="`/resources/${encodeURIComponent(svc.id)}`"
                  class="btn btn-xs btn-ghost"
                  :id="`btn-detail-${safeId(svc.id)}`"
                >
                  {{ tr('詳細') }}
                </router-link>
                <div v-if="isOperator" class="card-actions-footer">
                  <template v-if="isManagedResource(svc)">
                    <button
                      class="btn btn-xs btn-secondary"
                      :id="`btn-${primaryActionFor(svc)}-${safeId(svc.id)}`"
                      :disabled="resourceStore.details[svc.id]?.status === 'running' && primaryActionFor(svc) === 'start'"
                      @click="openAction(svc, primaryActionFor(svc))"
                    >
                      {{  primaryActionFor(svc) === 'start' ? tr('起動') : tr('再起動')  }}
                    </button>
                  </template>
                  <span v-else class="unmanaged-hint">{{ tr('mop.managed=true なし (保護中)') }}</span>
                </div>
              </div>
            </div>
          </div>
        </div>
      </section>

      <section
        v-for="(groupResources, groupName) in standardGroupedResources"
        :key="groupName"
        class="resources-section"
      >
        <div class="section-heading">
          <h2 class="section-title">{{ groupName }}</h2>
          <span class="section-count">{{ groupResources.length }}</span>
        </div>

        <div class="resource-list">
          <div
            v-for="r in groupResources"
            :key="r.id"
            class="resource-row"
            :id="`resource-card-${safeId(r.id)}`"
          >
            <div class="resource-main">
              <div class="resource-ident">
                <span class="resource-name">{{ r.display_name || r.name }}</span>
                <code class="resource-raw">{{ r.name }}</code>
              </div>
              <div class="resource-meta">
                <span class="badge" :class="statusBadgeClass(resourceStore.details[r.id]?.status)">
                  {{ statusText(resourceStore.details[r.id]?.status) }}
                </span>
                <span v-if="!isManagedResource(r)" class="badge badge-unmanaged" :id="`badge-unmanaged-${safeId(r.id)}`">
                  {{ tr('未管理') }}
                </span>
                <span class="resource-metrics">
                  <span class="metric"><span class="metric-label">{{ tr('稼働') }}</span>{{ formatUptime(resourceStore.details[r.id]?.uptime_secs) }}</span>
                  <span class="metric"><span class="metric-label">{{ tr('メモリ') }}</span>{{ formatBytes(resourceStore.details[r.id]?.memory_bytes) }}</span>
                  <span class="metric"><span class="metric-label">CPU</span>{{ resourceStore.details[r.id]?.cpu_percent ? `${resourceStore.details[r.id].cpu_percent?.toFixed(1)}%` : '-' }}</span>
                </span>
              </div>
            </div>
            <div class="resource-actions">
              <router-link
                :to="`/resources/${encodeURIComponent(r.id)}`"
                class="btn btn-sm btn-ghost"
                :id="`btn-detail-${safeId(r.id)}`"
              >
                {{ tr('詳細・ログ') }}
              </router-link>
              <div v-if="isOperator" class="card-actions-footer">
                <template v-if="isManagedResource(r)">
                  <button
                    class="btn btn-sm btn-secondary"
                    :id="`btn-${primaryActionFor(r)}-${safeId(r.id)}`"
                    :disabled="actionLoading"
                    @click="openAction(r, primaryActionFor(r))"
                  >
                    {{  primaryActionFor(r) === 'start' ? tr('起動') : tr('再起動')  }}
                  </button>
                </template>
                <span v-else class="unmanaged-hint">{{ tr('mop.managed=true なし (保護中)') }}</span>
              </div>
            </div>
          </div>
        </div>
      </section>
    </div>

    <ConfirmActionModal
      v-if="showConfirmModal && selectedResource"
      :resource-id="selectedResource.id"
      :resource-name="selectedResource.display_name || selectedResource.name"
      :action="selectedAction"
      :labels-json="selectedResource.labels_json || resourceStore.details[selectedResource.id]?.resource.labels_json"
      @confirm="handleActionConfirm"
      @cancel="showConfirmModal = false"
    />
  </AppShell>
</template>

<style scoped>
.shortcuts-section,
.resources-section {
  display: flex;
  flex-direction: column;
}

.shortcut-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(250px, 1fr));
  gap: 10px;
}

.shortcut-card {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 12px 14px;
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  color: var(--mop-text);
}

.shortcut-card:hover {
  background: var(--mop-surface-hover);
  border-color: var(--mop-border-strong);
  color: var(--mop-text);
  text-decoration: none;
}

.shortcut-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 34px;
  height: 34px;
  flex: 0 0 auto;
  border-radius: var(--mop-radius);
  background: var(--mop-accent-soft);
  color: var(--mop-accent);
}

.shortcut-body {
  display: flex;
  flex-direction: column;
  min-width: 0;
  flex: 1;
}

.shortcut-name {
  font-size: 14px;
  font-weight: 650;
}

.shortcut-desc {
  font-size: 12px;
  color: var(--mop-text-muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.shortcut-meta {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--mop-text-dim);
  margin-top: 2px;
}

.shortcut-arrow {
  color: var(--mop-text-dim);
  flex: 0 0 auto;
}

.overview-strip {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  overflow: hidden;
}

.overview-item {
  padding: 14px 18px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  border-right: 1px solid var(--mop-border);
}

.overview-item:last-child {
  border-right: none;
}

.stat-label {
  font-size: 12px;
  color: var(--mop-text-muted);
}

.stat-val {
  font-family: var(--font-mono);
  font-size: 24px;
  font-weight: 700;
  line-height: 1.2;
  color: var(--mop-text);
}

.stat-running .stat-val { color: var(--mop-success); }
.stat-stopped .stat-val { color: var(--mop-text-muted); }
.stat-failed .stat-val { color: var(--mop-danger); }

.resource-list,
.compose-project {
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  background: var(--mop-surface);
  overflow: hidden;
}

.compose-project + .compose-project {
  margin-top: 12px;
}

.resource-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 13px 16px;
  border-bottom: 1px solid var(--mop-border);
}

.resource-row:last-child {
  border-bottom: none;
}

.resource-row:hover {
  background: var(--mop-surface-hover);
}

.project-row {
  background: var(--mop-surface-raised);
}

.project-row:hover {
  background: var(--mop-surface-raised);
}

.resource-main {
  display: flex;
  flex-direction: column;
  gap: 5px;
  min-width: 0;
  flex: 1;
}

.resource-ident {
  display: flex;
  align-items: baseline;
  gap: 10px;
  flex-wrap: wrap;
  min-width: 0;
}

.resource-name {
  font-size: 14px;
  font-weight: 650;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.project-row .resource-name {
  font-size: 15px;
}

.resource-raw {
  font-size: 11px;
  color: var(--mop-text-dim);
}

.resource-meta {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}

.resource-metrics {
  display: inline-flex;
  gap: 14px;
  margin-left: 6px;
  font-family: var(--font-mono);
  font-size: 11.5px;
  color: var(--mop-text-muted);
}

.metric-label {
  color: var(--mop-text-dim);
  margin-right: 4px;
  font-family: var(--font-sans);
}

.resource-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 0 0 auto;
}

.resource-actions .card-actions-footer {
  display: inline-flex;
  align-items: center;
  gap: 8px;
}

.unmanaged-hint {
  font-size: 11.5px;
  color: var(--mop-text-dim);
}

.service-list {
  display: flex;
  flex-direction: column;
}

.service-row {
  background: var(--mop-surface);
  padding-left: 0;
}

.service-indent {
  width: 3px;
  align-self: stretch;
  flex: 0 0 3px;
  margin-right: 10px;
  background: var(--mop-border);
}

.service-row .resource-main {
  padding-left: 0;
}

.service-name {
  font-family: var(--font-mono);
  font-weight: 600;
}

.depends-row {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.depends-label {
  font-size: 11px;
  color: var(--mop-text-dim);
}

@media (max-width: 760px) {
  .overview-strip {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .overview-item:nth-child(2) {
    border-right: none;
  }

  .overview-item:nth-child(-n + 2) {
    border-bottom: 1px solid var(--mop-border);
  }

  .resource-row {
    align-items: flex-start;
    flex-direction: column;
    gap: 10px;
  }

  .resource-actions {
    width: 100%;
    justify-content: flex-end;
    flex-wrap: wrap;
  }

  .resource-metrics {
    margin-left: 0;
  }

  .service-row {
    flex-direction: column;
  }

  .service-indent {
    display: none;
  }
}
</style>
