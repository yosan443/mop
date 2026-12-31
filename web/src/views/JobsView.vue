<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';

export interface JobItem {
  id: string;
  kind: string;
  plugin_id?: string | null;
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

const jobs = ref<JobItem[]>([]);
const loading = ref(false);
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

async function fetchJobs() {
  loading.value = true;
  error.value = null;
  try {
    const res = await fetch('/api/v1/jobs');
    if (!res.ok) throw new Error(`ジョブ一覧の取得に失敗しました (${res.status})`);
    jobs.value = await res.json();
  } catch (err: any) {
    error.value = err.message || 'ジョブ一覧の取得に失敗しました';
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
        const idx = jobs.value.findIndex((j) => j.id === updatedJob.id);
        if (idx !== -1) jobs.value[idx] = updatedJob;
        else jobs.value.unshift(updatedJob);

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
    case 'running': return '実行中';
    case 'succeeded': return '成功';
    case 'failed': return '失敗';
    case 'queued': return '待機中';
    case 'canceled': return '取消';
    default: return status;
  }
}

function formatDateTime(iso?: string | null) {
  if (!iso) return '-';
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString('ja-JP', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', second: '2-digit' });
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
      <PageHeader title="ジョブ" description="プラグインとリソース操作の実行履歴">
        <template #actions>
          <router-link to="/" class="btn btn-secondary btn-sm" id="btn-back-dashboard">概要に戻る</router-link>
          <button class="btn btn-secondary btn-sm" :disabled="loading" id="btn-refresh-jobs" @click="fetchJobs">
            <AppIcon name="refresh" :size="14" />
            更新
          </button>
        </template>
      </PageHeader>

      <div v-if="error" class="alert alert-error" role="alert">
        <AppIcon name="warning" :size="16" />
        <span>{{ error }}</span>
      </div>

      <section class="jobs-summary" aria-label="ジョブ集計">
        <div class="summary-item">
          <span class="summary-label">実行中</span>
          <span class="summary-value">{{ counts.running }}</span>
        </div>
        <div class="summary-item">
          <span class="summary-label">待機中</span>
          <span class="summary-value">{{ counts.queued }}</span>
        </div>
        <div class="summary-item">
          <span class="summary-label">成功</span>
          <span class="summary-value">{{ counts.succeeded }}</span>
        </div>
        <div class="summary-item" :class="{ 'has-failures': counts.failed > 0 }">
          <span class="summary-label">失敗</span>
          <span class="summary-value">{{ counts.failed }}</span>
        </div>
      </section>

      <div v-if="loading && !jobs.length" class="state-box">
        <div class="spinner"></div>
        <p>ジョブを読み込み中...</p>
      </div>

      <div v-else-if="!jobs.length" class="state-box" id="empty-jobs">
        <AppIcon name="file" :size="24" />
        <p>実行されたジョブはありません</p>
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
              <span v-if="job.plugin_id" class="job-plugin-tag">{{ job.plugin_id }}</span>
              <span class="job-id">#{{ job.id }}</span>
            </div>

            <div class="job-meta-group">
              <span class="job-time" :title="job.created_at">{{ formatDateTime(job.created_at) }}</span>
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
            <div v-if="loadingEvents[job.id]" class="panel-note">イベント履歴を読み込み中...</div>
            <div v-else-if="!jobEvents[job.id]?.length" class="panel-note">記録されたイベントはありません</div>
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
