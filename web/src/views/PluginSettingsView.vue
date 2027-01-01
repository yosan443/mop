<script setup lang="ts">

import { locale, tr } from '../i18n';
import { computed, onMounted, ref, watch } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import {
  usePluginStore,
  SettingsDiff,
  localizedPluginName,
} from '../stores/plugins';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';
import {
  defaultBoolean,
  defaultInteger,
  defaultPaths,
  defaultString,
  parseSchema,
  localizedSchemaTitle,
  localizedSchemaPropTitle,
  localizedSchemaPropDescription,
  type ParsedSchema,
  type SchemaProp,
} from '../components/schemaForm';

const route = useRoute();
const router = useRouter();
const pluginStore = usePluginStore();
const pluginId = computed(() => route.params.id as string);
const plugin = computed(() => pluginStore.plugins.find((p) => p.id === pluginId.value) ?? null);
const notFound = ref(false);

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
const schemaTitle = computed(() => localizedSchemaTitle(schemaParsed.value, locale.value));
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
        throw new Error(tr('「{0}」({1}) は整数を入力してください', { 0: localizedSchemaPropTitle(prop, locale.value), 1: prop.key }));
      }
      const n = Number(raw);
      if (!Number.isInteger(n)) {
        throw new Error(tr('「{0}」({1}) は整数を入力してください', { 0: localizedSchemaPropTitle(prop, locale.value), 1: prop.key }));
      }
      if (prop.minimum !== undefined && n < prop.minimum) {
        throw new Error(
          tr('「{0}」({1}) は {2} 以上の値を入力してください', { 0: localizedSchemaPropTitle(prop, locale.value), 1: prop.key, 2: prop.minimum })
        );
      }
      if (prop.maximum !== undefined && n > prop.maximum) {
        throw new Error(
          tr('「{0}」({1}) は {2} 以下の値を入力してください', { 0: localizedSchemaPropTitle(prop, locale.value), 1: prop.key, 2: prop.maximum })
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
      throw new Error(tr('必須項目「{0}」({1}) が未設定です', { 0: localizedSchemaPropTitle(prop, locale.value), 1: prop.key }));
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
  if (!plugin.value) return;
  const seq = ++loadSeq;
  settingsLoading.value = true;
  schemaLoading.value = true;
  errorMessage.value = null;
  successMessage.value = null;
  schemaError.value = null;
  busy.value = false;

  try {
    const res = await pluginStore.getSettings(pluginId.value);
    if (seq !== loadSeq) return;
    appliedSettings.value = res.applied || {};
    draftSettings.value = res.draft || {};
    diffData.value = res.diff || null;
    const hasDraft = Object.keys(draftSettings.value).length > 0;
    base.value = clone(hasDraft ? draftSettings.value : appliedSettings.value);
  } catch (err: any) {
    if (seq !== loadSeq) return;
    errorMessage.value = err.message || tr('設定の読み込みに失敗しました');
    settingsLoading.value = false;
    schemaLoading.value = false;
    return;
  } finally {
    settingsLoading.value = false;
  }

  try {
    const rawSchema = await pluginStore.callRpc(pluginId.value, 'config.schema');
    if (seq !== loadSeq) return;
    const parsed = parseSchema(rawSchema);
    schemaParsed.value = parsed;
    if (!parsed.valid) {
      schemaError.value =
        tr('プラグインが返した config.schema を解釈できません。設定フォームを利用できないため、空の設定で上書きしないよう保存を無効にしています。');
    }
  } catch (err: any) {
    if (seq !== loadSeq) return;
    schemaError.value =
      err.message || tr('config.schema の取得に失敗しました。設定フォームを利用できないため、保存を無効にしています。');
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
    const diff = await pluginStore.saveSettings(pluginId.value, payload);
    diffData.value = diff;
    draftSettings.value = clone(payload);
    base.value = clone(payload);
    touched.value = {};
    successMessage.value = tr('下書き設定を保存しました。Diff タブで差分を確認できます。');
  } catch (err: any) {
    errorMessage.value = err.message || tr('下書きの保存に失敗しました');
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
    await pluginStore.applySettings(pluginId.value);
    successMessage.value = tr('設定を適用しました。プラグインを再起動しています。');
    draftSettings.value = {};
    diffData.value = null;
    touched.value = {};
    activeTab.value = 'edit';
    setTimeout(() => {
      void router.push('/plugins');
    }, 900);
  } catch (err: any) {
    errorMessage.value = err.message || tr('設定の適用に失敗しました');
  } finally {
    busy.value = false;
  }
}

function resetForLoad() {
  activeTab.value = 'edit';
  appliedSettings.value = {};
  draftSettings.value = {};
  base.value = {};
  diffData.value = null;
  schemaParsed.value = { title: undefined, props: [], valid: false };
  schemaError.value = null;
  errorMessage.value = null;
  successMessage.value = null;
  touched.value = {};
}

async function initPage() {
  resetForLoad();
  notFound.value = false;
  if (!pluginStore.plugins.length) {
    await pluginStore.fetchPlugins();
  }
  if (!plugin.value) {
    notFound.value = true;
    return;
  }
  await loadSettings();
}

onMounted(() => {
  void initPage();
});

watch(pluginId, () => {
  void initPage();
});

</script>

<template>
  <AppShell>
    <div class="page plugin-settings-page" id="plugin-settings-page">
      <PageHeader
        :title="plugin ? tr('{0} の設定', { 0: localizedPluginName(plugin) }) : tr('プラグイン設定')"
        :description="plugin ? `ID: ${plugin.id} · v${plugin.version}` : 'ID: ' + pluginId"
      >
        <template #actions>
          <router-link to="/plugins" class="btn btn-secondary btn-sm" id="btn-back-plugins">
            <AppIcon name="chevron-left" :size="15" />
            {{ tr('プラグイン一覧へ') }}
          </router-link>
        </template>
      </PageHeader>

      <div v-if="notFound" class="alert alert-error" role="alert">
        <AppIcon name="warning" :size="17" />
        <span>{{ tr('プラグイン {0} が見つかりません。', { 0: pluginId }) }}</span>
      </div>

      <template v-else>
        <div class="settings-tabs" role="tablist" :aria-label="tr('設定表示')">
          <button
            class="tab-btn"
            :class="{ active: activeTab === 'edit' }"
            role="tab"
            :aria-selected="activeTab === 'edit'"
            @click="activeTab = 'edit'"
            id="tab-settings-edit"
          >
            {{ tr('設定') }}
          </button>
          <button
            class="tab-btn"
            :class="{ active: activeTab === 'diff' }"
            role="tab"
            :aria-selected="activeTab === 'diff'"
            @click="activeTab = 'diff'"
            id="tab-settings-diff"
          >
            {{ tr('差分') }}
            <span v-if="diffData?.items?.length" class="diff-count-badge">{{ diffData.items.length }}</span>
          </button>
        </div>

        <div v-if="errorMessage" class="banner banner-error" role="alert">
          <AppIcon name="warning" :size="17" />
          <span>{{ errorMessage }}</span>
        </div>
        <div v-if="successMessage" class="banner banner-success" role="status">
          <AppIcon name="check" :size="17" />
          <span>{{ successMessage }}</span>
        </div>

        <div v-if="activeTab === 'edit'" class="settings-panel">
          <div v-if="settingsLoading || schemaLoading" class="loading-state">
            <div class="spinner"></div>
            <p>{{ tr('設定とスキーマを読み込み中...') }}</p>
          </div>

          <div v-else-if="schemaError" class="schema-error" data-test="schema-error">
            <p>{{ schemaError }}</p>
            <p class="schema-error-note">
              {{ tr('保存済みの下書きや適用済み設定は保持されます。空の設定で上書きしないよう保存を無効にしています。') }}
            </p>
          </div>

          <template v-else>
            <h2 v-if="schemaTitle" class="schema-name">{{ schemaTitle }}</h2>
            <p v-if="!schemaProps.length" class="empty-fields" data-test="schema-empty">
              {{ tr('編集可能な設定項目はありません。') }}
            </p>

            <div
              v-for="prop in schemaProps"
              :key="prop.key"
              class="form-field"
              :data-test="`schema-field-${prop.key}`"
            >
              <div class="field-label-row">
                <label class="field-label" :for="prop.kind !== 'unsupported' ? fieldId(prop.key) : undefined">
                  {{ localizedSchemaPropTitle(prop, locale) }}
                  <span v-if="prop.required" class="req-mark" :title="tr('必須項目')">*</span>
                </label>
                <span v-if="prop.nullable" class="tag-nullable" data-test="nullable-tag">{{ tr('null 可') }}</span>
                <span
                  v-else-if="prop.kind === 'unsupported'"
                  class="tag-unsupported"
                  data-test="unsupported-tag"
                >
                  {{ tr('非対応:') }} {{  prop.rawType  }}
                </span>
              </div>

              <p v-if="localizedSchemaPropDescription(prop, locale)" class="field-desc">{{ localizedSchemaPropDescription(prop, locale) }}</p>
              <p
                v-if="prop.hasDefault && prop.kind !== 'boolean'"
                class="field-default"
                :data-test="`default-${prop.key}`"
              >
                {{ tr('初期値:') }} {{  prop.default === null ? 'null' : JSON.stringify(prop.default)  }}
              </p>

              <template v-if="prop.kind === 'string'">
                <input
                  type="text"
                  class="form-input"
                  :id="fieldId(prop.key)"
                  :value="textModels[prop.key] ?? ''"
                  @input="onStringInput(prop.key, $event)"
                />
                <p v-if="prop.nullable" class="field-note" data-test="nullable-hint">
                  {{ tr('空欄のまま保存すると未設定 (null) として保存されます。') }}
                </p>
              </template>

              <template v-else-if="prop.kind === 'integer'">
                <input
                  type="number"
                  inputmode="numeric"
                  step="1"
                  class="form-input"
                  :id="fieldId(prop.key)"
                  :value="intModels[prop.key] ?? ''"
                  :min="prop.minimum"
                  :max="prop.maximum"
                  @input="onIntegerInput(prop.key, $event)"
                />
                <p v-if="prop.minimum !== undefined || prop.maximum !== undefined" class="field-note">
                  {{ tr('範囲:') }} {{  prop.minimum ?? tr('制限なし')  }} 〜 {{  prop.maximum ?? tr('制限なし')  }}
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
                <div v-for="i in (pathModels[prop.key] ?? []).length" :key="i" class="path-row">
                  <input
                    type="text"
                    class="form-input path-row-input"
                    :id="`${fieldId(prop.key)}-row-${i - 1}`"
                    v-model="pathModels[prop.key][i - 1]"
                    :aria-label="`${prop.title} ${i}`"
                    :data-test="`path-row-${prop.key}`"
                    @input="onPathInput(prop.key)"
                  />
                  <button
                    type="button"
                    class="btn btn-secondary btn-sm btn-icon"
                    :aria-label="tr('{0} 行 {1} を削除', { 0: (prop.title), 1: (i) })"
                    :data-test="`btn-remove-${prop.key}-${i - 1}`"
                    @click="removePathRow(prop.key, i - 1)"
                  >
                    <AppIcon name="trash" :size="14" />
                  </button>
                </div>
                <p v-if="!(pathModels[prop.key] ?? []).length" class="field-note">
                  {{ tr('項目がありません。必要な場合は追加してください。') }}
                </p>
                <button
                  type="button"
                  class="btn btn-secondary btn-sm"
                  :data-test="`btn-add-${prop.key}`"
                  @click="addPathRow(prop.key)"
                >
                  <AppIcon name="plus" :size="14" />
                  {{ tr('追加') }}
                </button>
              </div>

              <div v-else class="field-unsupported" data-test="field-unsupported">
                {{ tr('この項目はフォームで編集できません。保存時はそのまま保持されます。') }}
              </div>
            </div>

            <div v-if="preservedKeys.length" class="preserved-keys" data-test="preserved-keys">
              <div class="preserved-title">{{ tr('スキーマに含まれない保存キー (保持されます)') }}</div>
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

        <div v-else class="settings-panel">
          <div v-if="!diffData?.items?.length" class="empty-diff">{{ tr('未適用の変更はありません。') }}</div>
          <div v-else class="diff-list" id="settings-diff-list">
            <div
              v-for="item in diffData.items"
              :key="item.key"
              class="diff-item"
              :class="item.change_type"
            >
              <div class="diff-header">
                <span class="diff-type-badge" :class="item.change_type">{{ item.change_type.toUpperCase() }}</span>
                <span class="diff-key">{{ item.key }}</span>
              </div>
              <div class="diff-values">
                <div class="diff-old" data-test="diff-applied">
                  - {{  (item.applied_value ?? item.old_value) !== undefined && (item.applied_value ?? item.old_value) !== null ? JSON.stringify(item.applied_value ?? item.old_value) : tr('(なし)')  }}
                </div>
                <div class="diff-new" data-test="diff-draft">
                  + {{  (item.draft_value ?? item.new_value) !== undefined && (item.draft_value ?? item.new_value) !== null ? JSON.stringify(item.draft_value ?? item.new_value) : tr('(削除)')  }}
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="settings-footer">
          <div class="footer-actions">
            <button
              v-if="activeTab === 'edit'"
              class="btn btn-secondary"
              :disabled="!canSave"
              @click="handleSaveDraft"
              id="btn-save-draft"
            >
              {{ tr('下書き保存') }}
            </button>
            <button
              class="btn btn-primary"
              :disabled="!canApply"
              @click="handleApply"
              id="btn-apply-settings"
            >
              {{ tr('設定を適用') }}
            </button>
          </div>
          <p class="footer-note">
            {{ tr('下書きは保存後、適用するまで稼働中のプラグインには反映されません。適用するとプラグインが再起動します。') }}
          </p>
        </div>
      </template>
    </div>
  </AppShell>
</template>

<style scoped>
.plugin-settings-page {
  max-width: 960px;
}

.settings-tabs {
  display: flex;
  gap: 2px;
  border-bottom: 1px solid var(--mop-border);
  margin-bottom: 16px;
}

.tab-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 9px 14px;
  background: transparent;
  border: none;
  border-bottom: 2px solid transparent;
  color: var(--mop-text-muted);
  font-size: 13px;
  font-weight: 500;
  cursor: pointer;
  margin-bottom: -1px;
}

.tab-btn:hover {
  color: var(--mop-text);
}

.tab-btn.active {
  color: var(--mop-text);
  border-bottom-color: var(--mop-accent);
  font-weight: 650;
}

.diff-count-badge {
  background: var(--mop-accent-soft);
  color: var(--mop-accent);
  font-size: 10.5px;
  font-family: var(--font-mono);
  padding: 1px 5px;
  border-radius: var(--mop-radius-sm);
}

.settings-panel {
  background: var(--mop-surface);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-lg);
  padding: 20px;
  display: flex;
  flex-direction: column;
  gap: 18px;
  margin-bottom: 16px;
}

.loading-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
  padding: 36px 12px;
  color: var(--mop-text-muted);
  font-size: 12.5px;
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

.schema-name {
  font-size: 15px;
  font-weight: 650;
  margin: 0;
}

.schema-error {
  border: 1px solid var(--mop-danger-border);
  background: var(--mop-danger-soft);
  color: var(--mop-danger);
  border-radius: var(--mop-radius);
  padding: 12px 14px;
  font-size: 12.5px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.schema-error p {
  margin: 0;
}

.schema-error-note {
  color: var(--mop-text-muted);
  font-size: 11.5px;
}

.empty-fields,
.empty-diff {
  margin: 0;
  color: var(--mop-text-muted);
  font-size: 12.5px;
  padding: 12px 0;
}

.form-field {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding-bottom: 16px;
  border-bottom: 1px solid var(--mop-border);
}

.form-field:last-of-type {
  border-bottom: none;
  padding-bottom: 0;
}

.field-label-row {
  display: flex;
  align-items: center;
  gap: 7px;
  flex-wrap: wrap;
}

.field-label {
  font-size: 13px;
  font-weight: 600;
}

.req-mark {
  color: var(--mop-danger);
}

.tag-nullable,
.tag-unsupported {
  font-size: 10.5px;
  padding: 1px 5px;
  border-radius: var(--mop-radius-sm);
  background: var(--mop-surface-raised);
  color: var(--mop-text-muted);
  border: 1px solid var(--mop-border);
}

.tag-unsupported {
  color: var(--mop-warning);
  border-color: var(--mop-warning-border);
  background: var(--mop-warning-soft);
}

.field-desc {
  margin: 0;
  font-size: 12px;
  color: var(--mop-text-muted);
  line-height: 1.55;
}

.field-default,
.field-note {
  margin: 0;
  font-size: 11.5px;
  color: var(--mop-text-dim);
}

.toggle-row {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  cursor: pointer;
  font-size: 12px;
  color: var(--mop-text-muted);
}

.toggle-input {
  width: 16px;
  height: 16px;
  accent-color: var(--mop-accent);
}

.path-editor {
  display: flex;
  flex-direction: column;
  gap: 7px;
}

.path-row {
  display: flex;
  gap: 7px;
}

.path-row-input {
  flex: 1;
  min-width: 0;
}

.btn-icon {
  width: 34px;
  padding: 0;
  flex: 0 0 auto;
}

.field-unsupported {
  font-size: 12px;
  color: var(--mop-text-muted);
  background: var(--mop-bg);
  border: 1px dashed var(--mop-border-strong);
  border-radius: var(--mop-radius);
  padding: 10px 12px;
}

.preserved-keys {
  border-top: 1px solid var(--mop-border);
  padding-top: 14px;
  font-size: 11.5px;
  color: var(--mop-text-muted);
}

.preserved-title {
  margin-bottom: 6px;
}

.preserved-list {
  list-style: none;
  padding: 0;
  margin: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 5px;
}

.preserved-key code {
  background: var(--mop-bg);
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius-sm);
  padding: 2px 5px;
  font-size: 11px;
}

.diff-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.diff-item {
  border: 1px solid var(--mop-border);
  border-radius: var(--mop-radius);
  overflow: hidden;
  font-size: 12px;
}

.diff-header {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 10px;
  background: var(--mop-surface-raised);
  border-bottom: 1px solid var(--mop-border);
}

.diff-type-badge {
  font-size: 10px;
  font-weight: 700;
  padding: 1px 5px;
  border-radius: var(--mop-radius-sm);
  background: var(--mop-info-soft);
  color: var(--mop-info);
}

.diff-type-badge.deleted { background: var(--mop-danger-soft); color: var(--mop-danger); }
.diff-type-badge.added { background: var(--mop-success-soft); color: var(--mop-success); }
.diff-type-badge.modified { background: var(--mop-warning-soft); color: var(--mop-warning); }

.diff-key {
  font-family: var(--font-mono);
  font-size: 11.5px;
  overflow-wrap: anywhere;
}

.diff-values {
  display: flex;
  flex-direction: column;
  font-family: var(--font-mono);
  font-size: 11.5px;
}

.diff-old,
.diff-new {
  padding: 7px 10px;
  overflow-wrap: anywhere;
}

.diff-old {
  background: var(--mop-danger-soft);
  color: var(--mop-danger);
}

.diff-new {
  background: var(--mop-success-soft);
  color: var(--mop-success);
}

.settings-footer {
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.footer-actions {
  display: flex;
  justify-content: flex-end;
  gap: 10px;
}

.footer-note {
  margin: 0;
  font-size: 11.5px;
  color: var(--mop-text-dim);
  text-align: right;
}

@media (max-width: 600px) {
  .settings-panel {
    padding: 14px;
  }

  .footer-actions {
    flex-direction: column-reverse;
  }

  .footer-actions .btn {
    width: 100%;
  }

  .footer-note {
    text-align: left;
  }
}
</style>
