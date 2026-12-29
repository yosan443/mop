<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { useRouter } from 'vue-router';
import { useAuthStore } from '../stores/auth';
import { useResourceStore, Resource } from '../stores/resources';
import ConfirmActionModal from '../components/ConfirmActionModal.vue';
import { usePluginStore } from '../stores/plugins';

const authStore = useAuthStore();
const resourceStore = useResourceStore();
const pluginStore = usePluginStore();
const router = useRouter();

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

// Helper to determine if a resource is managed (mop.managed=true)
function isManagedResource(r: Resource): boolean {
  if (r.kind === 'systemd_unit') return true; // Systemd allowlist items are always managed
  if (r.labels_json) {
    try {
      const val = JSON.parse(r.labels_json);
      if (val['mop.managed'] === 'false' || val['is_managed'] === false) return false;
      if (val['mop.managed'] === 'true' || val['is_managed'] === true) return true;
      if (typeof val['managed_count'] === 'number') return val['managed_count'] > 0;
      if (typeof val['managed_containers_count'] === 'number') return val['managed_containers_count'] > 0;
    } catch {}
  }
  return true;
}

// Parse depends_on for a compose service
function getDependsOn(r: Resource): string[] {
  if (!r.labels_json) return [];
  try {
    const val = JSON.parse(r.labels_json);
    if (Array.isArray(val.depends_on)) return val.depends_on;
  } catch {}
  return [];
}

// Get container count info for a compose resource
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
  } catch {}
  return null;
}

// Compose Projects
const composeProjects = computed(() => {
  return resourceStore.resources.filter(r => r.kind === 'compose_project');
});

// Compose Services grouped by Project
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

// Standard non-compose resources grouped by group_name
const standardGroupedResources = computed(() => {
  const groups: Record<string, Resource[]> = {};
  for (const r of resourceStore.resources) {
    // Exclude compose projects and services from flat grouping (they are rendered in compose sections)
    // Docker containers that belong to compose are also grouped with their source or standalone
    if (r.kind === 'compose_project' || r.kind === 'compose_service') continue;

    const group = r.group_name || 'その他 (Uncategorized)';
    if (!groups[group]) {
      groups[group] = [];
    }
    groups[group].push(r);
  }
  return groups;
});

// Summary metrics
const summary = computed(() => {
  const list = resourceStore.resources;
  let total = list.length;
  let running = 0;
  let stopped = 0;
  let failed = 0;

  for (const r of list) {
    const st = resourceStore.details[r.id]?.status;
    if (st === 'running') running++;
    else if (st === 'stopped') stopped++;
    else if (st === 'failed' || st === 'degraded') failed++;
  }

  return { total, running, stopped, failed };
});

function statusBadgeClass(status?: string) {
  switch (status) {
    case 'running': return 'badge-success';
    case 'stopped': return 'badge-neutral';
    case 'failed': return 'badge-error';
    case 'degraded': return 'badge-warning';
    case 'restarting': return 'badge-warning';
    default: return 'badge-neutral';
  }
}

function formatBytes(bytes?: number) {
  if (!bytes) return '-';
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) {
    return `${(mb / 1024).toFixed(2)} GB`;
  }
  return `${mb.toFixed(0)} MB`;
}

function formatUptime(secs?: number) {
  if (!secs) return '-';
  const hours = Math.floor(secs / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  if (hours > 0) return `${hours}h ${mins}m`;
  return `${mins}m`;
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
  const action = selectedAction.value;
  showConfirmModal.value = false;
  actionLoading.value = true;
  actionBanner.value = null;

  try {
    const res = await resourceStore.executeAction(resId, action);
    actionBanner.value = {
      type: 'success',
      text: `${selectedResource.value.display_name || selectedResource.value.name} の ${action} ジョブを受け付けました (Job ID: ${res.job_id})`,
    };
    setTimeout(() => {
      resourceStore.fetchResourceDetail(resId);
    }, 600);
  } catch (err: any) {
    actionBanner.value = {
      type: 'error',
      text: err.message || '操作に失敗しました',
    };
  } finally {
    actionLoading.value = false;
  }
}

async function handleLogout() {
  await authStore.logout();
  router.push('/login');
}

function pluginDescription(manifestJson?: string): string {
  if (!manifestJson) return '';
  try {
    const m = JSON.parse(manifestJson);
    return typeof m.description === 'string' ? m.description : '';
  } catch {
    return '';
  }
}

onMounted(() => {
  pluginStore.fetchPlugins();
  resourceStore.fetchResources();
  resourceStore.connectEvents();
});

onUnmounted(() => {
  resourceStore.disconnectEvents();
});
</script>

<template>
  <div class="dashboard-layout">
    <header class="app-header">
      <div class="header-brand">
        <span class="brand-name">mop</span>
        <span class="brand-summary">サーバー管理</span>
      </div>

      <div class="header-actions">
        <router-link to="/plugins" class="btn btn-secondary btn-sm" id="nav-plugins">プラグイン</router-link>
        <router-link to="/jobs" class="btn btn-secondary btn-sm" id="nav-jobs">ジョブ</router-link>
        <router-link
          v-if="authStore.user?.role === 'admin'"
          to="/settings/users"
          class="btn btn-secondary btn-sm"
          id="nav-users"
        >
          ユーザー管理
        </router-link>
        <div class="user-pill">
          <span class="user-name" id="current-username">{{ authStore.user?.username }}</span>
          <span class="badge badge-primary" id="current-user-role">{{ authStore.user?.role }}</span>
        </div>
        <button class="btn btn-secondary btn-sm" id="btn-logout" @click="handleLogout">ログアウト</button>
      </div>
    </header>

    <main class="dashboard-content">
      <div v-if="isFakeBackend" class="alert alert-warning-calm" id="banner-fake-backend">
        <strong>テストモード:</strong> 現在モックバックエンドで動作しています。本番環境では使用しません。
      </div>

      <div v-if="actionBanner" class="alert" :class="actionBanner.type === 'success' ? 'alert-success' : 'alert-error'">
        {{ actionBanner.text }}
      </div>

      <section class="overview-strip" aria-label="リソース概要">
        <div class="overview-item">
          <span class="stat-label">リソース</span>
          <span class="stat-val" id="stat-total">{{ summary.total }}</span>
        </div>
        <div class="overview-item stat-running">
          <span class="stat-label">稼働中</span>
          <span class="stat-val" id="stat-running">{{ summary.running }}</span>
        </div>
        <div class="overview-item stat-stopped">
          <span class="stat-label">停止中</span>
          <span class="stat-val" id="stat-stopped">{{ summary.stopped }}</span>
        </div>
        <div class="overview-item stat-failed">
          <span class="stat-label">要確認</span>
          <span class="stat-val" id="stat-failed">{{ summary.failed }}</span>
        </div>
      </section>

      <section v-if="pluginStore.uiPlugins.length > 0" class="plugin-shortcuts" id="plugin-shortcuts">
        <div class="section-header">
          <h2 class="section-title">プラグイン</h2>
          <router-link to="/plugins" class="section-link">管理画面を開く</router-link>
        </div>
        <div class="plugin-shortcut-grid">
          <router-link
            v-for="plugin in pluginStore.uiPlugins"
            :key="plugin.id"
            :to="`/plugins/${plugin.id}`"
            class="plugin-shortcut"
            :id="`plugin-shortcut-${plugin.id.replace(/\./g, '-')}`"
            data-test="plugin-shortcut"
          >
            <span class="plugin-shortcut-name">{{ plugin.name }}</span>
            <span class="plugin-shortcut-id">{{ plugin.id }} · v{{ plugin.version }}</span>
            <span v-if="pluginDescription(plugin.manifest_json)" class="plugin-shortcut-desc">
              {{ pluginDescription(plugin.manifest_json) }}
            </span>
          </router-link>
        </div>
      </section>

      <section v-if="composeProjects.length > 0" class="compose-projects-section" id="section-compose-projects">
        <h2 class="section-title">Docker Compose Projects</h2>

        <div
          v-for="proj in composeProjects"
          :key="proj.id"
          class="compose-project-card surface"
          :id="`resource-card-${proj.id.replace(/[:/.]/g, '-')}`"
        >
          <div class="project-header">
            <div class="project-title-area">
              <div class="project-badges">
                <span class="resource-kind-badge">compose_project</span>
                <span class="badge" :class="statusBadgeClass(resourceStore.details[proj.id]?.status)">
                  {{ resourceStore.details[proj.id]?.status || 'UNKNOWN' }}
                </span>
                <span v-if="getContainerCounts(proj)" class="badge badge-scope">
                  {{ getContainerCounts(proj)?.managed }}/{{ getContainerCounts(proj)?.total }} managed
                </span>
              </div>
              <h3 class="project-name">{{ proj.display_name || proj.name }}</h3>
              <code class="project-raw-id">{{ proj.id }}</code>
            </div>

            <div class="project-actions">
              <router-link
                :to="`/resources/${encodeURIComponent(proj.id)}`"
                class="btn btn-sm btn-secondary"
                :id="`btn-detail-${proj.id.replace(/[:/.]/g, '-')}`"
              >
                詳細・ログ
              </router-link>
              <button
                v-if="isOperator && isManagedResource(proj)"
                class="btn btn-sm btn-primary"
                :id="`btn-restart-${proj.id.replace(/[:/.]/g, '-')}`"
                :disabled="actionLoading"
                @click="openAction(proj, 'restart')"
              >
                再起動
              </button>
            </div>
          </div>

          <div class="project-services-container">
            <h4 class="services-heading">サービス</h4>
            <div class="services-grid">
              <div
                v-for="svc in (composeServicesByProject[proj.name] || [])"
                :key="svc.id"
                class="service-card surface-raised"
                :id="`resource-card-${svc.id.replace(/[:/.]/g, '-')}`"
              >
                <div class="card-top">
                  <div class="card-meta">
                    <span class="resource-kind-badge">service</span>
                    <span class="badge" :class="statusBadgeClass(resourceStore.details[svc.id]?.status)">
                      {{ resourceStore.details[svc.id]?.status || 'UNKNOWN' }}
                    </span>
                    <span v-if="!isManagedResource(svc)" class="badge badge-unmanaged" :id="`badge-unmanaged-${svc.id.replace(/[:/.]/g, '-')}`">
                      未管理
                    </span>
                    <span v-else class="badge badge-managed">管理対象</span>
                  </div>
                  <router-link
                    :to="`/resources/${encodeURIComponent(svc.id)}`"
                    class="btn btn-xs btn-secondary"
                    :id="`btn-detail-${svc.id.replace(/[:/.]/g, '-')}`"
                  >
                    詳細
                  </router-link>
                </div>

                <div class="card-main">
                  <h4 class="service-name" :title="svc.name">{{ svc.name }}</h4>
                  <div v-if="getDependsOn(svc).length > 0" class="depends-on-row">
                    <span class="depends-label">depends_on:</span>
                    <span v-for="dep in getDependsOn(svc)" :key="dep" class="badge badge-dep">{{ dep }}</span>
                  </div>
                </div>

                <div v-if="isOperator" class="card-actions-footer">
                  <template v-if="isManagedResource(svc)">
                    <button
                      class="btn btn-xs btn-secondary"
                      :id="`btn-start-${svc.id.replace(/[:/.]/g, '-')}`"
                      :disabled="resourceStore.details[svc.id]?.status === 'running'"
                      @click="openAction(svc, 'start')"
                    >
                      起動
                    </button>
                    <button
                      class="btn btn-xs btn-secondary"
                      :id="`btn-stop-${svc.id.replace(/[:/.]/g, '-')}`"
                      :disabled="resourceStore.details[svc.id]?.status === 'stopped'"
                      @click="openAction(svc, 'stop')"
                    >
                      停止
                    </button>
                    <button
                      class="btn btn-xs btn-primary"
                      :id="`btn-restart-${svc.id.replace(/[:/.]/g, '-')}`"
                      @click="openAction(svc, 'restart')"
                    >
                      再起動
                    </button>
                  </template>
                  <span v-else class="unmanaged-hint">mop.managed=true なし (保護中)</span>
                </div>
              </div>
            </div>
          </div>
        </div>
      </section>

      <section v-for="(groupResources, groupName) in standardGroupedResources" :key="groupName" class="resource-group-section">
        <h2 class="section-title">
          {{ groupName }}
          <span class="group-count">{{ groupResources.length }}</span>
        </h2>

        <div class="resources-grid">
          <div
            v-for="r in groupResources"
            :key="r.id"
            class="resource-card surface"
            :id="`resource-card-${r.id.replace(/[:/.]/g, '-')}`"
          >
            <div class="card-top">
              <div class="card-meta">
                <span class="resource-kind-badge">{{ r.kind }}</span>
                <span class="badge" :class="statusBadgeClass(resourceStore.details[r.id]?.status)">
                  {{ resourceStore.details[r.id]?.status || 'UNKNOWN' }}
                </span>
                <span v-if="!isManagedResource(r)" class="badge badge-unmanaged" :id="`badge-unmanaged-${r.id.replace(/[:/.]/g, '-')}`">
                  未管理
                </span>
              </div>
              <router-link
                :to="`/resources/${encodeURIComponent(r.id)}`"
                class="btn btn-sm btn-secondary"
                :id="`btn-detail-${r.id.replace(/[:/.]/g, '-')}`"
              >
                詳細・ログ
              </router-link>
            </div>

            <div class="card-main">
              <h3 class="resource-name" :title="r.name">{{ r.display_name || r.name }}</h3>
              <code class="resource-raw-name">{{ r.name }}</code>
            </div>

            <div class="card-metrics">
              <div class="metric-item">
                <span class="m-label">Uptime</span>
                <span class="m-val">{{ formatUptime(resourceStore.details[r.id]?.uptime_secs) }}</span>
              </div>
              <div class="metric-item">
                <span class="m-label">Mem</span>
                <span class="m-val">{{ formatBytes(resourceStore.details[r.id]?.memory_bytes) }}</span>
              </div>
              <div class="metric-item">
                <span class="m-label">CPU</span>
                <span class="m-val">{{ resourceStore.details[r.id]?.cpu_percent ? `${resourceStore.details[r.id].cpu_percent?.toFixed(1)}%` : '-' }}</span>
              </div>
            </div>

            <div v-if="isOperator" class="card-actions-footer">
              <template v-if="isManagedResource(r)">
                <button
                  class="btn btn-xs btn-secondary"
                  :id="`btn-start-${r.id.replace(/[:/.]/g, '-')}`"
                  :disabled="resourceStore.details[r.id]?.status === 'running'"
                  @click="openAction(r, 'start')"
                >
                  起動
                </button>
                <button
                  class="btn btn-xs btn-secondary"
                  :id="`btn-stop-${r.id.replace(/[:/.]/g, '-')}`"
                  :disabled="resourceStore.details[r.id]?.status === 'stopped'"
                  @click="openAction(r, 'stop')"
                >
                  停止
                </button>
                <button
                  class="btn btn-xs btn-primary"
                  :id="`btn-restart-${r.id.replace(/[:/.]/g, '-')}`"
                  @click="openAction(r, 'restart')"
                >
                  再起動
                </button>
              </template>
              <span v-else class="unmanaged-hint">mop.managed=true なし (保護中)</span>
            </div>
          </div>
        </div>
      </section>
    </main>

    <ConfirmActionModal
      v-if="showConfirmModal && selectedResource"
      :resource-id="selectedResource.id"
      :resource-name="selectedResource.display_name || selectedResource.name"
      :action="selectedAction"
      :labels-json="selectedResource.labels_json || resourceStore.details[selectedResource.id]?.resource.labels_json"
      @confirm="handleActionConfirm"
      @cancel="showConfirmModal = false"
    />
  </div>
</template>

<style scoped>
.dashboard-layout {
  min-height: 100vh;
  display: flex;
  flex-direction: column;
  background: var(--bg-app);
}

.app-header {
  min-height: 58px;
  background: var(--bg-surface);
  border-bottom: 1px solid var(--border-subtle);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
  padding: 0.65rem 1.5rem;
  position: sticky;
  top: 0;
  z-index: 100;
}

.header-brand,
.header-actions {
  display: flex;
  align-items: center;
  gap: 0.75rem;
  flex-wrap: wrap;
}

.brand-name {
  font-weight: 700;
  font-size: 1.25rem;
  letter-spacing: -0.02em;
  color: var(--text-main);
}

.brand-summary {
  font-size: 0.8rem;
  color: var(--text-dim);
  padding-left: 0.75rem;
  border-left: 1px solid var(--border-subtle);
}

.user-pill {
  display: flex;
  align-items: center;
  gap: 0.45rem;
  font-size: 0.85rem;
}

.user-name {
  font-weight: 600;
  color: var(--text-main);
}

.dashboard-content {
  flex: 1;
  padding: 1.5rem;
  max-width: 1320px;
  width: 100%;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  gap: 1.5rem;
}

.alert-warning-calm {
  background: var(--warning-surface);
  border: 1px solid color-mix(in srgb, var(--warning) 35%, transparent);
  color: var(--warning);
}

.overview-strip {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  overflow: hidden;
}

.overview-item {
  padding: 1rem 1.25rem;
  display: flex;
  flex-direction: column;
  gap: 0.2rem;
  border-right: 1px solid var(--border-subtle);
}

.overview-item:last-child { border-right: none; }
.stat-label { font-size: 0.78rem; color: var(--text-muted); }
.stat-val { font-size: 1.55rem; font-weight: 700; color: var(--text-main); line-height: 1.2; }
.stat-running .stat-val { color: var(--success); }
.stat-stopped .stat-val { color: var(--text-muted); }
.stat-failed .stat-val { color: var(--danger); }

.section-title {
  font-size: 1.05rem;
  font-weight: 600;
  color: var(--text-main);
  margin: 0;
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.section-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 1rem;
}

.section-link { font-size: 0.82rem; }

.group-count {
  font-size: 0.8rem;
  font-weight: 500;
  color: var(--text-dim);
}

.plugin-shortcuts {
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
}

.plugin-shortcut-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: 0.75rem;
}

.plugin-shortcut {
  display: flex;
  flex-direction: column;
  gap: 0.2rem;
  padding: 0.9rem 1rem;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  color: var(--text-main);
  transition: border-color var(--transition-fast), background var(--transition-fast);
}

.plugin-shortcut:hover {
  text-decoration: none;
  border-color: var(--primary);
  background: var(--bg-surface-raised);
}

.plugin-shortcut-name { font-weight: 600; font-size: 0.95rem; }
.plugin-shortcut-id { font-size: 0.72rem; color: var(--text-dim); font-family: var(--font-mono); }
.plugin-shortcut-desc { font-size: 0.78rem; color: var(--text-muted); margin-top: 0.2rem; }

.compose-projects-section,
.resource-group-section {
  display: flex;
  flex-direction: column;
  gap: 0.9rem;
}

.surface,
.surface-raised {
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
}

.surface-raised { background: var(--bg-surface-raised); }

.compose-project-card {
  padding: 1.25rem;
  display: flex;
  flex-direction: column;
  gap: 1rem;
}

.project-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 1rem;
  padding-bottom: 0.9rem;
  border-bottom: 1px solid var(--border-subtle);
}

.project-title-area { display: flex; flex-direction: column; gap: 0.3rem; }
.project-badges, .card-meta, .project-actions, .card-top, .card-actions-footer {
  display: flex;
  align-items: center;
  gap: 0.45rem;
  flex-wrap: wrap;
}
.card-top { justify-content: space-between; }
.project-name { font-size: 1.15rem; font-weight: 600; margin: 0; }
.project-raw-id, .resource-raw-name { font-size: 0.74rem; color: var(--text-dim); }
.project-services-container { display: flex; flex-direction: column; gap: 0.65rem; }
.services-heading { font-size: 0.8rem; font-weight: 600; color: var(--text-muted); margin: 0; }
.services-grid, .resources-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(290px, 1fr));
  gap: 0.9rem;
}

.service-card, .resource-card {
  padding: 1rem;
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
}

.service-name, .resource-name {
  font-size: 1rem;
  font-weight: 600;
  margin: 0;
  color: var(--text-main);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.card-main { display: flex; flex-direction: column; gap: 0.15rem; min-width: 0; }
.depends-on-row { display: flex; align-items: center; gap: 0.35rem; flex-wrap: wrap; margin-top: 0.25rem; }
.depends-label { font-size: 0.7rem; color: var(--text-dim); }
.badge-dep, .badge-managed, .badge-unmanaged, .resource-kind-badge, .badge-scope {
  font-size: 0.68rem;
  padding: 0.1rem 0.4rem;
  border-radius: 4px;
  font-weight: 600;
  text-transform: none;
  letter-spacing: 0;
}
.badge-dep { background: var(--primary-surface); color: var(--primary); border: 1px solid var(--border-subtle); }
.badge-managed { background: var(--success-surface); color: var(--success); border: 1px solid color-mix(in srgb, var(--success) 30%, transparent); }
.badge-unmanaged, .badge-scope { background: var(--bg-surface-raised); color: var(--text-muted); border: 1px solid var(--border-subtle); }
.resource-kind-badge { background: var(--bg-surface-raised); color: var(--text-muted); border: 1px solid var(--border-subtle); }
.unmanaged-hint { font-size: 0.74rem; color: var(--text-dim); }

.card-metrics {
  display: flex;
  justify-content: space-between;
  padding: 0.55rem 0.7rem;
  background: var(--bg-surface-raised);
  border-radius: var(--radius-sm);
}
.metric-item { display: flex; flex-direction: column; gap: 0.1rem; }
.m-label { font-size: 0.66rem; color: var(--text-dim); }
.m-val { font-size: 0.8rem; font-weight: 600; color: var(--text-main); }
.card-actions-footer { padding-top: 0.55rem; border-top: 1px solid var(--border-subtle); }

@media (max-width: 720px) {
  .overview-strip { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .overview-item:nth-child(2) { border-right: none; }
  .overview-item:nth-child(-n+2) { border-bottom: 1px solid var(--border-subtle); }
  .dashboard-content { padding: 1rem; }
  .app-header { padding: 0.6rem 1rem; }
}
</style>
