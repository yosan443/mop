import { defineStore } from 'pinia';
import { ref, computed } from 'vue';
import { locale, t } from '../i18n';
import { apiError, errorText } from '../apiError';

export interface PluginPermission {
  plugin_id: string;
  capability: string;
  value_json: string;
  granted_by: string;
  granted_at: string;
}

export interface PluginRuntimeStatus {
  watching?: boolean;
  watched_dirs?: number;
  last_event_at?: string | null;
  files_processed?: number;
  started_at?: string;
  error?: string | null;
}

export interface PluginItem {
  id: string;
  name: string;
  version: string;
  api_version: string;
  enabled: boolean;
  state: 'installed' | 'enabled' | 'running' | 'degraded' | 'disabled';
  installed_at: string;
  updated_at: string;
  manifest_json?: string;
  permissions?: PluginPermission[];
  applied_settings?: Record<string, any>;
  runtime_status?: PluginRuntimeStatus | null;
  runtime_status_error?: string | null;
}

export interface SettingsDiffItem {
  key: string;
  applied_value?: any;
  draft_value?: any;
  old_value?: any;
  new_value?: any;
  change_type: 'added' | 'modified' | 'deleted' | 'unchanged';
}

export interface SettingsDiff {
  plugin_id: string;
  items: SettingsDiffItem[];
}

export interface PluginNavConfig {
  title: string;
  icon: string;
}

export interface PluginUiConfig {
  entry: string;
  element: string;
  routes?: string[];
  nav?: PluginNavConfig | null;
}

export interface PluginManifestI18n {
  name?: string;
  description?: string;
  nav_title?: string;
}

export interface PluginManifest {
  id: string;
  name: string;
  version: string;
  api_version: string;
  ui?: PluginUiConfig | null;
  backend?: { exec: string } | null;
  capabilities?: Record<string, any>;
  description?: string;
  i18n?: Record<string, PluginManifestI18n>;
}

export function parsePluginManifest(plugin: PluginItem): PluginManifest | null {
  if (!plugin.manifest_json) return null;
  try {
    return JSON.parse(plugin.manifest_json) as PluginManifest;
  } catch {
    return null;
  }
}


export function localizedPluginValue(
  plugin: PluginItem,
  field: 'name' | 'description' | 'nav_title',
  fallback: string,
): string {
  const manifest = parsePluginManifest(plugin);
  const localized = manifest?.i18n?.[locale.value]?.[field];
  return localized || fallback;
}

export function localizedPluginName(plugin: PluginItem): string {
  const manifest = parsePluginManifest(plugin);
  return localizedPluginValue(plugin, 'name', manifest?.name || plugin.name);
}

export function localizedPluginDescription(plugin: PluginItem): string {
  const manifest = parsePluginManifest(plugin);
  return localizedPluginValue(plugin, 'description', manifest?.description || '');
}

export function localizedPluginNavTitle(plugin: PluginItem): string {
  const manifest = parsePluginManifest(plugin);
  return localizedPluginValue(plugin, 'nav_title', manifest?.ui?.nav?.title || manifest?.name || plugin.name);
}

export function normalizePluginRoute(route: string): string {
  const trimmed = route.trim();
  if (!trimmed) return '';
  const withSlash = trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
  return withSlash.length > 1 ? withSlash.replace(/\/+$/, '') : withSlash;
}

export function pluginRoutes(plugin: PluginItem): string[] {
  const manifest = parsePluginManifest(plugin);
  const routes = manifest?.ui?.routes ?? [];
  return routes.map(normalizePluginRoute).filter((r) => r && r !== '/');
}

export function pluginPrimaryRoute(plugin: PluginItem): string | null {
  return pluginRoutes(plugin)[0] ?? null;
}

export function resolvePluginByPath(plugins: PluginItem[], path: string): PluginItem | null {
  const normalized = normalizePluginRoute(path);
  for (const plugin of plugins) {
    if (!plugin.enabled) continue;
    if (!pluginRoutes(plugin).includes(normalized)) continue;
    const manifest = parsePluginManifest(plugin);
    if (manifest?.ui?.entry && manifest.ui.element) return plugin;
  }
  return null;
}

export function pluginHasUi(plugin: PluginItem): boolean {
  const manifest = parsePluginManifest(plugin);
  return !!manifest?.ui?.entry && !!manifest.ui.element;
}

export const usePluginStore = defineStore('plugins', () => {
  const plugins = ref<PluginItem[]>([]);
  const loading = ref(false);
  const error = ref<string | null>(null);

  const uiPlugins = computed(() => {
    return plugins.value.filter((p) => p.enabled && pluginHasUi(p));
  });

  async function fetchPlugins() {
    loading.value = true;
    error.value = null;
    try {
      const res = await fetch('/api/v1/plugins');
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw apiError(res.status, data, 'プラグイン一覧の取得に失敗しました', 'Failed to load plugins');
      }
      plugins.value = data as PluginItem[];
    } catch (err: any) {
      error.value = errorText(err, 'プラグイン一覧の取得に失敗しました', 'Failed to load plugins');
    } finally {
      loading.value = false;
    }
  }

  async function enablePlugin(id: string) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/enable`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
    });
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw apiError(res.status, errData, '有効化に失敗しました', 'Failed to enable the plugin');
    }
    await fetchPlugins();
    return await res.json();
  }

  async function disablePlugin(id: string) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/disable`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
    });
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw apiError(res.status, errData, '無効化に失敗しました', 'Failed to disable the plugin');
    }
    await fetchPlugins();
    return await res.json();
  }

  async function getSettings(id: string) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/settings`);
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw apiError(res.status, errData, '設定の取得に失敗しました', 'Failed to load settings');
    }
    return await res.json();
  }

  async function saveSettings(id: string, settings: Record<string, any>) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/settings`, {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ settings }),
    });
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw apiError(res.status, errData, '設定の保存に失敗しました', 'Failed to save settings');
    }
    return await res.json() as SettingsDiff;
  }

  async function getSettingsDiff(id: string) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/settings/diff`);
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw apiError(res.status, errData, '差分の取得に失敗しました', 'Failed to load the diff');
    }
    return await res.json() as SettingsDiff;
  }

  async function applySettings(id: string) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/settings/apply`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
    });
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw apiError(res.status, errData, '設定の適用に失敗しました', 'Failed to apply settings');
    }
    await fetchPlugins();
    return await res.json();
  }

  async function callRpc(id: string, method: string, params?: any) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/rpc`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        jsonrpc: '2.0',
        method,
        params: params ?? null,
        id: Date.now(),
      }),
    });
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw apiError(res.status, errData, 'RPC呼び出しエラー', 'RPC call failed');
    }
    const rpcRes = await res.json();
    if (rpcRes.error) {
      const rpcError = rpcRes.error as { code?: number; message?: string };
      const raw = rpcError.message || JSON.stringify(rpcRes.error);
      let prefix: string | null = null;
      switch (rpcError.code) {
        case -32600:
          prefix = t('リクエストが不正です', 'Invalid request');
          break;
        case -32601:
          prefix = t('この操作は利用できません', 'This operation is not available');
          break;
        case -32602:
          prefix = t('パラメータが不正です', 'Invalid parameters');
          break;
        case -32603:
          prefix = t('プラグイン内部でエラーが発生しました', 'Plugin internal error');
          break;
        default:
          if (typeof rpcError.code === 'number' && rpcError.code <= -32000 && rpcError.code >= -32099) {
            prefix = t('プラグインでエラーが発生しました', 'Plugin error');
          }
      }
      if (!prefix) {
        throw new Error(raw);
      }
      throw new Error(`${prefix}${t('（詳細: ', ' (details: ')}${raw}${t('）', ')')}`);
    }
    return rpcRes.result;
  }

  async function refreshPlugins() {
    loading.value = true;
    error.value = null;
    try {
      const res = await fetch('/api/v1/plugins/refresh', { method: 'POST' });
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw apiError(res.status, data, 'プラグイン再スキャンに失敗しました', 'Failed to rescan plugins');
      }
      plugins.value = data as PluginItem[];
    } catch (err: any) {
      error.value = errorText(err, 'プラグイン再スキャンに失敗しました', 'Failed to rescan plugins');
    } finally {
      loading.value = false;
    }
  }

  return {
    plugins,
    loading,
    error,
    uiPlugins,
    fetchPlugins,
    refreshPlugins,
    enablePlugin,
    disablePlugin,
    getSettings,
    saveSettings,
    getSettingsDiff,
    applySettings,
    callRpc,
  };
});
