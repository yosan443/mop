<script setup lang="ts">
import { tr } from '../i18n';
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from 'vue';
import AppIcon from './AppIcon.vue';

export interface LogLine {
  ts: string;
  stream: string;
  line: string;
}

const props = defineProps<{
  resourceId: string;
}>();

const logs = ref<LogLine[]>([]);
const autoScroll = ref(true);
const levelFilter = ref<'ALL' | 'INFO' | 'WARN' | 'ERROR'>('ALL');
const searchQuery = ref('');
const logContainer = ref<HTMLElement | null>(null);
const isConnected = ref(false);
const maxRenderedLines = ref(1000);
let eventSource: EventSource | null = null;
let lastLogTimestamp: string | null = null;

const filteredLogs = computed(() => {
  return logs.value.filter((item) => {
    if (levelFilter.value !== 'ALL') {
      const upper = item.line.toUpperCase();
      if (!upper.includes(`[${levelFilter.value}]`) && !upper.includes(levelFilter.value)) {
        return false;
      }
    }
    if (searchQuery.value.trim() !== '') {
      const query = searchQuery.value.toLowerCase();
      if (!item.line.toLowerCase().includes(query)) return false;
    }
    return true;
  });
});

const displayedLogs = computed(() => {
  const filtered = filteredLogs.value;
  if (filtered.length <= maxRenderedLines.value) return filtered;
  return filtered.slice(filtered.length - maxRenderedLines.value);
});

async function fetchInitialLogs() {
  try {
    const res = await fetch(`/api/v1/resources/${encodeURIComponent(props.resourceId)}/logs?tail=500`, {
      credentials: 'include',
    });
    if (res.ok) {
      const initial: LogLine[] = await res.json();
      logs.value = initial;
      if (initial.length > 0) {
        lastLogTimestamp = initial[initial.length - 1].ts;
      }
      scrollToBottom();
    }
  } catch (err) {
    console.error('Failed to load initial logs:', err);
  }
}

function connectLogStream() {
  if (eventSource) eventSource.close();

  let url = `/api/v1/resources/${encodeURIComponent(props.resourceId)}/logs/stream`;
  if (lastLogTimestamp) {
    url += `?since=${encodeURIComponent(lastLogTimestamp)}`;
  }
  eventSource = new EventSource(url);

  eventSource.onopen = () => {
    isConnected.value = true;
  };

  eventSource.onmessage = (e) => {
    try {
      const logLine: LogLine = JSON.parse(e.data);
      logs.value.push(logLine);
      lastLogTimestamp = logLine.ts;
      if (logs.value.length > 5000) logs.value.shift();
      if (autoScroll.value) scrollToBottom();
    } catch (err) {
      console.error('Failed to parse log line:', err);
    }
  };

  eventSource.onerror = () => {
    isConnected.value = false;
  };
}

function scrollToBottom() {
  nextTick(() => {
    if (logContainer.value) {
      logContainer.value.scrollTop = logContainer.value.scrollHeight;
    }
  });
}

function handleScroll() {
  if (!logContainer.value) return;
  const { scrollTop, scrollHeight, clientHeight } = logContainer.value;
  autoScroll.value = scrollHeight - scrollTop - clientHeight < 40;
}

function downloadLogs() {
  const content = filteredLogs.value.map((l) => `[${l.ts}] [${l.stream}] ${l.line}`).join('\n');
  const blob = new Blob([content], { type: 'text/plain;charset=utf-8' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = `${props.resourceId.replace(/[:/]/g, '_')}_logs.txt`;
  a.click();
  URL.revokeObjectURL(url);
}

function clearLogs() {
  logs.value = [];
}

onMounted(() => {
  fetchInitialLogs();
  connectLogStream();
});

onUnmounted(() => {
  if (eventSource) {
    eventSource.close();
    eventSource = null;
  }
});

watch(
  () => props.resourceId,
  () => {
    logs.value = [];
    lastLogTimestamp = null;
    fetchInitialLogs();
    connectLogStream();
  }
);
</script>

<template>
  <div class="log-viewer-card">
    <div class="log-toolbar">
      <div class="toolbar-left">
        <div class="connection-badge" :class="isConnected ? 'connected' : 'disconnected'">
          <span class="dot"></span>
          {{ isConnected ? 'LIVE STREAM' : 'DISCONNECTED' }}
        </div>
        <span class="log-count">{{  filteredLogs.length  }} {{ tr('行') }}</span>
        <span class="ring-buffer-notice">{{ tr('保持は最大 5000 行') }}</span>
      </div>

      <div class="toolbar-right">
        <div class="search-box">
          <AppIcon name="search" :size="14" />
          <input
            v-model="searchQuery"
            type="search"
            class="input search-input"
            :placeholder="tr('ログを検索')"
            :aria-label="tr('ログを検索')"
            id="log-search-input"
          />
        </div>

        <select v-model="levelFilter" class="input level-select" id="log-level-select" :aria-label="tr('ログレベル')">
          <option value="ALL">{{ tr('すべて') }}</option>
          <option value="INFO">INFO</option>
          <option value="WARN">WARN</option>
          <option value="ERROR">ERROR</option>
        </select>

        <button
          class="btn btn-sm"
          :class="autoScroll ? 'btn-primary' : 'btn-secondary'"
          id="btn-toggle-autoscroll"
          @click="autoScroll = !autoScroll; if (autoScroll) scrollToBottom();"
          :title="tr('自動スクロール追従')"
        >
          {{ tr('自動スクロール:') }} {{  autoScroll ? 'ON' : 'OFF'  }}
        </button>

        <button
          class="btn btn-sm btn-secondary"
          id="btn-download-logs"
          @click="downloadLogs"
          :title="tr('表示中のログをダウンロード')"
        >
          <AppIcon name="download" :size="14" />
          {{ tr('保存') }}
        </button>

        <button
          class="btn btn-sm btn-secondary"
          id="btn-clear-logs"
          @click="clearLogs"
          :title="tr('画面のログをクリア')"
        >
          <AppIcon name="trash" :size="14" />
          {{ tr('クリア') }}
        </button>
      </div>
    </div>

    <div
      ref="logContainer"
      class="terminal-container"
      id="log-terminal-container"
      @scroll="handleScroll"
    >
      <div v-if="filteredLogs.length === 0" class="empty-logs">
        {{ tr('表示できるログがありません') }}
      </div>
      <div
        v-for="(item, idx) in displayedLogs"
        :key="idx"
        class="log-row"
        :class="`stream-${item.stream}`"
      >
        <span class="log-ts">{{ item.ts.substring(11, 19) }}</span>
        <span class="log-stream">[{{ item.stream }}]</span>
        <span class="log-text">{{ item.line }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.log-viewer-card {
  display: flex;
  flex-direction: column;
  height: 540px;
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  overflow: hidden;
}

.log-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 10px 14px;
  background: var(--mop-surface-raised);
  border-bottom: 1px solid var(--mop-border);
  gap: 10px;
  flex-wrap: wrap;
}

.toolbar-left {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.toolbar-right {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.connection-badge {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 10.5px;
  font-weight: 700;
  padding: 3px 8px;
  border-radius: var(--mop-radius-sm);
  letter-spacing: 0.04em;
}

.connection-badge.connected {
  background: var(--mop-success-soft);
  color: var(--mop-success);
}

.connection-badge.disconnected {
  background: var(--mop-danger-soft);
  color: var(--mop-danger);
}

.dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}

.connection-badge.connected .dot {
  animation: pulse 2s infinite;
}

@keyframes pulse {
  0%, 100% { opacity: 1; }
  50% { opacity: 0.4; }
}

.log-count {
  font-size: 11.5px;
  color: var(--mop-text-muted);
  font-variant-numeric: tabular-nums;
}

.ring-buffer-notice {
  font-size: 11px;
  color: var(--mop-text-dim);
}

.search-box {
  position: relative;
  display: inline-flex;
  align-items: center;
}

.search-box > :first-child {
  position: absolute;
  left: 9px;
  color: var(--mop-text-dim);
  pointer-events: none;
}

.search-input {
  width: 170px;
  padding-left: 28px;
  font-size: 12.5px;
  height: 32px;
}

.level-select {
  width: 104px;
  font-size: 12.5px;
  height: 32px;
}

.terminal-container {
  flex: 1;
  background: #0e110f;
  color: #dfe5df;
  font-family: var(--font-mono);
  font-size: 12px;
  line-height: 1.6;
  padding: 12px 14px;
  overflow-y: auto;
  white-space: pre-wrap;
  word-break: break-word;
}

.empty-logs {
  color: #7c857d;
  text-align: center;
  padding: 40px 16px;
}

.log-row {
  display: flex;
  gap: 8px;
  margin-bottom: 2px;
}

.log-ts {
  color: #6f7a71;
  flex-shrink: 0;
  user-select: none;
  font-variant-numeric: tabular-nums;
}

.log-stream {
  color: #86b4a2;
  flex-shrink: 0;
  user-select: none;
}

.stream-stderr .log-stream,
.stream-stderr .log-text {
  color: #e69a92;
}

.stream-journal .log-stream {
  color: #a6b2c4;
}

.log-text {
  flex: 1;
  min-width: 0;
}

@media (max-width: 760px) {
  .log-viewer-card {
    height: 460px;
  }

  .log-toolbar {
    align-items: flex-start;
  }

  .search-input {
    width: 140px;
  }

  .terminal-container {
    font-size: 11.5px;
  }
}
</style>
