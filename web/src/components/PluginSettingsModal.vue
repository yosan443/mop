<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { usePluginStore, PluginItem, SettingsDiff } from '../stores/plugins';
import {
  defaultBoolean,
  defaultInteger,
  defaultPaths,
  defaultString,
  parseSchema,
  type ParsedSchema,
  type SchemaProp,
} from './schemaForm';

const props = defineProps<{
  plugin: PluginItem;
  isOpen: boolean;
}>();

const emit = defineEmits<{
  (e: 'close'): void;
  (e: 'applied'): void;
}>();

const pluginStore = usePluginStore();

const activeTab = ref<'edit' | 'diff'>('edit');
const diffData = ref<SettingsDiff | null>(null);
const appliedSettings = ref<Record<string, any>>({});
const draftSettings = ref<Record<string, any>>({});
const base = ref<Record<string, any>>({});
const schemaParsed = ref<ParsedSchema>({ title: undefined, props: [], valid: false });
const settingsLoading = ref(false);
const schemaLoading = ref(false);
const busy = ref(false);
const schemaError = ref<string | null>(null);
const errorMessage = ref<string | null>(null);
const successMessage = ref<string | null>(null);

const textModels = ref<Record<string, string>>({});
const intModels = ref<Record<string, string>>({});
const boolModels = ref<Record<string, boolean>>({});
const pathModels = ref<Record<string, string[]>>({});
const touched = ref<Record<string, boolean>>({});
let loadSeq = 0;

const schemaProps = computed<SchemaProp[]>(() => schemaParsed.value.props);
const schemaTitle = computed(() => schemaParsed.value.title);
const hasForm = computed(() => schemaParsed.value.valid && !schemaError.value);
const dirty = computed(() => Object.keys(touched.value).some((k) => touched.value[k]));
const hasDraftRows = computed(() => Object.keys(draftSettings.value).length > 0);
const canSave = computed(
  () =>
    hasForm.value &&
    !settingsLoading.value &&
    !schemaLoading.value &&
    !busy.value &&
    dirty.value
);
const canApply = computed(
  () =>
    !settingsLoading.value &&
    !schemaLoading.value &&
    !busy.value &&
    !schemaError.value &&
    hasDraftRows.value &&
    !dirty.value
);
const schemaKeys = computed(() => new Set(schemaProps.value.map((p) => p.key)));
const preservedKeys = computed(() =>
  Object.keys(base.value).filter((k) => !schemaKeys.value.has(k))
);

function clone<T>(value: T): T {
  if (value === undefined) return value;
  return JSON.parse(JSON.stringify(value)) as T;
}

function initialString(prop: SchemaProp): string {
  const v = base.value[prop.key];
  if (v === undefined || v === null) return defaultString(prop);
  if (typeof v === 'string') return v;
  return String(v);
}

function initialInteger(prop: SchemaProp): string {
  const v = base.value[prop.key];
  if (v === undefined || v === null) return defaultInteger(prop);
  if (typeof v === 'number') return String(v);
  return defaultInteger(prop);
}

function initialBoolean(prop: SchemaProp): boolean {
  const v = base.value[prop.key];
  if (typeof v === 'boolean') return v;
  return defaultBoolean(prop);
}

function initialPaths(prop: SchemaProp): string[] {
  const v = base.value[prop.key];
  if (Array.isArray(v)) return v.map((item) => String(item));
  return defaultPaths(prop);
}

function initEditors() {
  const text: Record<string, string> = {};
  const ints: Record<string, string> = {};
  const bools: Record<string, boolean> = {};
  const paths: Record<string, string[]> = {};
  for (const prop of schemaProps.value) {
    if (prop.kind === 'string') text[prop.key] = initialString(prop);
    else if (prop.kind === 'integer') ints[prop.key] = initialInteger(prop);
    else if (prop.kind === 'boolean') bools[prop.key] = initialBoolean(prop);
    else if (prop.kind === 'paths') paths[prop.key] = initialPaths(prop);
  }
  textModels.value = text;
  intModels.value = ints;
  boolModels.value = bools;
  pathModels.value = paths;
  touched.value = {};
}

function buildFieldValue(prop: SchemaProp): any {
  switch (prop.kind) {
    case 'string': {
      const raw = textModels.value[prop.key] ?? '';
      if (prop.nullable && raw.trim() === '') return null;
      return raw;
    }
    case 'integer': {
      const raw = (intModels.value[prop.key] ?? '').trim();
      if (raw === '') {
        if (prop.nullable) return null;
        throw new Error(`「${prop.title}」(${prop.key}) は整数を入力してください`);
      }
      const n = Number(raw);
      if (!Number.isInteger(n)) {
        throw new Error(`「${prop.title}」(${prop.key}) は整数を入力してください`);
      }
      if (prop.minimum !== undefined && n < prop.minimum) {
        throw new Error(
          `「${prop.title}」(${prop.key}) は ${prop.minimum} 以上の値を入力してください`
        );
      }
      if (prop.maximum !== undefined && n > prop.maximum) {
        throw new Error(
          `「${prop.title}」(${prop.key}) は ${prop.maximum} 以下の値を入力してください`
        );
      }
      return n;
    }
    case 'boolean':
      return !!boolModels.value[prop.key];
    case 'paths': {
      const rows = (pathModels.value[prop.key] ?? [])
        .map((r) => r.trim())
        .filter((r) => r !== '');
      return rows;
    }
    default:
      return clone(base.value[prop.key]);
  }
}

function buildPayload(): Record<string, any> {
  const out = clone(base.value) as Record<string, any>;
  for (const prop of schemaProps.value) {
    if (prop.kind === 'unsupported') continue;
    if (!touched.value[prop.key]) {
      if (prop.required && out[prop.key] === undefined && prop.hasDefault) {
        out[prop.key] = clone(prop.default);
      }
      continue;
    }
    out[prop.key] = buildFieldValue(prop);
  }
  for (const prop of schemaProps.value) {
    if (!prop.required) continue;
    const val = out[prop.key];
    if (
      val === undefined ||
      val === null ||
      val === '' ||
      (Array.isArray(val) && val.length === 0)
    ) {
      throw new Error(`必須項目「${prop.title}」(${prop.key}) が未設定です`);
    }
  }
  return out;
}

function markTouched(key: string) {
  touched.value[key] = true;
}

function onStringInput(key: string, e: Event) {
  const target = e.target as HTMLInputElement | null;
  textModels.value[key] = target?.value ?? '';
  markTouched(key);
}

function onIntegerInput(key: string, e: Event) {
  const target = e.target as HTMLInputElement | null;
  intModels.value[key] = target?.value ?? '';
  markTouched(key);
}

function onBooleanChange(key: string, e: Event) {
  const target = e.target as HTMLInputElement | null;
  boolModels.value[key] = target?.checked ?? false;
  markTouched(key);
}

function addPathRow(key: string) {
  if (!pathModels.value[key]) pathModels.value[key] = [];
  pathModels.value[key].push('');
  markTouched(key);
}

function removePathRow(key: string, index: number) {
  const rows = pathModels.value[key];
  if (!rows) return;
  rows.splice(index, 1);
  markTouched(key);
}

function onPathInput(key: string) {
  markTouched(key);
}

function fieldId(key: string): string {
  return `settings-field-${key}`;
}

async function loadSettings() {
  if (!props.plugin) return;
  const seq = ++loadSeq;
  settingsLoading.value = true;
  schemaLoading.value = true;
  errorMessage.value = null;
  successMessage.value = null;
  schemaError.value = null;
  busy.value = false;

  try {
    const res = await pluginStore.getSettings(props.plugin.id);
    if (seq !== loadSeq) return;
    appliedSettings.value = res.applied || {};
    draftSettings.value = res.draft || {};
    diffData.value = res.diff || null;
    const hasDraft = Object.keys(draftSettings.value).length > 0;
    base.value = clone(hasDraft ? draftSettings.value : appliedSettings.value);
  } catch (err: any) {
    if (seq !== loadSeq) return;
    errorMessage.value = err.message || '設定の読み込みに失敗しました';
    settingsLoading.value = false;
    schemaLoading.value = false;
    return;
  } finally {
    settingsLoading.value = false;
  }

  try {
    const rawSchema = await pluginStore.callRpc(props.plugin.id, 'config.schema');
    if (seq !== loadSeq) return;
    const parsed = parseSchema(rawSchema);
    schemaParsed.value = parsed;
    if (!parsed.valid) {
      schemaError.value =
        'プラグインが返した config.schema を解釈できません。設定フォームを利用できないため、空の設定で上書きしないよう保存を無効にしています。';
    }
  } catch (err: any) {
    if (seq !== loadSeq) return;
    schemaError.value =
      err.message || 'config.schema の取得に失敗しました。設定フォームを利用できないため、保存を無効にしています。';
  } finally {
    if (seq === loadSeq) {
      schemaLoading.value = false;
      initEditors();
    }
  }
}

async function handleSaveDraft() {
  if (!canSave.value) return;
  errorMessage.value = null;
  successMessage.value = null;
  busy.value = true;
  try {
    const payload = buildPayload();
    const diff = await pluginStore.saveSettings(props.plugin.id, payload);
    diffData.value = diff;
    draftSettings.value = clone(payload);
    base.value = clone(payload);
    touched.value = {};
    successMessage.value = '下書き設定を保存しました。Diff タブで差分を確認できます。';
  } catch (err: any) {
    errorMessage.value = err.message || '下書きの保存に失敗しました';
  } finally {
    busy.value = false;
  }
}

async function handleApply() {
  if (!canApply.value) return;
  errorMessage.value = null;
  successMessage.value = null;
  busy.value = true;
  try {
    await pluginStore.applySettings(props.plugin.id);
    successMessage.value = '設定を適用しました';
    emit('applied');
    setTimeout(() => {
      emit('close');
    }, 800);
  } catch (err: any) {
    errorMessage.value = err.message || '設定の適用に失敗しました';
  } finally {
    busy.value = false;
  }
}

watch(
  () => props.isOpen,
  (val) => {
    if (val) {
      activeTab.value = 'edit';
      void loadSettings();
    }
  },
  { immediate: true }
);
</script>

<template>
  <div v-if="isOpen" class="modal-overlay" @click.self="emit('close')">
    <div class="modal-card">
      <div class="modal-header">
        <div class="title-group">
          <span class="modal-icon">⚙️</span>
          <div>
            <h3 class="modal-title">{{ plugin.name }} の設定</h3>
            <p class="modal-subtitle">ID: {{ plugin.id }} (v{{ plugin.version }})</p>
          </div>
        </div>
        <button class="btn-close" @click="emit('close')">✕</button>
      </div>

      <!-- Tabs -->
      <div class="tab-nav">
        <button
          class="tab-btn"
          :class="{ active: activeTab === 'edit' }"
          @click="activeTab = 'edit'"
          id="tab-settings-edit"
        >
          ✏️ 設定編集
        </button>
        <button
          class="tab-btn"
          :class="{ active: activeTab === 'diff' }"
          @click="activeTab = 'diff'"
          id="tab-settings-diff"
        >
          🔍 差分プレビュー
          <span v-if="diffData?.items?.length" class="diff-count-badge">
            {{ diffData.items.length }}
          </span>
        </button>
      </div>

      <!-- Messages -->
      <div v-if="errorMessage" class="banner banner-error">
        {{ errorMessage }}
      </div>
      <div v-if="successMessage" class="banner banner-success">
        {{ successMessage }}
      </div>

      <div class="modal-body">
        <!-- Edit Tab -->
        <div v-if="activeTab === 'edit'" class="tab-content">
          <div v-if="settingsLoading || schemaLoading" class="loading-state compact">
            <div class="spinner"></div>
            <p>設定とスキーマを読み込み中...</p>
          </div>

          <div v-else-if="schemaError" class="schema-error" data-test="schema-error">
            <p>⚠️ {{ schemaError }}</p>
            <p class="schema-error-note">
              保存済みの下書きや適用済み設定はそのまま保持されます。ダミー JSON による空の上書きは行いません。
            </p>
          </div>

          <template v-else>
            <p v-if="schemaTitle" class="schema-name">{{ schemaTitle }}</p>
            <p v-if="!schemaProps.length" class="empty-fields" data-test="schema-empty">
              config.schema に編集可能な項目がありません。
            </p>

            <div
              v-for="prop in schemaProps"
              :key="prop.key"
              class="form-field"
              :data-test="`schema-field-${prop.key}`"
            >
              <div class="field-label-row">
                <label class="field-label" :for="prop.kind !== 'unsupported' ? fieldId(prop.key) : undefined">
                  {{ prop.title }}
                  <span v-if="prop.required" class="req-mark" title="必須項目">*</span>
                </label>
                <span v-if="prop.nullable" class="tag-nullable" data-test="nullable-tag">
                  nullable
                </span>
                <span
                  v-else-if="prop.kind === 'unsupported'"
                  class="tag-unsupported"
                  data-test="unsupported-tag"
                >
                  非対応: {{ prop.rawType }}
                </span>
              </div>

              <p v-if="prop.description" class="field-desc">{{ prop.description }}</p>
              <p
                v-if="prop.hasDefault && prop.kind !== 'boolean'"
                class="field-default"
                :data-test="`default-${prop.key}`"
              >
                初期値: {{ prop.default === null ? 'null' : JSON.stringify(prop.default) }}
              </p>

              <template v-if="prop.kind === 'string'">
                <input
                  type="text"
                  class="text-input"
                  :id="fieldId(prop.key)"
                  :value="textModels[prop.key] ?? ''"
                  @input="onStringInput(prop.key, $event)"
                />
                <p v-if="prop.nullable" class="field-note" data-test="nullable-hint">
                  空欄のまま保存すると null（未設定）として保存されます。
                </p>
              </template>

              <template v-else-if="prop.kind === 'integer'">
                <input
                  type="number"
                  inputmode="numeric"
                  step="1"
                  class="text-input"
                  :id="fieldId(prop.key)"
                  :value="intModels[prop.key] ?? ''"
                  :min="prop.minimum"
                  :max="prop.maximum"
                  @input="onIntegerInput(prop.key, $event)"
                />
                <p v-if="prop.minimum !== undefined || prop.maximum !== undefined" class="field-note">
                  範囲: {{ prop.minimum ?? '制限なし' }} 〜 {{ prop.maximum ?? '制限なし' }}
                </p>
              </template>

              <template v-else-if="prop.kind === 'boolean'">
                <label class="toggle-row">
                  <input
                    type="checkbox"
                    class="toggle-input"
                    :id="fieldId(prop.key)"
                    :checked="boolModels[prop.key] ?? false"
                    @change="onBooleanChange(prop.key, $event)"
                  />
                  <span class="toggle-state">{{ boolModels[prop.key] ? 'ON (true)' : 'OFF (false)' }}</span>
                </label>
              </template>

              <div v-else-if="prop.kind === 'paths'" class="path-editor">
                <div
                  v-for="i in (pathModels[prop.key] ?? []).length"
                  :key="i"
                  class="path-row"
                >
                  <input
                    type="text"
                    class="text-input path-row-input"
                    :id="`${fieldId(prop.key)}-row-${i - 1}`"
                    v-model="pathModels[prop.key][i - 1]"
                    :aria-label="`${prop.title} ${i}`"
                    :data-test="`path-row-${prop.key}`"
                    @input="onPathInput(prop.key)"
                  />
                  <button
                    type="button"
                    class="btn-remove-row"
                    :aria-label="`${prop.title} 行 ${i} を削除`"
                    :data-test="`btn-remove-${prop.key}-${i - 1}`"
                    @click="removePathRow(prop.key, i - 1)"
                  >
                    ✕
                  </button>
                </div>
                <p v-if="!(pathModels[prop.key] ?? []).length" class="field-note">
                  空配列のまま保存すると空のまま保持されます。
                </p>
                <button
                  type="button"
                  class="btn btn-secondary btn-sm"
                  :data-test="`btn-add-${prop.key}`"
                  @click="addPathRow(prop.key)"
                >
                  ＋ {{ prop.title }} を追加
                </button>
              </div>

              <div v-else class="field-unsupported" data-test="field-unsupported">
                この項目はフォームで編集できません。保存時にはそのまま保持されます。
              </div>
            </div>

            <div v-if="preservedKeys.length" class="preserved-keys" data-test="preserved-keys">
              <div class="preserved-title">
                スキーマに含まれない保存キー（保持されます）:
              </div>
              <ul class="preserved-list">
                <li
                  v-for="k in preservedKeys"
                  :key="k"
                  class="preserved-key"
                  :data-test="`preserved-key-${k}`"
                >
                  <code>{{ k }}</code>
                </li>
              </ul>
            </div>
          </template>
        </div>

        <!-- Diff Tab -->
        <div v-else class="tab-content">
          <div v-if="!diffData?.items?.length" class="empty-diff">
            変更された未適用の設定はありません。
          </div>
          <div v-else class="diff-list" id="settings-diff-list">
            <div
              v-for="item in diffData.items"
              :key="item.key"
              class="diff-item"
              :class="item.change_type"
            >
              <div class="diff-header">
                <span class="diff-type-badge" :class="item.change_type">
                  {{ item.change_type.toUpperCase() }}
                </span>
                <span class="diff-key">{{ item.key }}</span>
              </div>
              <div class="diff-values">
                <div class="diff-old" data-test="diff-applied">
                  - {{ (item.applied_value ?? item.old_value) !== undefined && (item.applied_value ?? item.old_value) !== null ? JSON.stringify(item.applied_value ?? item.old_value) : '(なし)' }}
                </div>
                <div class="diff-new" data-test="diff-draft">
                  + {{ (item.draft_value ?? item.new_value) !== undefined && (item.draft_value ?? item.new_value) !== null ? JSON.stringify(item.draft_value ?? item.new_value) : '(削除)' }}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>

      <div class="modal-footer">
        <button class="btn btn-secondary" @click="emit('close')">キャンセル</button>
        <button
          v-if="activeTab === 'edit'"
          class="btn btn-secondary"
          :disabled="!canSave"
          @click="handleSaveDraft"
          id="btn-save-draft"
        >
          💾 下書き保存
        </button>
        <button
          class="btn btn-primary"
          :disabled="!canApply"
          @click="handleApply"
          id="btn-apply-settings"
        >
          🚀 設定を適用 (Apply)
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.modal-overlay {
  position: fixed;
  inset: 0;
  background-color: rgba(0, 0, 0, 0.7);
  backdrop-filter: blur(4px);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 1000;
  padding: 1rem;
}

.modal-card {
  background-color: var(--bg-card);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-lg);
  width: 100%;
  max-width: 640px;
  display: flex;
  flex-direction: column;
  box-shadow: var(--shadow-modal);
  max-height: 90vh;
}

.modal-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 1.25rem 1.5rem;
  border-bottom: 1px solid var(--border-subtle);
}

.title-group {
  display: flex;
  align-items: center;
  gap: 0.75rem;
}

.modal-icon {
  font-size: 1.5rem;
}

.modal-title {
  font-size: 1.125rem;
  font-weight: 600;
  margin: 0;
}

.modal-subtitle {
  font-size: 0.75rem;
  color: var(--text-muted);
  margin: 0;
}

.btn-close {
  background: none;
  border: none;
  font-size: 1.25rem;
  color: var(--text-muted);
  cursor: pointer;
}

.tab-nav {
  display: flex;
  border-bottom: 1px solid var(--border-subtle);
  padding: 0 1.5rem;
  background-color: rgba(0, 0, 0, 0.1);
}

.tab-btn {
  background: none;
  border: none;
  border-bottom: 2px solid transparent;
  padding: 0.75rem 1rem;
  font-size: 0.875rem;
  font-weight: 500;
  color: var(--text-muted);
  cursor: pointer;
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.tab-btn.active {
  color: var(--primary);
  border-bottom-color: var(--primary);
}

.diff-count-badge {
  background-color: var(--primary);
  color: white;
  border-radius: 9999px;
  padding: 0.1rem 0.4rem;
  font-size: 0.75rem;
}

.modal-body {
  padding: 1.5rem;
  overflow-y: auto;
  flex: 1;
}

.schema-name {
  font-size: 0.8rem;
  font-weight: 600;
  color: var(--text-muted);
  text-transform: uppercase;
  margin: 0 0 1rem;
  letter-spacing: 0.05em;
}

.loading-state.compact {
  padding: 2rem;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 0.75rem;
  color: var(--text-muted);
  font-size: 0.875rem;
}

.schema-error {
  background-color: rgba(239, 68, 68, 0.08);
  border: 1px solid var(--danger);
  border-radius: var(--radius-md);
  padding: 1rem;
  font-size: 0.875rem;
  color: var(--danger);
}

.schema-error-note {
  color: var(--text-muted);
  font-size: 0.8rem;
  margin-bottom: 0;
}

.empty-fields {
  color: var(--text-muted);
  font-size: 0.875rem;
  text-align: center;
  padding: 1.5rem;
}

.form-field {
  border: 1px solid var(--border-subtle);
  background-color: var(--bg-surface);
  border-radius: var(--radius-md);
  padding: 0.9rem 1rem;
  margin-bottom: 0.85rem;
}

.field-label-row {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.field-label {
  font-size: 0.875rem;
  font-weight: 600;
  color: var(--text-base);
}

.req-mark {
  color: var(--danger);
  margin-left: 0.2rem;
}

.tag-nullable,
.tag-unsupported {
  font-size: 0.68rem;
  padding: 0.12rem 0.4rem;
  border-radius: 4px;
  font-family: monospace;
}

.tag-nullable {
  background-color: rgba(234, 179, 8, 0.15);
  color: var(--warning);
}

.tag-unsupported {
  background-color: rgba(148, 163, 184, 0.2);
  color: var(--text-muted);
}

.field-desc,
.field-default,
.field-note {
  font-size: 0.78rem;
  color: var(--text-muted);
  margin: 0.35rem 0 0;
}

.field-desc {
  margin-top: 0.4rem;
}

.text-input {
  width: 100%;
  background-color: var(--bg-app);
  color: var(--text-base);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  padding: 0.55rem 0.75rem;
  font-size: 0.875rem;
  margin-top: 0.5rem;
  font-family: monospace;
}

.toggle-row {
  display: flex;
  align-items: center;
  gap: 0.6rem;
  margin-top: 0.5rem;
  cursor: pointer;
}

.toggle-input {
  width: 1.15rem;
  height: 1.15rem;
  accent-color: var(--primary);
  cursor: pointer;
}

.toggle-state {
  font-size: 0.8rem;
  font-family: monospace;
  color: var(--text-muted);
}

.path-editor {
  margin-top: 0.5rem;
  display: flex;
  flex-direction: column;
  gap: 0.5rem;
}

.path-row {
  display: flex;
  align-items: center;
  gap: 0.5rem;
}

.path-row .text-input {
  margin-top: 0;
  flex: 1;
}

.btn-remove-row {
  background: none;
  border: 1px solid var(--border-subtle);
  color: var(--danger);
  border-radius: var(--radius-md);
  width: 2rem;
  height: 2rem;
  flex-shrink: 0;
  cursor: pointer;
  font-size: 0.85rem;
}

.field-unsupported {
  font-size: 0.78rem;
  color: var(--text-muted);
  font-style: italic;
  margin-top: 0.35rem;
}

.preserved-keys {
  border: 1px dashed var(--border-subtle);
  border-radius: var(--radius-md);
  padding: 0.75rem 1rem;
  background-color: rgba(59, 130, 246, 0.05);
}

.preserved-title {
  font-size: 0.78rem;
  font-weight: 600;
  color: var(--text-muted);
}

.preserved-list {
  display: flex;
  flex-wrap: wrap;
  gap: 0.35rem;
  list-style: none;
  padding: 0.4rem 0 0;
  margin: 0;
}

.preserved-key {
  background-color: var(--bg-app);
  border: 1px solid var(--border-subtle);
  font-size: 0.72rem;
  padding: 0.15rem 0.45rem;
  border-radius: 4px;
}

.empty-diff {
  color: var(--text-muted);
  font-size: 0.875rem;
  text-align: center;
  padding: 2rem;
}

.diff-list {
  display: flex;
  flex-direction: column;
  gap: 0.75rem;
}

.diff-item {
  background-color: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: var(--radius-md);
  padding: 0.75rem 1rem;
}

.diff-header {
  display: flex;
  align-items: center;
  gap: 0.5rem;
  margin-bottom: 0.5rem;
}

.diff-type-badge {
  font-size: 0.7rem;
  font-weight: 700;
  padding: 0.15rem 0.4rem;
  border-radius: 4px;
}

.diff-type-badge.added {
  background-color: rgba(34, 197, 94, 0.2);
  color: var(--success);
}

.diff-type-badge.modified {
  background-color: rgba(234, 179, 8, 0.2);
  color: var(--warning);
}

.diff-type-badge.deleted {
  background-color: rgba(239, 68, 68, 0.2);
  color: var(--danger);
}

.diff-key {
  font-family: monospace;
  font-weight: 600;
  font-size: 0.875rem;
}

.diff-values {
  font-family: monospace;
  font-size: 0.8rem;
}

.diff-old {
  color: var(--danger);
}

.diff-new {
  color: var(--success);
}

.banner {
  margin: 0.75rem 1.5rem 0;
  padding: 0.75rem 1rem;
  border-radius: var(--radius-md);
  font-size: 0.875rem;
}

.banner-error {
  background-color: rgba(239, 68, 68, 0.15);
  border: 1px solid var(--danger);
  color: var(--danger);
}

.banner-success {
  background-color: rgba(34, 197, 94, 0.15);
  border: 1px solid var(--success);
  color: var(--success);
}

.modal-footer {
  display: flex;
  justify-content: flex-end;
  gap: 0.75rem;
  padding: 1rem 1.5rem;
  border-top: 1px solid var(--border-subtle);
  background-color: rgba(0, 0, 0, 0.1);
}
</style>
