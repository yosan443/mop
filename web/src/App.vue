<script setup lang="ts">
import { onMounted } from 'vue';
import { useAuthStore } from './stores/auth';
import { useThemeStore } from './stores/theme';
import { t } from './i18n';

useThemeStore();

const authStore = useAuthStore();

onMounted(async () => {
  if (!authStore.isInitialized) {
    await authStore.initialize();
  }
});
</script>

<template>
  <div v-if="!authStore.isInitialized" class="global-loading">
    <div class="spinner"></div>
    <div class="loading-text">{{ t('読み込み中...', 'Loading...') }}</div>
  </div>
  <router-view v-else />
</template>

<style scoped>
.global-loading {
  min-height: 100vh;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 1.5rem;
  background: var(--mop-bg);
}

.spinner {
  width: 40px;
  height: 40px;
  border: 2px solid var(--mop-border);
  border-top-color: var(--mop-accent);
  border-radius: 50%;
  animation: spin 0.8s linear infinite;
}

.loading-text {
  font-size: 0.875rem;
  color: var(--mop-text-muted);
  font-weight: 500;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
