<script setup lang="ts">
import { tr } from '../i18n';
import { computed } from 'vue';
import { PluginItem } from '../stores/plugins';
import AppIcon from './AppIcon.vue';

const props = defineProps<{
  plugin: PluginItem;
  isOpen: boolean;
  loading: boolean;
}>();

const emit = defineEmits<{
  (e: 'close'): void;
  (e: 'confirm'): void;
}>();

interface Capabilities {
  filesystem_read?: string[];
  filesystem_write?: string[];
  jobs?: string[];
  resources_read?: string[];
  resources_action?: string[];
  network?: boolean | string[];
}

const capabilities = computed<Capabilities | null>(() => {
  if (!props.plugin.manifest_json) return null;
  try {
    return JSON.parse(props.plugin.manifest_json).capabilities ?? null;
  } catch {
    return null;
  }
});

function asList(value: unknown): string[] {
  if (!value) return [];
  if (Array.isArray(value)) return value.map(String);
  if (value === true) return [tr('許可')];
  return [];
}

const groups = computed(() => {
  const cap = capabilities.value;
  if (!cap) return [];
  return [
    { key: 'jobs', label: tr('ジョブ実行'), items: asList(cap.jobs) },
    { key: 'resources_read', label: tr('リソース閲覧'), items: asList(cap.resources_read) },
    { key: 'resources_action', label: tr('リソース操作'), items: asList(cap.resources_action) },
    { key: 'filesystem_read', label: tr('ファイル読み取り'), items: asList(cap.filesystem_read) },
    { key: 'filesystem_write', label: tr('ファイル書き込み'), items: asList(cap.filesystem_write) },
    { key: 'network', label: tr('ネットワーク'), items: asList(cap.network) },
  ].filter((g) => g.items.length > 0);
});
</script>

<template>
  <div v-if="isOpen" class="modal-overlay" @click.self="emit('close')" role="presentation">
    <div class="modal-card" role="dialog" aria-modal="true" aria-labelledby="capability-modal-title">
      <div class="modal-header">
        <div class="title-group">
          <span class="modal-icon"><AppIcon name="shield" :size="20" /></span>
          <div>
            <h3 class="modal-title" id="capability-modal-title">{{ tr('プラグインの有効化と権限承認') }}</h3>
            <p class="modal-subtitle">{{ plugin.name }} ({{ plugin.id }})</p>
          </div>
        </div>
        <button class="btn-close" type="button" :aria-label="tr('閉じる')" @click="emit('close')">
          <AppIcon name="x" :size="18" />
        </button>
      </div>

      <div class="modal-body">
        <p class="desc-text">
          {{ tr('有効化すると、以下の権限がこのプラグインに付与されます。内容を確認してから承認してください。') }}
        </p>

        <div v-if="groups.length === 0" class="cap-empty">{{ tr('要求されている権限はありません。') }}</div>

        <section v-for="group in groups" :key="group.key" class="cap-group">
          <h4 class="cap-title">{{ group.label }}</h4>
          <ul class="cap-list">
            <li v-for="item in group.items" :key="item" class="cap-item">
              <AppIcon name="check" :size="13" />
              <code>{{ item }}</code>
            </li>
          </ul>
        </section>

        <div class="security-note">
          <AppIcon name="warning" :size="16" />
          <span>{{ tr('プラグインは専用ユーザー・別プロセスで実行されます。信頼できる提供元のプラグインだけを有効化してください。') }}</span>
        </div>
      </div>

      <div class="modal-footer">
        <button class="btn btn-secondary" :disabled="loading" @click="emit('close')">{{ tr('キャンセル') }}</button>
        <button
          class="btn btn-primary"
          :disabled="loading"
          id="btn-confirm-enable"
          @click="emit('confirm')"
        >
          {{  loading ? tr('起動中...') : tr('承認して有効化')  }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-overlay {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.6);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1000;
  padding: 16px;
}

.modal-card {
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border-strong);
  border-radius: var(--mop-radius-lg);
  width: 100%;
  max-width: 540px;
  max-height: 90vh;
  display: flex;
  flex-direction: column;
  box-shadow: var(--mop-shadow-modal);
  overflow: hidden;
}

.modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 20px;
  border-bottom: 1px solid var(--mop-border);
}

.title-group {
  display: flex;
  align-items: center;
  gap: 12px;
  min-width: 0;
}

.modal-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  flex: 0 0 auto;
  border-radius: var(--mop-radius);
  background: var(--mop-accent-soft);
  color: var(--mop-accent);
}

.modal-title {
  font-size: 15px;
  font-weight: 650;
  margin: 0;
}

.modal-subtitle {
  font-size: 11.5px;
  font-family: var(--font-mono);
  color: var(--mop-text-muted);
  margin: 2px 0 0;
}

.btn-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
  background: transparent;
  border: none;
  color: var(--mop-text-muted);
  border-radius: var(--mop-radius);
  cursor: pointer;
}

.btn-close:hover {
  background: var(--mop-surface-hover);
  color: var(--mop-text);
}

.modal-body {
  padding: 20px;
  display: flex;
  flex-direction: column;
  gap: 16px;
  overflow-y: auto;
}

.desc-text {
  font-size: 13px;
  color: var(--mop-text-muted);
  margin: 0;
  line-height: 1.6;
}

.cap-group {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.cap-title {
  font-size: 12.5px;
  font-weight: 650;
  color: var(--mop-text);
  margin: 0;
}

.cap-empty {
  font-size: 12.5px;
  color: var(--mop-text-muted);
}

.cap-list {
  list-style: none;
  padding: 0;
  margin: 0;
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.cap-item {
  display: flex;
  align-items: center;
  gap: 8px;
  background: var(--mop-bg);
  padding: 6px 10px;
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  font-size: 12px;
  color: var(--mop-text);
  overflow-wrap: anywhere;
}

.cap-item code {
  color: var(--mop-text);
}

.security-note {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  background: var(--mop-warning-soft);
  border: 1px solid var(--mop-warning-border);
  color: var(--mop-warning);
  padding: 10px 12px;
  border-radius: var(--mop-radius);
  font-size: 12px;
  line-height: 1.55;
}

.modal-footer {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
  padding: 14px 20px;
  border-top: 1px solid var(--mop-border);
  background: var(--mop-surface);
}

@media (max-width: 480px) {
  .modal-footer {
    flex-direction: column-reverse;
  }

  .modal-footer .btn {
    width: 100%;
  }
}
</style>
