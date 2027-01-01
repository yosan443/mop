<script setup lang="ts">
import { locale, setLocale, t } from '../i18n';

withDefaults(defineProps<{ selectId?: string }>(), { selectId: 'locale-select' });

function onChange(event: Event) {
  const value = (event.target as HTMLSelectElement).value;
  if (value === 'ja' || value === 'en') setLocale(value);
}
</script>

<template>
  <select
    :id="selectId"
    class="locale-select"
    :value="locale"
    :aria-label="t('表示言語', 'Display language')"
    :title="t('表示言語', 'Display language')"
    @change="onChange"
  >
    <option value="ja">日本語</option>
    <option value="en">English</option>
  </select>
</template>

<style scoped>
.locale-select {
  height: 30px;
  max-width: 104px;
  border: 1px solid var(--mop-border);
  border-radius: 5px;
  background: var(--mop-surface-inset, transparent);
  color: var(--mop-text-muted);
  font: inherit;
  font-size: 11px;
  padding: 0 6px;
  cursor: pointer;
}

.locale-select:hover,
.locale-select:focus-visible {
  color: var(--mop-text);
  border-color: var(--mop-border-strong);
  outline: none;
}
</style>
