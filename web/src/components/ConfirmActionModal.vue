<script setup lang="ts">
import { tr } from '../i18n';
import { computed } from 'vue';
import AppIcon from './AppIcon.vue';

const props = defineProps<{
  resourceId: string;
  resourceName: string;
  action: 'start' | 'stop' | 'restart';
  labelsJson?: string;
}>();

const emit = defineEmits<{
  (e: 'confirm'): void;
  (e: 'cancel'): void;
}>();

function actionLabel(action: string) {
  switch (action) {
    case 'start': return tr('起動');
    case 'stop': return tr('停止');
    case 'restart': return tr('再起動');
    default: return action;
  }
}

function actionDescription(action: string) {
  switch (action) {
    case 'start': return tr('リソース「{0}」を起動します。', { 0: (props.resourceName) });
    case 'stop': return tr('リソース「{0}」を停止します。停止中はサービスを利用できなくなります。', { 0: (props.resourceName) });
    case 'restart': return tr('リソース「{0}」を再起動します。処理中の接続は一時的に切断される場合があります。', { 0: (props.resourceName) });
    default: return tr('リソース「{0}」に対して {1} を実行します。', { 0: (props.resourceName), 1: (action) });
  }
}

interface ContainerInfo {
  name: string;
  service?: string;
  status?: string;
  is_managed: boolean;
}

const parsedContainers = computed<ContainerInfo[]>(() => {
  if (!props.labelsJson) return [];
  try {
    const val = JSON.parse(props.labelsJson);
    if (Array.isArray(val.containers)) return val.containers;
  } catch {
    // Malformed display metadata shows no scope details.
  }
  return [];
});

const managedContainers = computed(() => parsedContainers.value.filter((c) => c.is_managed));
const unmanagedContainers = computed(() => parsedContainers.value.filter((c) => !c.is_managed));
</script>

<template>
  <div class="modal-backdrop" @click.self="emit('cancel')" role="presentation">
    <div class="modal-content" role="dialog" aria-modal="true" aria-labelledby="confirm-action-title">
      <div class="modal-header">
        <h3 class="modal-title" id="confirm-action-title">{{ tr('リソース操作の確認:') }} {{  actionLabel(action)  }}</h3>
        <button class="btn-close" type="button" :aria-label="tr('閉じる')" @click="emit('cancel')">
          <AppIcon name="x" :size="18" />
        </button>
      </div>

      <div class="modal-body">
        <p class="confirm-message">{{ actionDescription(action) }}</p>

        <dl class="resource-target-box">
          <div class="target-row">
            <dt class="target-label">{{ tr('対象 ID') }}</dt>
            <dd class="target-val"><code>{{ resourceId }}</code></dd>
          </div>
          <div class="target-row">
            <dt class="target-label">{{ tr('対象名') }}</dt>
            <dd class="target-val resource-name">{{ resourceName }}</dd>
          </div>
        </dl>

        <div v-if="parsedContainers.length > 0" class="compose-scope-box" id="compose-scope-box">
          <h4 class="scope-title">{{ tr('操作対象のコンテナ') }}</h4>

          <div class="scope-group" id="scope-managed-containers">
            <div class="scope-header">
              <span class="badge badge-success">{{ tr('管理対象') }}</span>
              <span>{{ tr('操作されるコンテナ (') }}{{  managedContainers.length  }})</span>
            </div>
            <ul class="container-list">
              <li v-for="c in managedContainers" :key="c.name" class="container-item">
                <code class="container-name">{{ c.name }}</code>
                <span v-if="c.service" class="service-tag">{{ c.service }}</span>
              </li>
            </ul>
          </div>

          <div v-if="unmanagedContainers.length > 0" class="scope-group" id="scope-unmanaged-containers">
            <div class="scope-header">
              <span class="badge badge-neutral">{{ tr('保護') }}</span>
              <span>{{ tr('変更されない未管理コンテナ (') }}{{  unmanagedContainers.length  }})</span>
            </div>
            <ul class="container-list">
              <li v-for="c in unmanagedContainers" :key="c.name" class="container-item">
                <code class="container-name">{{ c.name }}</code>
                <span v-if="c.service" class="service-tag">{{ c.service }}</span>
              </li>
            </ul>
            <p class="scope-note"><code>mop.managed=true</code> {{ tr('が付いていないコンテナは保護され、変更されません。') }}</p>
          </div>
        </div>
      </div>

      <div class="modal-footer">
        <button type="button" class="btn btn-secondary" id="btn-cancel-action" @click="emit('cancel')">
          {{ tr('キャンセル') }}
        </button>
        <button
          type="button"
          class="btn"
          :class="action === 'stop' ? 'btn-danger' : 'btn-primary'"
          id="btn-confirm-action"
          @click="emit('confirm')"
        >
          {{  actionLabel(action)  }}{{ tr('を実行') }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-backdrop {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.6);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1000;
  padding: 16px;
}

.modal-content {
  width: 100%;
  max-width: 520px;
  background: var(--mop-surface-raised);
  border: 1px solid var(--mop-border-strong);
  border-radius: var(--mop-radius-lg);
  box-shadow: var(--mop-shadow-modal);
  overflow: hidden;
  max-height: 90vh;
  display: flex;
  flex-direction: column;
}

.modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 16px 20px;
  border-bottom: 1px solid var(--mop-border);
}

.modal-title {
  margin: 0;
  font-size: 15px;
  font-weight: 650;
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

.confirm-message {
  margin: 0;
  font-size: 13.5px;
  line-height: 1.65;
}

.resource-target-box {
  margin: 0;
  background: var(--mop-bg);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  padding: 12px 14px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 12.5px;
}

.target-row {
  display: flex;
  align-items: baseline;
  gap: 10px;
}

.target-label {
  color: var(--mop-text-muted);
  min-width: 54px;
}

.target-val {
  margin: 0;
  min-width: 0;
  overflow-wrap: anywhere;
}

.resource-name {
  font-weight: 600;
}

.compose-scope-box {
  background: var(--mop-bg);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.scope-title {
  margin: 0;
  font-size: 13px;
  font-weight: 650;
}

.scope-group {
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 12.5px;
}

.scope-header {
  display: flex;
  align-items: center;
  gap: 8px;
}

.container-list {
  list-style: none;
  padding: 0 0 0 4px;
  margin: 0;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.container-item {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}

.container-name {
  overflow-wrap: anywhere;
}

.service-tag {
  color: var(--mop-text-muted);
  font-size: 11.5px;
}

.scope-note {
  margin: 0;
  font-size: 11.5px;
  color: var(--mop-text-muted);
}

.modal-footer {
  display: flex;
  align-items: center;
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
