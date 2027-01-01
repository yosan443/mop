<script setup lang="ts">
import { locale, t, tr } from '../i18n';
import { apiError, errorText } from '../apiError';
import { computed, onMounted, onUnmounted, ref } from 'vue';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';

interface BackupItem {
  filename: string;
  size_bytes: number;
  created_at: string;
}

interface JobDetail {
  job: {
    id: string;
    kind: string;
    status: string;
    error?: string | null;
  };
  events?: Array<{ message?: string; level?: string }>;
}

const backups = ref<BackupItem[]>([]);
const loading = ref(true);
const creating = ref(false);
const errorMessage = ref('');
const successMessage = ref('');
const activeJobId = ref<string | null>(null);
const activeJobStatus = ref<string>('');
let pollTimer: number | null = null;

const isJobTerminal = (status: string) =>
  status === 'succeeded' || status === 'failed' || status === 'canceled' || status === 'cancelled';

const statusLabel = (status: string) => {
  switch (status) {
    case 'queued':
      return tr('待機中');
    case 'running':
      return tr('実行中');
    case 'succeeded':
      return tr('成功');
    case 'failed':
      return tr('失敗');
    case 'canceled':
    case 'cancelled':
      return tr('キャンセル');
    default:
      return status;
  }
};

const activeJobLabel = computed(() => statusLabel(activeJobStatus.value));

function formatSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return '-';
  if (bytes < 1024) return `${bytes} B`;
  const units = ['KiB', 'MiB', 'GiB', 'TiB'];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 ? 1 : 2)} ${units[unit]}`;
}

function formatDate(iso: string): string {
  if (!iso) return '-';
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return new Intl.DateTimeFormat(locale.value === 'ja' ? 'ja-JP' : 'en-US', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  }).format(date);
}

async function loadBackups() {
  loading.value = true;
  errorMessage.value = '';
  try {
    const res = await fetch('/api/v1/backups');
    const data = await res.json();
    if (!res.ok) throw apiError(res.status, data, 'バックアップ一覧の取得に失敗しました', 'Failed to load backups');
    backups.value = Array.isArray(data.backups) ? data.backups : [];
  } catch (err: any) {
    errorMessage.value = errorText(err, 'バックアップ一覧の取得に失敗しました', 'Failed to load backups');
  } finally {
    loading.value = false;
  }
}

async function pollJob(jobId: string) {
  if (pollTimer !== null) {
    window.clearTimeout(pollTimer);
    pollTimer = null;
  }
  try {
    const res = await fetch(`/api/v1/jobs/${encodeURIComponent(jobId)}`);
    const data = await res.json();
    if (!res.ok) throw apiError(res.status, data, 'ジョブ状態の取得に失敗しました', 'Failed to load job status');
    const detail = data as JobDetail;
    const status = detail.job?.status ?? '';
    activeJobStatus.value = status;
    if (isJobTerminal(status)) {
      creating.value = false;
      activeJobId.value = null;
      if (status === 'succeeded') {
        successMessage.value = tr('バックアップを作成しました。一覧を更新しました。');
        await loadBackups();
      } else if (status === 'failed') {
        errorMessage.value = tr('バックアップ作成に失敗しました: {0}', { 0: (detail.job?.error ?? t('詳細不明', 'Unknown')) });
      } else {
        successMessage.value = tr('バックアップ作成ジョブが終了しました。');
        await loadBackups();
      }
      return;
    }
    pollTimer = window.setTimeout(() => {
      if (activeJobId.value === jobId) void pollJob(jobId);
    }, 1000);
  } catch (err: any) {
    creating.value = false;
    activeJobId.value = null;
    errorMessage.value = errorText(err, 'バックアップ作成ジョブの監視に失敗しました', 'Failed to monitor the backup job');
  }
}

async function createBackup() {
  if (creating.value) return;
  creating.value = true;
  errorMessage.value = '';
  successMessage.value = '';
  activeJobStatus.value = 'queued';
  try {
    const res = await fetch('/api/v1/backups', { method: 'POST' });
    const data = await res.json();
    if (!res.ok) throw apiError(res.status, data, 'バックアップ作成の開始に失敗しました', 'Failed to start backup creation');
    const jobId = data.job_id;
    if (!jobId) throw new Error(tr('ジョブ ID が返されませんでした'));
    activeJobId.value = jobId;
    activeJobStatus.value = data.status || 'queued';
    await pollJob(jobId);
  } catch (err: any) {
    creating.value = false;
    activeJobId.value = null;
    errorMessage.value = errorText(err, 'バックアップ作成の開始に失敗しました', 'Failed to start backup creation');
  }
}

onMounted(loadBackups);

onUnmounted(() => {
  if (pollTimer !== null) {
    window.clearTimeout(pollTimer);
    pollTimer = null;
  }
});
</script>

<template>
  <AppShell>
    <div class="page backup-page" id="backup-page">
      <PageHeader
        :title="tr('バックアップ')"
        :description="tr('設定・データベースの暗号化されていないスナップショットを作成します。秘密情報は含まれません')"
      />

      <div v-if="errorMessage" class="banner banner-error" role="alert">
        <AppIcon name="warning" :size="17" />
        <span>{{ errorMessage }}</span>
      </div>

      <div v-if="successMessage" class="banner banner-success" role="status">
        <AppIcon name="check" :size="17" />
        <span>{{ successMessage }}</span>
      </div>

      <div class="backup-actions">
        <button
          type="button"
          class="btn btn-primary"
          :disabled="creating || loading"
          id="btn-create-backup"
          @click="createBackup"
        >
          <AppIcon name="backup" :size="15" />
          {{  creating ? tr('バックアップを作成中...') : tr('バックアップを作成')  }}
        </button>
        <button
          type="button"
          class="btn btn-secondary"
          :disabled="loading || creating"
          id="btn-refresh-backups"
          @click="loadBackups"
        >
          <AppIcon name="refresh" :size="15" />
          {{ tr('再読み込み') }}
        </button>
        <div v-if="creating" class="job-status" id="backup-status" role="status">
          <span class="spinner small"></span>
          <span>{{ tr('ジョブ:') }} {{  activeJobLabel  }} ({{  activeJobId  }})</span>
        </div>
      </div>

      <section class="backup-list-section">
        <h2>{{ tr('保存済みバックアップ') }}</h2>
        <div v-if="loading" class="state-box">
          <div class="spinner"></div>
          <p>{{ tr('バックアップ一覧を読み込み中...') }}</p>
        </div>
        <div v-else-if="backups.length === 0" class="empty-state" id="empty-backups">
          <p>{{ tr('保存済みのバックアップはありません。') }}</p>
        </div>
        <div v-else class="table-wrap">
          <table class="data-table" id="backups-table">
            <thead>
              <tr>
                <th>{{ tr('ファイル名') }}</th>
                <th class="num">{{ tr('サイズ') }}</th>
                <th>{{ tr('作成日時') }}</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="item in backups" :key="item.filename" :id="`backup-row-${item.filename}`">
                <td class="mono filename">{{ item.filename }}</td>
                <td class="num mono">{{ formatSize(item.size_bytes) }}</td>
                <td class="date">{{ formatDate(item.created_at) }}</td>
              </tr>
            </tbody>
          </table>
        </div>
      </section>

      <section class="restore-section" id="restore-procedure">
        <h2>{{ tr('リストア') }}</h2>
        <p class="restore-lead">
          {{ tr('リストアは安全のためオンラインでは実行できません。メンテナンスモードでサービスを停止し、CLI から実行してください。') }}
        </p>
        <ol class="restore-steps">
          <li>
            <span>{{ tr('mop サービスを停止する') }}</span>
            <code>sudo systemctl stop mop.service</code>
          </li>
          <li>
            <span>{{ tr('バックアップファイルを指定してリストアする') }}</span>
            <code>sudo mop restore /var/lib/mop/backups/&lt;backup.tar.zst&gt;</code>
          </li>
          <li>
            <span>{{ tr('mop サービスを起動する') }}</span>
            <code>sudo systemctl start mop.service</code>
          </li>
        </ol>
        <p class="restore-note">
          {{ tr('リストア前に現在の設定ファイルとデータベースを退避してください。対象ファイル名は上の一覧から確認できます。') }}
        </p>
      </section>
    </div>
  </AppShell>
</template>

<style scoped>
.backup-page {
  max-width: 1040px;
}

.backup-actions {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.job-status {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-size: 12px;
  color: var(--mop-text-muted);
}

.spinner.small {
  width: 14px;
  height: 14px;
  border-width: 2px;
}

.backup-list-section,
.restore-section {
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  padding: 18px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.backup-list-section h2,
.restore-section h2 {
  font-size: 14px;
  font-weight: 650;
  margin: 0;
  padding-bottom: 10px;
  border-bottom: 1px solid var(--mop-border);
}

.state-box {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
  padding: 40px 16px;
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

.empty-state {
  padding: 28px 12px;
  text-align: center;
  color: var(--mop-text-muted);
  font-size: 13px;
}

.empty-state p {
  margin: 0;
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
  padding: 9px 12px;
  border-bottom: 1px solid var(--mop-border);
  vertical-align: middle;
}

.data-table th.num,
.data-table td.num {
  text-align: right;
  white-space: nowrap;
}

.data-table td.date {
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.data-table tbody tr:hover td {
  background: var(--mop-surface-hover);
}

.data-table tr:last-child td {
  border-bottom: none;
}

.filename {
  overflow-wrap: anywhere;
}

.restore-lead {
  margin: 0;
  font-size: 12.5px;
  color: var(--mop-text-muted);
  line-height: 1.6;
}

.restore-steps {
  margin: 0;
  padding-left: 20px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.restore-steps li {
  display: flex;
  flex-direction: column;
  gap: 5px;
  font-size: 12.5px;
  color: var(--mop-text);
}

.restore-steps code {
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-sm);
  padding: 6px 8px;
  font-family: var(--font-mono);
  font-size: 11.5px;
  overflow-wrap: anywhere;
}

.restore-note {
  margin: 0;
  font-size: 11.5px;
  color: var(--mop-text-dim);
  line-height: 1.6;
}
</style>
