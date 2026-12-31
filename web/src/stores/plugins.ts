import { defineStore } from 'pinia';
import { ref, computed } from 'vue';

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

export interface PluginManifest {
  id: string;
  name: string;
  version: string;
  api_version: string;
  ui?: PluginUiConfig | null;
  backend?: { exec: string } | null;
  capabilities?: Record<string, any>;
  description?: string;
}

export function parsePluginManifest(plugin: PluginItem): PluginManifest | null {
  if (!plugin.manifest_json) return null;
  try {
    return JSON.parse(plugin.manifest_json) as PluginManifest;
  } catch {
    return null;
  }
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
      if (!res.ok) {
        throw new Error(`Failed to fetch plugins (${res.status})`);
      }
      const data = await res.json();
      plugins.value = data;
    } catch (err: any) {
      error.value = err.message || 'プラグイン一覧の取得に失敗しました';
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
      throw new Error(errData.error?.message || `有効化に失敗しました (${res.status})`);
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
      throw new Error(errData.error?.message || `無効化に失敗しました (${res.status})`);
    }
    await fetchPlugins();
    return await res.json();
  }

  async function getSettings(id: string) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/settings`);
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw new Error(errData.error?.message || `設定の取得に失敗しました (${res.status})`);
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
      throw new Error(errData.error?.message || `設定の保存に失敗しました (${res.status})`);
    }
    return await res.json() as SettingsDiff;
  }

  async function getSettingsDiff(id: string) {
    const res = await fetch(`/api/v1/plugins/${encodeURIComponent(id)}/settings/diff`);
    if (!res.ok) {
      const errData = await res.json().catch(() => ({}));
      throw new Error(errData.error?.message || `差分の取得に失敗しました (${res.status})`);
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
      throw new Error(errData.error?.message || `設定の適用に失敗しました (${res.status})`);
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
      throw new Error(errData.error?.message || `RPC呼び出しエラー (${res.status})`);
    }
    const rpcRes = await res.json();
    if (rpcRes.error) {
      throw new Error(rpcRes.error.message || JSON.stringify(rpcRes.error));
    }
    return rpcRes.result;
  }

  async function refreshPlugins() {
    loading.value = true;
    error.value = null;
    try {
      const res = await fetch('/api/v1/plugins/refresh', { method: 'POST' });
      if (!res.ok) {
        throw new Error(`Failed to refresh plugins (${res.status})`);
      }
      const data = await res.json();
      plugins.value = data;
    } catch (err: any) {
      error.value = err.message || 'プラグイン再スキャンに失敗しました';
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
