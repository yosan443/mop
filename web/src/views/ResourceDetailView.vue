<script setup lang="ts">
import { tr } from '../i18n';
import { ref, computed, onMounted, onUnmounted } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { useResourceStore } from '../stores/resources';
import { useAuthStore } from '../stores/auth';
import LogViewer from '../components/LogViewer.vue';
import ConfirmActionModal from '../components/ConfirmActionModal.vue';
import AppShell from '../layouts/AppShell.vue';
import AppIcon from '../components/AppIcon.vue';

const route = useRoute();
const router = useRouter();
const resourceStore = useResourceStore();
const authStore = useAuthStore();

const resourceId = computed(() => route.params.id as string);
const detail = computed(() => resourceStore.details[resourceId.value]);

const showConfirmModal = ref(false);
const pendingAction = ref<'start' | 'stop' | 'restart'>('restart');
const actionLoading = ref(false);
const actionMessage = ref<{ type: 'success' | 'error'; text: string } | null>(null);

const isOperator = computed(() => {
  const role = authStore.user?.role;
  return role === 'admin' || role === 'operator';
});

interface ParsedLabels {
  type?: string;
  project?: string;
  service?: string;
  depends_on?: string[];
  is_managed?: boolean;
  'mop.managed'?: string;
  managed_containers_count?: number;
  managed_count?: number;
  containers?: Array<{
    name: string;
    service?: string;
    status?: string;
    is_managed: boolean;
  }>;
  [key: string]: any;
}

const parsedLabels = computed<ParsedLabels>(() => {
  const jsonStr = detail.value?.resource.labels_json;
  if (!jsonStr) return {};
  try {
    return JSON.parse(jsonStr);
  } catch {
    return {};
  }
});

const isManaged = computed<boolean>(() => {
  if (!detail.value) return true;
  if (detail.value.resource.kind === 'systemd_unit') return true;
  const labels = parsedLabels.value;
  if (labels['mop.managed'] === 'false' || labels.is_managed === false) return false;
  if (labels['mop.managed'] === 'true' || labels.is_managed === true) return true;
  if (typeof labels.managed_containers_count === 'number') return labels.managed_containers_count > 0;
  if (typeof labels.managed_count === 'number') return labels.managed_count > 0;
  return true;
});

const dependsOnList = computed<string[]>(() => parsedLabels.value.depends_on || []);
const containersList = computed(() => parsedLabels.value.containers || []);

function statusBadgeClass(status?: string) {
  switch (status) {
    case 'running': return 'badge-success';
    case 'stopped': return 'badge-neutral';
    case 'failed': return 'badge-error';
    case 'degraded':
    case 'restarting': return 'badge-warning';
    default: return 'badge-neutral';
  }
}

function formatBytes(bytes?: number) {
  if (!bytes) return '-';
  const mb = bytes / (1024 * 1024);
  if (mb >= 1024) return `${(mb / 1024).toFixed(2)} GB`;
  return `${mb.toFixed(1)} MB`;
}

function formatUptime(secs?: number) {
  if (!secs) return '-';
  const days = Math.floor(secs / 86400);
  const hours = Math.floor((secs % 86400) / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  if (days > 0) return tr('{0}日 {1}時間 {2}分', { 0: (days), 1: (hours), 2: (mins) });
  if (hours > 0) return tr('{0}時間 {1}分', { 0: (hours), 1: (mins) });
  return tr('{0}分', { 0: (mins) });
}

function openActionModal(action: 'start' | 'stop' | 'restart') {
  pendingAction.value = action;
  showConfirmModal.value = true;
  actionMessage.value = null;
}

async function handleActionConfirm() {
  showConfirmModal.value = false;
  actionLoading.value = true;
  actionMessage.value = null;
  try {
    const res = await resourceStore.executeAction(resourceId.value, pendingAction.value);
    actionMessage.value = {
      type: 'success',
      text: tr('ジョブを受け付けました (Job ID: {0})', { 0: (res.job_id) }),
    };
    setTimeout(() => {
      resourceStore.fetchResourceDetail(resourceId.value);
    }, 600);
  } catch (err: any) {
    actionMessage.value = {
      type: 'error',
      text: err.message || tr('操作に失敗しました'),
    };
  } finally {
    actionLoading.value = false;
  }
}

onMounted(() => {
  resourceStore.fetchResourceDetail(resourceId.value);
  resourceStore.connectEvents();
});

onUnmounted(() => {
  resourceStore.disconnectEvents();
});
</script>

<template>
  <AppShell>
    <div class="page detail-page">
      <div class="detail-nav">
        <button class="btn btn-ghost btn-sm" id="btn-back-dashboard" @click="router.push('/')">
          <AppIcon name="chevron-left" :size="15" />
          {{ tr('概要に戻る') }}
        </button>
      </div>

      <section class="detail-title-block">
        <div class="title-main">
          <div class="title-top">
            <span class="kind-tag">{{ detail?.resource.kind || 'resource' }}</span>
            <span v-if="detail?.resource.group_name" class="group-tag">{{ detail.resource.group_name }}</span>
            <span class="badge" :class="statusBadgeClass(detail?.status)" id="detail-status-badge">
              {{ detail?.status || 'unknown' }}
            </span>
            <span v-if="isManaged" class="badge badge-managed" id="badge-managed-status">
              {{ tr('管理対象') }}
            </span>
            <span v-else class="badge badge-unmanaged" id="badge-unmanaged-status">
              {{ tr('未管理') }}
            </span>
          </div>
          <h1 class="resource-title" id="detail-resource-name">
            {{ detail?.resource.display_name || detail?.resource.name || resourceId }}
          </h1>
          <code class="resource-raw-id">{{ resourceId }}</code>
        </div>

        <div v-if="isOperator" class="action-buttons-group">
          <template v-if="isManaged">
            <button
              class="btn btn-secondary btn-sm"
              id="btn-action-start"
              :disabled="actionLoading || detail?.status === 'running'"
              @click="openActionModal('start')"
            >
              {{ tr('起動') }}
            </button>
            <button
              class="btn btn-secondary btn-sm"
              id="btn-action-stop"
              :disabled="actionLoading || detail?.status === 'stopped'"
              @click="openActionModal('stop')"
            >
              {{ tr('停止') }}
            </button>
            <button
              class="btn btn-primary btn-sm"
              id="btn-action-restart"
              :disabled="actionLoading"
              @click="openActionModal('restart')"
            >
              {{ tr('再起動') }}
            </button>
          </template>
          <div v-else class="unmanaged-lock-badge" id="badge-unmanaged-locked">
            <AppIcon name="lock" :size="15" />
            <span>{{ tr('未管理リソースは保護されているため操作できません') }}</span>
          </div>
        </div>
      </section>

      <div
        v-if="actionMessage"
        class="alert"
        :class="actionMessage.type === 'success' ? 'alert-success' : 'alert-error'"
        role="status"
      >
        <AppIcon :name="actionMessage.type === 'success' ? 'check' : 'warning'" :size="17" />
        <span>{{ actionMessage.text }}</span>
      </div>

      <section class="metrics-section" :aria-label="tr('リソース状態')">
        <dl class="metrics-list">
          <div class="metric-item">
            <dt>{{ tr('稼働時間') }}</dt>
            <dd id="metric-uptime">{{ formatUptime(detail?.uptime_secs) }}</dd>
          </div>
          <div class="metric-item">
            <dt>{{ tr('メモリ') }}</dt>
            <dd id="metric-memory">{{ formatBytes(detail?.memory_bytes) }}</dd>
          </div>
          <div class="metric-item">
            <dt>CPU</dt>
            <dd id="metric-cpu">{{ detail?.cpu_percent ? `${detail.cpu_percent.toFixed(1)}%` : '-' }}</dd>
          </div>
          <div class="metric-item">
            <dt>{{ tr('有効状態') }}</dt>
            <dd id="metric-active-state">{{ detail?.active_state || '-' }}</dd>
          </div>
        </dl>
      </section>

      <section
        v-if="dependsOnList.length > 0 || containersList.length > 0"
        class="section-panel"
        id="section-compose-detail"
      >
        <h2 class="panel-title">{{ tr('Compose 構成') }}</h2>

        <div v-if="dependsOnList.length > 0" class="meta-row" id="row-depends-on">
          <span class="meta-row-label">{{ tr('依存サービス') }}</span>
          <div class="dep-list">
            <span v-for="dep in dependsOnList" :key="dep" class="badge badge-dep">{{ dep }}</span>
          </div>
        </div>

        <div v-if="containersList.length > 0" class="meta-containers-block" id="block-containers-list">
          <span class="meta-row-label">{{ tr('構成コンテナ') }}</span>
          <div class="table-wrap">
            <table class="data-table">
              <thead>
                <tr>
                  <th>{{ tr('コンテナ名') }}</th>
                  <th>{{ tr('サービス') }}</th>
                  <th>{{ tr('ステータス') }}</th>
                  <th>{{ tr('管理状態') }}</th>
                </tr>
              </thead>
              <tbody>
                <tr v-for="c in containersList" :key="c.name">
                  <td class="mono">{{ c.name }}</td>
                  <td>{{ c.service || '-' }}</td>
                  <td>
                    <span class="badge" :class="statusBadgeClass(c.status)">{{ c.status || 'running' }}</span>
                  </td>
                  <td>
                    <span v-if="c.is_managed" class="badge badge-managed">{{ tr('管理対象') }}</span>
                    <span v-else class="badge badge-unmanaged">{{ tr('未管理 (保護)') }}</span>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
        </div>
      </section>

      <section class="logs-section">
        <h2 class="panel-title">{{ tr('ライブログ') }}</h2>
        <LogViewer :resource-id="resourceId" />
      </section>
    </div>

    <ConfirmActionModal
      v-if="showConfirmModal"
      :resource-id="resourceId"
      :resource-name="detail?.resource.display_name || detail?.resource.name || resourceId"
      :action="pendingAction"
      :labels-json="detail?.resource.labels_json"
      @confirm="handleActionConfirm"
      @cancel="showConfirmModal = false"
    />
  </AppShell>
</template>

<style scoped>
.detail-page {
  max-width: 1240px;
}

.detail-nav {
  display: flex;
}

.detail-title-block {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 20px;
  flex-wrap: wrap;
  padding-bottom: 18px;
  border-bottom: 1px solid var(--mop-border);
}

.title-main {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}

.title-top {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.kind-tag,
.group-tag {
  font-size: 11px;
  font-weight: 600;
  padding: 2px 7px;
  border-radius: var(--mop-radius-sm);
  background: var(--mop-surface-raised);
  color: var(--mop-text-muted);
  border: 1px solid var(--mop-border);
}

.resource-title {
  font-size: 24px;
  font-weight: 700;
  line-height: 1.3;
  margin: 0;
  overflow-wrap: anywhere;
}

.resource-raw-id {
  font-size: 11.5px;
  color: var(--mop-text-dim);
  overflow-wrap: anywhere;
}

.action-buttons-group {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.unmanaged-lock-badge {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 500;
  padding: 6px 10px;
  background: var(--mop-surface-raised);
  color: var(--mop-text-muted);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
}

.metrics-list {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  margin: 0;
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  overflow: hidden;
}

.metric-item {
  padding: 14px 18px;
  border-right: 1px solid var(--mop-border);
}

.metric-item:last-child {
  border-right: none;
}

.metric-item dt {
  font-size: 11.5px;
  color: var(--mop-text-muted);
  margin-bottom: 4px;
}

.metric-item dd {
  margin: 0;
  font-family: var(--font-mono);
  font-size: 15px;
  font-weight: 600;
  overflow-wrap: anywhere;
}

.section-panel {
  display: flex;
  flex-direction: column;
  gap: 14px;
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  padding: 18px;
}

.panel-title {
  font-size: 14px;
  font-weight: 650;
  margin: 0;
}

.meta-row {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-wrap: wrap;
}

.meta-row-label {
  font-size: 12px;
  font-weight: 600;
  color: var(--mop-text-muted);
}

.dep-list {
  display: flex;
  gap: 5px;
  flex-wrap: wrap;
}

.meta-containers-block {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.table-wrap {
  overflow-x: auto;
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
}

.data-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12.5px;
}

.data-table th {
  text-align: left;
  padding: 8px 12px;
  color: var(--mop-text-muted);
  font-size: 11.5px;
  font-weight: 600;
  background: var(--mop-surface-raised);
  border-bottom: 1px solid var(--mop-border);
  white-space: nowrap;
}

.data-table td {
  padding: 8px 12px;
  border-bottom: 1px solid var(--mop-border);
  overflow-wrap: anywhere;
}

.data-table tr:last-child td {
  border-bottom: none;
}

.mono {
  font-family: var(--font-mono);
  font-size: 12px;
}

.logs-section {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

@media (max-width: 760px) {
  .metrics-list {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .metric-item:nth-child(2) {
    border-right: none;
  }

  .metric-item:nth-child(-n + 2) {
    border-bottom: 1px solid var(--mop-border);
  }

  .resource-title {
    font-size: 20px;
  }
}
</style>
