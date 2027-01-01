<script setup lang="ts">
import { locale, tr } from '../i18n';
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import { useRoute } from 'vue-router';
import { useAuthStore } from '../stores/auth';
import { useThemeStore } from '../stores/theme';
import {
  usePluginStore,
  PluginItem,
  parsePluginManifest,
  resolvePluginByPath,
  localizedPluginName,
} from '../stores/plugins';
import AppShell from '../layouts/AppShell.vue';
import AppIcon from '../components/AppIcon.vue';

const route = useRoute();
const authStore = useAuthStore();
const themeStore = useThemeStore();
const pluginStore = usePluginStore();

const containerRef = ref<HTMLDivElement | null>(null);
let mountedElement: HTMLElement | null = null;
let mountedPluginId: string | null = null;

const plugin = ref<PluginItem | null>(null);
const loading = ref(true);
const errorMessage = ref<string | null>(null);

const backTarget = computed(() =>
  authStore.user?.role === 'admin' ? '/plugins' : '/'
);

function syncContextTheme(theme: 'dark' | 'light') {
  const el: any = mountedElement;
  if (el?.context) {
    el.context.theme = theme;
  }
}

function onThemeEvent(e: Event) {
  const detail = (e as CustomEvent).detail;
  if (detail?.theme === 'dark' || detail?.theme === 'light') {
    syncContextTheme(detail.theme);
  }
}

function syncContextLocale(nextLocale: 'ja' | 'en') {
  const el: any = mountedElement;
  if (el?.context) {
    el.context.locale = nextLocale;
  }
  window.dispatchEvent(new CustomEvent('mop:locale', { detail: { locale: nextLocale } }));
}

async function loadAndMountPlugin() {
  loading.value = true;
  errorMessage.value = null;

  if (!pluginStore.plugins.length) {
    await pluginStore.fetchPlugins();
  }

  const p = resolvePluginByPath(pluginStore.plugins, route.path);
  if (!p) {
    plugin.value = null;
    errorMessage.value = tr('このページに対応するプラグインが見つかりません。プラグインが有効化されているか確認してください。');
    loading.value = false;
    return;
  }

  plugin.value = p;
  if (mountedPluginId === p.id && mountedElement) {
    loading.value = false;
    return;
  }

  const manifest = parsePluginManifest(p);
  const uiEntry = manifest?.ui?.entry ?? 'ui/index.js';
  const uiElement = manifest?.ui?.element ?? `mop-plugin-${p.id.replace('mop.', '').replace(/\./g, '-')}`;
  const entryUrl = `/api/v1/plugins/${encodeURIComponent(p.id)}/ui/${uiEntry}?v=${encodeURIComponent(p.version)}`;

  try {
    if (!customElements.get(uiElement)) {
      await import(/* @vite-ignore */ entryUrl);
    }
    await customElements.whenDefined(uiElement);

    if (containerRef.value) {
      if (mountedElement) {
        mountedElement.remove();
        mountedElement = null;
      }
      containerRef.value.replaceChildren();
      const customEl: any = document.createElement(uiElement);
      mountedElement = customEl;
      mountedPluginId = p.id;

      const context = {
        pluginId: p.id,
        apiBaseUrl: `/api/v1/plugins/${encodeURIComponent(p.id)}/rpc`,
        currentUser: authStore.user
          ? {
              id: authStore.user.id,
              username: authStore.user.username,
              role: authStore.user.role,
            }
          : null,
        theme: themeStore.theme,
        locale: locale.value,
        callRpc: (method: string, params?: any) => pluginStore.callRpc(p.id, method, params),
        showNotification: (type: string, message: string) => {
          console.log(`[Plugin ${p.id}] [${type}] ${message}`);
        },
      };

      customEl.context = context;
      containerRef.value.appendChild(customEl);
      customEl.dispatchEvent(
        new CustomEvent('mop:theme', { detail: { theme: themeStore.theme } })
      );
      customEl.dispatchEvent(
        new CustomEvent('mop:locale', { detail: { locale: locale.value } })
      );
    }
  } catch (err: any) {
    errorMessage.value = tr('プラグイン UI の読み込みに失敗しました: {0}', { 0: (err.message || String(err)) });
  } finally {
    loading.value = false;
  }
}

function reloadPluginUi() {
  window.location.reload();
}

onMounted(() => {
  window.addEventListener('mop:theme', onThemeEvent);
  loadAndMountPlugin();
});

onUnmounted(() => {
  window.removeEventListener('mop:theme', onThemeEvent);
  if (mountedElement) {
    mountedElement.remove();
    mountedElement = null;
  }
});

watch(
  () => route.path,
  () => {
    loadAndMountPlugin();
  }
);

watch(
  () => locale.value,
  (nextLocale) => {
    syncContextLocale(nextLocale);
  }
);
</script>

<template>
  <AppShell>
    <div class="page plugin-view-page">
      <div class="plugin-view-bar">
        <div class="plugin-view-title">
          <router-link :to="backTarget" class="btn btn-ghost btn-sm" id="btn-back-plugins">
            <AppIcon name="chevron-left" :size="15" />
            {{ tr('戻る') }}
          </router-link>
          <div v-if="plugin" class="plugin-name-group">
            <h1 class="plugin-view-name">{{ localizedPluginName(plugin) }}</h1>
            <span class="version-tag">v{{ plugin.version }}</span>
          </div>
        </div>
        <button
          class="btn btn-secondary btn-sm"
          :disabled="loading"
          id="btn-reload-plugin-ui"
          @click="reloadPluginUi"
        >
          <AppIcon name="refresh" :size="14" />
          {{ tr('再読み込み') }}
        </button>
      </div>

      <div v-if="errorMessage" class="alert alert-error" role="alert">
        <AppIcon name="warning" :size="17" />
        <span>{{ errorMessage }}</span>
      </div>

      <div v-if="loading" class="loading-state">
        <div class="spinner"></div>
        <p>{{ tr('プラグイン UI を読み込み中...') }}</p>
      </div>

      <div ref="containerRef" id="plugin-custom-element-mount" class="plugin-mount-point"></div>
    </div>
  </AppShell>
</template>

<style scoped>
.plugin-view-page {
  max-width: 1240px;
}

.plugin-view-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-wrap: wrap;
}

.plugin-view-title {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.plugin-name-group {
  display: flex;
  align-items: baseline;
  gap: 8px;
}

.plugin-view-name {
  font-size: 18px;
  font-weight: 650;
  margin: 0;
}

.version-tag {
  font-size: 11px;
  color: var(--mop-text-dim);
  font-family: var(--font-mono);
}

.loading-state {
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding: 48px 16px;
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

.plugin-mount-point {
  width: 100%;
}
</style>
