<script setup lang="ts">
import { locale, tr } from '../i18n';
import { apiError, errorText } from '../apiError';
import { computed, onMounted, onUnmounted, ref } from 'vue';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';
import { useAuthStore } from '../stores/auth';

export interface JobItem {
  id: string;
  kind: string;
  plugin_id?: string | null;
  trigger?: 'manual' | 'automatic';
  status: 'queued' | 'running' | 'succeeded' | 'failed' | 'canceled';
  params_json: string;
  created_by: string;
  created_at: string;
  started_at?: string | null;
  finished_at?: string | null;
  error?: string | null;
}

export interface JobEventItem {
  job_id: string;
  seq: number;
  ts: string;
  level: string;
  message: string;
  data_json?: string | null;
}

const authStore = useAuthStore();
const isAdmin = computed(() => authStore.user?.role === 'admin');
const isOperator = computed(() => authStore.user?.role === 'admin' || authStore.user?.role === 'operator');

type TriggerFilter = 'all' | 'manual' | 'automatic';
type SortMode = 'newest' | 'oldest' | 'source';

const jobs = ref<JobItem[]>([]);
const triggerFilter = ref<TriggerFilter>('all');
const sortMode = ref<SortMode>('newest');
const loading = ref(false);
const deletingJobId = ref<string | null>(null);
const clearingHistory = ref(false);
const successMessage = ref<string | null>(null);
const deleteModalError = ref<string | null>(null);
const cancelingJobId = ref<string | null>(null);
const cancelRequestedIds = ref<Record<string, boolean>>({});
const cancelTarget = ref<JobItem | null>(null);
const cancelModalError = ref<string | null>(null);
type DeleteConfirm = { type: 'single'; job: JobItem } | { type: 'all'; count: number };
const confirmAction = ref<DeleteConfirm | null>(null);
const error = ref<string | null>(null);
const selectedJobId = ref<string | null>(null);
const jobEvents = ref<Record<string, JobEventItem[]>>({});
const loadingEvents = ref<Record<string, boolean>>({});
let eventSource: EventSource | null = null;
let pollInterval: ReturnType<typeof setInterval> | null = null;

const counts = computed(() => {
  const result = { running: 0, queued: 0, succeeded: 0, failed: 0 };
  for (const j of jobs.value) {
    if (j.status === 'running') result.running++;
    else if (j.status === 'queued') result.queued++;
    else if (j.status === 'succeeded') result.succeeded++;
    else if (j.status === 'failed') result.failed++;
  }
  return result;
});

function jobTrigger(job: JobItem): 'manual' | 'automatic' {
  return job.trigger === 'automatic' ? 'automatic' : 'manual';
}

function matchesTriggerFilter(job: JobItem) {
  return triggerFilter.value === 'all' || jobTrigger(job) === triggerFilter.value;
}

function jobTime(job: JobItem) {
  const time = Date.parse(job.created_at);
  return Number.isNaN(time) ? 0 : time;
}

function sortJobs(list: JobItem[]) {
  return [...list].sort((a, b) => {
    if (sortMode.value === 'source') {
      const bySource = jobTrigger(a).localeCompare(jobTrigger(b));
      if (bySource !== 0) return bySource;
      return jobTime(b) - jobTime(a) || b.id.localeCompare(a.id);
    }
    const byTime = jobTime(b) - jobTime(a);
    if (byTime !== 0) return sortMode.value === 'oldest' ? -byTime : byTime;
    return sortMode.value === 'oldest' ? a.id.localeCompare(b.id) : b.id.localeCompare(a.id);
  });
}

function buildJobsUrl() {
  const params = new URLSearchParams();
  if (triggerFilter.value !== 'all') params.set('trigger', triggerFilter.value);
  if (sortMode.value === 'oldest') {
    params.set('sort', 'created_at');
    params.set('order', 'asc');
  } else if (sortMode.value === 'source') {
    params.set('sort', 'trigger');
    params.set('order', 'asc');
  }
  const query = params.toString();
  return query ? `/api/v1/jobs?${query}` : '/api/v1/jobs';
}

async function fetchJobs() {
  loading.value = true;
  error.value = null;
  try {
    const res = await fetch(buildJobsUrl());
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      throw apiError(res.status, data, `ジョブ一覧の取得に失敗しました (${res.status})`, `Failed to load jobs (${res.status})`);
    }
    const loaded: JobItem[] = await res.json();
    jobs.value = sortJobs(loaded.filter(matchesTriggerFilter));
    for (const job of loaded) {
      if (isTerminal(job)) delete cancelRequestedIds.value[job.id];
    }
  } catch (err: any) {
    error.value = errorText(err, 'ジョブ一覧の取得に失敗しました', 'Failed to load jobs');
  } finally {
    loading.value = false;
  }
}

async function loadJobDetails(id: string) {
  if (selectedJobId.value === id) {
    selectedJobId.value = null;
    return;
  }
  selectedJobId.value = id;
  loadingEvents.value[id] = true;
  try {
    const res = await fetch(`/api/v1/jobs/${encodeURIComponent(id)}`);
    if (res.ok) {
      const data = await res.json();
      if (data.events) jobEvents.value[id] = data.events;
      if (data.job) {
        const idx = jobs.value.findIndex((j) => j.id === id);
        if (idx !== -1) jobs.value[idx] = data.job;
      }
    }
  } catch (e) {
    console.error('Failed to load job events', e);
  } finally {
    loadingEvents.value[id] = false;
  }
}

function initSse() {
  try {
    eventSource = new EventSource('/api/v1/jobs/stream');
    eventSource.onmessage = (event) => {
      try {
        const updatedJob: JobItem = JSON.parse(event.data);
        if (matchesTriggerFilter(updatedJob)) {
          const idx = jobs.value.findIndex((j) => j.id === updatedJob.id);
          if (idx !== -1) jobs.value[idx] = updatedJob;
          else jobs.value.unshift(updatedJob);
          jobs.value = sortJobs(jobs.value).slice(0, 100);
        } else {
          jobs.value = jobs.value.filter((j) => j.id !== updatedJob.id);
        }
        if (isTerminal(updatedJob)) delete cancelRequestedIds.value[updatedJob.id];

        if (selectedJobId.value === updatedJob.id) {
          fetch(`/api/v1/jobs/${encodeURIComponent(updatedJob.id)}`)
            .then((r) => r.json())
            .then((d) => {
              if (d.events) jobEvents.value[updatedJob.id] = d.events;
            })
            .catch(() => {});
        }
      } catch (e) {
        console.error('Failed to parse SSE job message', e);
      }
    };
  } catch (e) {
    console.warn('SSE connection failed', e);
  }
}

function statusBadgeClass(status: string) {
  switch (status) {
    case 'running': return 'badge-info';
    case 'succeeded': return 'badge-success';
    case 'failed': return 'badge-danger';
    case 'queued': return 'badge-warning';
    case 'canceled': return 'badge-neutral';
    default: return 'badge-neutral';
  }
}

function statusLabel(status: string) {
  switch (status) {
    case 'running': return tr('実行中');
    case 'succeeded': return tr('成功');
    case 'failed': return tr('失敗');
    case 'queued': return tr('待機中');
    case 'canceled': return tr('取消');
    default: return status;
  }
}

function formatDateTime(iso?: string | null) {
  if (!iso) return '-';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(locale.value === 'ja' ? 'ja-JP' : 'en-US', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' });
}

function extractProgress(event: JobEventItem): number | null {
  if (!event.data_json) return null;
  try {
    const data = JSON.parse(event.data_json);
    if (typeof data.percent === 'number') return data.percent;
  } catch {
    // Ignore non-JSON progress payloads.
  }
  return null;
}

function isTerminal(job: JobItem) {
  return job.status === 'succeeded' || job.status === 'failed' || job.status === 'canceled';
}

const terminalCount = computed(() => jobs.value.filter(isTerminal).length);

const emptyMessage = computed(() => {
  if (triggerFilter.value === 'manual') return tr('手動実行のジョブはありません');
  if (triggerFilter.value === 'automatic') return tr('自動実行のジョブはありません');
  return tr('実行されたジョブはありません');
});

function reloadList() {
  jobs.value = [];
  void fetchJobs();
}

function canCancelJob(job: JobItem) {
  return isOperator.value && !isTerminal(job) && !!job.plugin_id;
}

function isCancelPending(job: JobItem) {
  return cancelRequestedIds.value[job.id] === true;
}

function requestCancelJob(job: JobItem) {
  if (!canCancelJob(job) || cancelingJobId.value) return;
  cancelModalError.value = null;
  cancelTarget.value = job;
}

function closeCancelModal() {
  if (cancelingJobId.value) return;
  cancelTarget.value = null;
  cancelModalError.value = null;
}

async function executeCancel() {
  const job = cancelTarget.value;
  if (!job || !canCancelJob(job)) return;
  cancelingJobId.value = job.id;
  cancelModalError.value = null;
  successMessage.value = null;
  try {
    const res = await fetch(`/api/v1/jobs/${encodeURIComponent(job.id)}/cancel`, {
      method: 'POST',
      credentials: 'include',
    });
    const data = await res.json().catch(() => null);
    if (!res.ok) {
      throw apiError(res.status, data ?? {}, `ジョブの停止に失敗しました (${res.status})`, `Failed to stop the job (${res.status})`);
    }
    if (data?.status === 'canceled') {
      delete cancelRequestedIds.value[job.id];
      successMessage.value = tr('ジョブを停止しました');
      cancelTarget.value = null;
      await fetchJobs();
    } else {
      cancelRequestedIds.value[job.id] = true;
      successMessage.value = tr('停止要求を送信しました。プラグインの終了通知で状態が更新されます');
      cancelTarget.value = null;
    }
  } catch (err: any) {
    cancelModalError.value = errorText(err, 'ジョブの停止に失敗しました', 'Failed to stop the job');
    void fetchJobs();
  } finally {
    cancelingJobId.value = null;
  }
}

function requestDeleteJob(job: JobItem) {
  if (!isAdmin.value || !isTerminal(job)) return;
  deleteModalError.value = null;
  confirmAction.value = { type: 'single', job };
}

function requestClearHistory() {
  if (!isAdmin.value) return;
  deleteModalError.value = null;
  confirmAction.value = { type: 'all', count: terminalCount.value };
}

function closeDeleteModal() {
  if (deletingJobId.value || clearingHistory.value) return;
  confirmAction.value = null;
  deleteModalError.value = null;
}

async function executeDelete() {
  const action = confirmAction.value;
  if (!action || !isAdmin.value) return;
  deleteModalError.value = '';
  successMessage.value = null;

  if (action.type === 'single') deletingJobId.value = action.job.id;
  else clearingHistory.value = true;

  try {
    if (action.type === 'single') {
      const res = await fetch(`/api/v1/jobs/${encodeURIComponent(action.job.id)}`, {
        method: 'DELETE',
        credentials: 'include',
      });
      if (!res.ok) {
        const data = await res.json().catch(() => null);
        throw apiError(res.status, data ?? {}, `ジョブ履歴の削除に失敗しました (${res.status})`, `Failed to delete job history (${res.status})`);
      }
      jobs.value = jobs.value.filter((j) => j.id !== action.job.id);
      delete jobEvents.value[action.job.id];
      if (selectedJobId.value === action.job.id) selectedJobId.value = null;
      successMessage.value = tr('ジョブ履歴を削除しました');
    } else {
      const res = await fetch('/api/v1/jobs', {
        method: 'DELETE',
        credentials: 'include',
      });
      const data = await res.json().catch(() => null);
      if (!res.ok) {
        throw apiError(res.status, data ?? {}, `ジョブ履歴の削除に失敗しました (${res.status})`, `Failed to delete job history (${res.status})`);
      }
      await fetchJobs();
      const deleted = data?.deleted ?? 0;
      const skipped = data?.skipped ?? 0;
      successMessage.value = skipped > 0
        ? tr('{0} 件を削除しました。{1} 件は実行中・待機中または通知待ちのため残しました', { 0: (deleted), 1: (skipped) })
        : tr('{0} 件の終了済み履歴を削除しました', { 0: (deleted) });
    }
    confirmAction.value = null;
    deleteModalError.value = null;
  } catch (err: any) {
    deleteModalError.value = errorText(err, 'ジョブ履歴の削除に失敗しました', 'Failed to delete job history');
  } finally {
    deletingJobId.value = null;
    clearingHistory.value = false;
  }
}

onMounted(async () => {
  await fetchJobs();
  initSse();
  pollInterval = setInterval(fetchJobs, 2000);
});

onUnmounted(() => {
  if (pollInterval) clearInterval(pollInterval);
  if (eventSource) {
    eventSource.close();
    eventSource = null;
  }
});
</script>

<template>
  <AppShell>
    <div class="page jobs-page">
      <PageHeader :title="tr('ジョブ')" :description="tr('プラグインとリソース操作の実行履歴')">
        <template #actions>
          <router-link to="/" class="btn btn-secondary btn-sm" id="btn-back-dashboard">{{ tr('概要に戻る') }}</router-link>
          <button
            v-if="isAdmin"
            class="btn btn-secondary btn-sm"
            :disabled="clearingHistory"
            id="btn-clear-job-history"
            @click="requestClearHistory"
          >
            <AppIcon name="trash" :size="14" />
            {{ tr('終了済み履歴を削除') }}
          </button>
          <button class="btn btn-secondary btn-sm" :disabled="loading" id="btn-refresh-jobs" @click="fetchJobs">
            <AppIcon name="refresh" :size="14" />
            {{ tr('更新') }}
          </button>
        </template>
      </PageHeader>

      <div v-if="error" class="alert alert-error" role="alert">
        <AppIcon name="warning" :size="16" />
        <span>{{ error }}</span>
      </div>

      <div v-if="successMessage" class="alert alert-success" role="status" id="jobs-success-notice">
        <AppIcon name="check" :size="16" />
        <span>{{ successMessage }}</span>
      </div>

      <section class="jobs-summary" :aria-label="tr('ジョブ集計')">
        <div class="summary-item">
          <span class="summary-label">{{ tr('実行中') }}</span>
          <span class="summary-value">{{ counts.running }}</span>
        </div>
        <div class="summary-item">
          <span class="summary-label">{{ tr('待機中') }}</span>
          <span class="summary-value">{{ counts.queued }}</span>
        </div>
        <div class="summary-item">
          <span class="summary-label">{{ tr('成功') }}</span>
          <span class="summary-value">{{ counts.succeeded }}</span>
        </div>
        <div class="summary-item" :class="{ 'has-failures': counts.failed > 0 }">
          <span class="summary-label">{{ tr('失敗') }}</span>
          <span class="summary-value">{{ counts.failed }}</span>
        </div>
      </section>

      <section class="jobs-toolbar" :aria-label="tr('ジョブの絞り込みと並び替え')">
        <div class="filter-field">
          <label for="job-trigger-filter">{{ tr('実行元') }}</label>
          <select id="job-trigger-filter" v-model="triggerFilter" class="input" data-test="job-trigger-filter" @change="reloadList">
            <option value="all">{{ tr('すべて') }}</option>
            <option value="manual">{{ tr('手動') }}</option>
            <option value="automatic">{{ tr('自動') }}</option>
          </select>
        </div>
        <div class="filter-field">
          <label for="job-sort">{{ tr('並び順') }}</label>
          <select id="job-sort" v-model="sortMode" class="input" data-test="job-sort" @change="reloadList">
            <option value="newest">{{ tr('新しい順') }}</option>
            <option value="oldest">{{ tr('古い順') }}</option>
            <option value="source">{{ tr('実行元順') }}</option>
          </select>
        </div>
      </section>

      <div v-if="loading && !jobs.length" class="state-box">
        <div class="spinner"></div>
        <p>{{ tr('ジョブを読み込み中...') }}</p>
      </div>

      <div v-else-if="!jobs.length" class="state-box" id="empty-jobs">
        <AppIcon name="file" :size="24" />
        <p>{{ emptyMessage }}</p>
      </div>

      <div v-else class="jobs-list" id="jobs-list">
        <div
          v-for="job in jobs"
          :key="job.id"
          class="job-card"
          :id="`job-card-${job.id}`"
          role="button"
          tabindex="0"
          :aria-expanded="selectedJobId === job.id"
          @click="loadJobDetails(job.id)"
          @keydown.enter="loadJobDetails(job.id)"
          @keydown.space.prevent="loadJobDetails(job.id)"
        >
          <div class="job-row">
            <span class="expand-mark" :class="{ open: selectedJobId === job.id }">
              <AppIcon name="chevron-right" :size="15" />
            </span>
            <div class="job-main-info">
              <span class="job-kind">{{ job.kind }}</span>
              <span
                class="job-trigger"
                :class="`job-trigger-${jobTrigger(job)}`"
                data-test="job-trigger"
              >{{ jobTrigger(job) === 'automatic' ? tr('自動') : tr('手動') }}</span>
              <span v-if="job.plugin_id" class="job-plugin-tag">{{ job.plugin_id }}</span>
              <span class="job-id">#{{ job.id }}</span>
            </div>

            <div class="job-meta-group">
              <span class="job-time" :title="job.created_at">{{ formatDateTime(job.created_at) }}</span>
              <button
                v-if="canCancelJob(job)"
                type="button"
                class="btn btn-secondary btn-xs job-stop-btn"
                :id="`btn-stop-job-${job.id}`"
                :disabled="cancelingJobId === job.id || isCancelPending(job)"
                :title="isCancelPending(job) ? tr('プラグインからの終了通知を待っています') : tr('ジョブ #{0} を停止', { 0: (job.id) })"
                @click.stop="requestCancelJob(job)"
                @keydown.stop
              >
                <AppIcon name="stop" :size="12" />
                {{  cancelingJobId === job.id ? tr('送信中...') : isCancelPending(job) ? tr('停止要求済み') : tr('停止')  }}
              </button>
              <button
                v-if="isAdmin && isTerminal(job)"
                type="button"
                class="btn btn-secondary btn-xs job-delete-btn"
                :id="`btn-delete-job-${job.id}`"
                :disabled="deletingJobId === job.id"
                :title="tr('ジョブ #{0} の履歴を削除', { 0: (job.id) })"
                @click.stop="requestDeleteJob(job)"
                @keydown.stop
              >
                <AppIcon name="trash" :size="13" />
                {{ tr('削除') }}
              </button>
              <span
                class="badge job-status"
                :class="statusBadgeClass(job.status)"
                :id="`job-status-${job.id}`"
                data-test="job-status"
              >
                {{ statusLabel(job.status) }} {{ job.status.toUpperCase() }}
              </span>
            </div>
          </div>

          <div v-if="job.error" class="job-error-line">{{ job.error }}</div>

          <div v-if="selectedJobId === job.id" class="job-details-panel" id="job-events-panel" @click.stop>
            <div v-if="loadingEvents[job.id]" class="panel-note">{{ tr('イベント履歴を読み込み中...') }}</div>
            <div v-else-if="!jobEvents[job.id]?.length" class="panel-note">{{ tr('記録されたイベントはありません') }}</div>
            <div v-else class="events-log-list">
              <div
                v-for="evt in jobEvents[job.id]"
                :key="evt.seq"
                class="event-log-item"
                data-test="job-event"
              >
                <span class="event-seq">#{{ evt.seq }}</span>
                <span class="event-time">{{ formatDateTime(evt.ts) }}</span>
                <span class="event-level" :class="`level-${evt.level}`">{{ evt.level }}</span>
                <span class="event-msg" data-test="job-event-msg">{{ evt.message }}</span>
                <span
                  v-if="extractProgress(evt) !== null"
                  class="progress-badge"
                  data-test="job-progress"
                >
                  {{ extractProgress(evt) }}%
                </span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <div
      v-if="cancelTarget"
      class="modal-backdrop"
      role="presentation"
      @click.self="closeCancelModal"
    >
      <div class="modal-dialog" role="dialog" aria-modal="true" aria-labelledby="job-stop-modal-title" id="job-stop-modal">
        <div class="modal-header">
          <div>
            <h3 class="modal-title" id="job-stop-modal-title">{{ tr('ジョブを停止') }}</h3>
            <div class="modal-subtitle">{{ tr('プラグインの実行を中断します') }}</div>
          </div>
          <button class="btn-close" type="button" :aria-label="tr('閉じる')" :disabled="cancelingJobId === cancelTarget.id" @click="closeCancelModal">
            <AppIcon name="x" :size="18" />
          </button>
        </div>

        <div class="modal-body">
          <p class="confirm-message">
            {{ tr('ジョブ {0}（#{1}）に停止を要求します。処理中の変換は区切りのよい時点で中断され、作成中の一時ファイルは削除されます。既存の出力ファイルや、すでに完了した処理は取り消されません。', { 0: cancelTarget.kind, 1: cancelTarget.id }) }}
          </p>
          <div v-if="cancelModalError" class="alert alert-error" role="alert">
            <AppIcon name="warning" :size="16" />
            <span>{{ cancelModalError }}</span>
          </div>
        </div>

        <div class="modal-footer">
          <button
            type="button"
            class="btn btn-secondary"
            id="btn-cancel-job-stop"
            :disabled="cancelingJobId === cancelTarget.id"
            @click="closeCancelModal"
          >
            {{ tr('キャンセル') }}
          </button>
          <button
            type="button"
            class="btn btn-danger"
            id="btn-confirm-job-stop"
            :disabled="cancelingJobId === cancelTarget.id"
            @click="executeCancel"
          >
            <AppIcon name="stop" :size="13" />
            {{  cancelingJobId === cancelTarget.id ? tr('送信中...') : tr('停止する')  }}
          </button>
        </div>
      </div>
    </div>

    <div
      v-if="confirmAction"
      class="modal-backdrop"
      role="presentation"
      @click.self="closeDeleteModal"
    >
      <div class="modal-dialog" role="dialog" aria-modal="true" aria-labelledby="job-delete-modal-title" id="job-delete-modal">
        <div class="modal-header">
          <div>
            <h3 class="modal-title" id="job-delete-modal-title">
              {{  confirmAction.type === 'single' ? tr('ジョブ履歴を削除') : tr('終了済み履歴を削除')  }}
            </h3>
            <div class="modal-subtitle">{{ tr('この操作は元に戻せません') }}</div>
          </div>
          <button class="btn-close" type="button" :aria-label="tr('閉じる')" :disabled="!!deletingJobId || clearingHistory" @click="closeDeleteModal">
            <AppIcon name="x" :size="18" />
          </button>
        </div>

        <div class="modal-body">
          <p v-if="confirmAction.type === 'single'" class="confirm-message">
            {{ tr('ジョブ {0}（#{1}）の履歴とイベントを削除します。監査ログは保持されます。', { 0: confirmAction.job.kind, 1: confirmAction.job.id }) }}
          </p>
          <p v-else class="confirm-message">
            {{ tr('終了済みのジョブ履歴を削除します。実行中・待機中のジョブと、通知の送信待ちのジョブは残します。監査ログは保持されます。') }}
          </p>
          <div v-if="deleteModalError" class="alert alert-error" role="alert">
            <AppIcon name="warning" :size="16" />
            <span>{{ deleteModalError }}</span>
          </div>
        </div>

        <div class="modal-footer">
          <button
            type="button"
            class="btn btn-secondary"
            id="btn-cancel-job-delete"
            :disabled="!!deletingJobId || clearingHistory"
            @click="closeDeleteModal"
          >
            {{ tr('キャンセル') }}
          </button>
          <button
            type="button"
            class="btn btn-danger"
            id="btn-confirm-job-delete"
            :disabled="!!deletingJobId || clearingHistory"
            @click="executeDelete"
          >
            <AppIcon name="trash" :size="14" />
            {{  deletingJobId || clearingHistory ? tr('削除中...') : tr('削除する')  }}
          </button>
        </div>
      </div>
    </div>
  </AppShell>
</template>

<style scoped>
.jobs-page {
  max-width: 1120px;
}

.jobs-summary {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  overflow: hidden;
}

.summary-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 12px 16px;
  border-right: 1px solid var(--mop-border);
}

.summary-item:last-child {
  border-right: none;
}

.summary-label {
  font-size: 11.5px;
  color: var(--mop-text-muted);
}

.summary-value {
  font-family: var(--font-mono);
  font-size: 19px;
  font-weight: 700;
}

.summary-item.has-failures .summary-value {
  color: var(--mop-danger);
}

.jobs-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: flex-end;
  gap: 12px;
}

.filter-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 148px;
}

.filter-field label {
  font-size: 11.5px;
  color: var(--mop-text-muted);
}

.job-trigger {
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-sm);
  padding: 1px 6px;
  font-size: 11px;
  color: var(--mop-text-muted);
  background: var(--mop-surface-raised);
}

.job-trigger-automatic {
  border-color: var(--mop-info);
  color: var(--mop-info);
  background: var(--mop-info-soft, var(--mop-surface-raised));
}

.state-box {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding: 56px 20px;
  color: var(--mop-text-muted);
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  font-size: 13px;
}

.jobs-list {
  display: flex;
  flex-direction: column;
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  overflow: hidden;
}

.job-card {
  border-bottom: 1px solid var(--mop-border);
  cursor: pointer;
}

.job-card:last-child {
  border-bottom: none;
}

.job-card:hover {
  background: var(--mop-surface-hover);
}

.job-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 14px;
}

.expand-mark {
  display: inline-flex;
  color: var(--mop-text-dim);
  transition: transform var(--mop-duration) ease;
}

.expand-mark.open {
  transform: rotate(90deg);
}

.job-main-info {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  min-width: 0;
  flex: 1;
}

.job-kind {
  font-size: 13.5px;
  font-weight: 650;
}

.job-plugin-tag {
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border);
  color: var(--mop-text-muted);
  border-radius: var(--mop-radius-sm);
  padding: 1px 6px;
  font-size: 11px;
  font-family: var(--font-mono);
}

.job-id {
  font-size: 11px;
  color: var(--mop-text-dim);
  font-family: var(--font-mono);
}

.job-meta-group {
  display: flex;
  align-items: center;
  gap: 12px;
  flex-shrink: 0;
}

.job-time {
  font-size: 11.5px;
  color: var(--mop-text-muted);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}

.job-status {
  white-space: nowrap;
}

.job-error-line {
  padding: 0 14px 10px 39px;
  font-size: 12px;
  color: var(--mop-danger);
  overflow-wrap: anywhere;
}

.job-details-panel {
  padding: 4px 14px 14px 39px;
  cursor: default;
}

.panel-note {
  font-size: 12px;
  color: var(--mop-text-muted);
  padding: 8px 0;
}

.events-log-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-family: var(--font-mono);
  font-size: 11.5px;
  background: var(--mop-bg);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  padding: 8px;
  max-height: 360px;
  overflow-y: auto;
}

.event-log-item {
  display: flex;
  align-items: baseline;
  gap: 8px;
  padding: 3px 4px;
}

.event-seq {
  color: var(--mop-text-dim);
  flex-shrink: 0;
}

.event-time {
  color: var(--mop-text-dim);
  flex-shrink: 0;
  white-space: nowrap;
}

.event-level {
  text-transform: uppercase;
  font-size: 10px;
  font-weight: 600;
  padding: 1px 4px;
  border-radius: var(--mop-radius-sm);
  background: var(--mop-surface-raised);
  color: var(--mop-text-muted);
  flex-shrink: 0;
}

.event-level.level-error {
  background: var(--mop-danger-soft);
  color: var(--mop-danger);
}

.event-level.level-warn,
.event-level.level-warning {
  background: var(--mop-warning-soft);
  color: var(--mop-warning);
}

.event-msg {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
  font-family: var(--font-sans);
  font-size: 12px;
}

.progress-badge {
  background: var(--mop-success-soft);
  color: var(--mop-success);
  padding: 1px 5px;
  border-radius: var(--mop-radius-sm);
  font-weight: 600;
  flex-shrink: 0;
}

.job-stop-btn,
.job-delete-btn {
  gap: 4px;
  color: var(--mop-text-muted);
}

.job-stop-btn:hover:not(:disabled) {
  color: var(--mop-danger);
  border-color: var(--mop-danger);
}

.job-delete-btn:hover:not(:disabled) {
  color: var(--mop-danger);
  border-color: var(--mop-danger);
}

.confirm-message {
  margin: 0;
  font-size: 13.5px;
  line-height: 1.65;
  overflow-wrap: anywhere;
}

.confirm-message code {
  font-family: var(--font-mono);
  font-size: 12px;
}

@media (max-width: 700px) {
  .jobs-summary {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }

  .summary-item:nth-child(2) {
    border-right: none;
  }

  .summary-item:nth-child(-n + 2) {
    border-bottom: 1px solid var(--mop-border);
  }

  .job-row {
    flex-wrap: wrap;
  }

  .job-meta-group {
    width: 100%;
    padding-left: 25px;
    justify-content: space-between;
  }

  .job-details-panel {
    padding-left: 14px;
  }

  .job-error-line {
    padding-left: 14px;
  }
}
</style>
