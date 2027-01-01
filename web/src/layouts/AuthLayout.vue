<script setup lang="ts">
import { useThemeStore } from '../stores/theme';
import AppIcon from '../components/AppIcon.vue';
import LanguageSwitcher from '../components/LanguageSwitcher.vue';
import { t } from '../i18n';

defineProps<{ title: string; description?: string }>();
const themeStore = useThemeStore();
</script>

<template>
  <main class="auth-page">
    <div class="auth-controls">
      <LanguageSwitcher />
      <button
        type="button"
        class="auth-theme-toggle"
        :aria-label="
          themeStore.theme === 'dark'
            ? t('ライトテーマに切り替え', 'Switch to light theme')
            : t('ダークテーマに切り替え', 'Switch to dark theme')
        "
        @click="themeStore.toggle()"
      >
        <AppIcon :name="themeStore.theme === 'dark' ? 'sun' : 'moon'" :size="17" />
      </button>
    </div>
    <div class="auth-panel">
      <router-link to="/login" class="auth-brand" aria-label="mop">
        <span class="brand-word">mop</span>
        <span class="brand-meta">master-of-process</span>
      </router-link>
      <h1 class="auth-title">{{ title }}</h1>
      <p v-if="description" class="auth-desc">{{ description }}</p>
      <slot />
      <div v-if="$slots.footer" class="auth-footer">
        <slot name="footer" />
      </div>
    </div>
  </main>
</template>
