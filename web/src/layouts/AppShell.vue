<script setup lang="ts">
import { computed, onMounted } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { useAuthStore } from '../stores/auth';
import { usePluginStore, parsePluginManifest, pluginPrimaryRoute } from '../stores/plugins';
import { useThemeStore } from '../stores/theme';
import AppIcon from '../components/AppIcon.vue';

const authStore = useAuthStore();
const pluginStore = usePluginStore();
const themeStore = useThemeStore();
const route = useRoute();
const router = useRouter();

const isAdmin = computed(() => authStore.user?.role === 'admin');

const pluginLinks = computed(() => {
  return pluginStore.plugins
    .filter((p) => p.enabled)
    .map((p) => {
      const manifest = parsePluginManifest(p);
      const ui = manifest?.ui;
      if (!ui || !ui.nav || !ui.entry || !ui.element) return null;
      const firstRoute = pluginPrimaryRoute(p);
      if (!firstRoute) return null;
      return {
        id: p.id,
        name: manifest?.name ?? p.name,
        title: ui.nav.title || manifest?.name || p.name,
        icon: ui.nav.icon || 'plugins',
        route: firstRoute,
      };
    })
    .filter((v): v is NonNullable<typeof v> => v !== null);
});

function isActive(path: string, exact = false): boolean {
  const current = route.path;
  if (exact) return current === path;
  if (path === '/') return current === '/' || current.startsWith('/resources/');
  return current === path || current.startsWith(`${path}/`);
}

async function handleLogout() {
  await authStore.logout();
  await router.push('/login');
}

onMounted(() => {
  themeStore.apply();
  if (pluginStore.plugins.length === 0) {
    void pluginStore.fetchPlugins();
  }
});
</script>

<template>
  <div class="app-shell">
    <a class="skip-link" href="#main-content">本文へ移動</a>

    <aside class="sidebar" aria-label="メインナビゲーション">
      <router-link to="/" class="brand" aria-label="mop ホーム">
        <span class="brand-word">mop</span>
        <span class="brand-meta">master-of-process</span>
      </router-link>

      <nav class="sidebar-nav">
        <RouterLink to="/" class="nav-link" :class="{ 'is-active': isActive('/') }">
          <AppIcon name="overview" class="nav-icon" />
          <span>概要</span>
        </RouterLink>
        <RouterLink id="nav-jobs" to="/jobs" class="nav-link" :class="{ 'is-active': isActive('/jobs') }">
          <AppIcon name="jobs" class="nav-icon" />
          <span>ジョブ</span>
        </RouterLink>

        <template v-if="pluginLinks.length">
          <div class="nav-section-label">ツール</div>
          <RouterLink
            v-for="item in pluginLinks"
            :key="item.id"
            :to="item.route"
            class="nav-link"
            :class="{ 'is-active': isActive(item.route, item.route === '/') }"
          >
            <AppIcon :name="item.icon" class="nav-icon" />
            <span>{{ item.title }}</span>
          </RouterLink>
        </template>

        <template v-if="isAdmin">
          <div class="nav-section-label">管理</div>
          <RouterLink id="nav-plugins" to="/plugins" class="nav-link" :class="{ 'is-active': isActive('/plugins') }">
            <AppIcon name="plugins" class="nav-icon" />
            <span>プラグイン</span>
          </RouterLink>
          <RouterLink to="/settings" class="nav-link" :class="{ 'is-active': route.path === '/settings' }">
            <AppIcon name="settings" class="nav-icon" />
            <span>ホスト設定</span>
          </RouterLink>
          <RouterLink
            id="nav-users"
            to="/settings/users"
            class="nav-link"
            :class="{ 'is-active': route.path === '/settings/users' }"
          >
            <AppIcon name="users" class="nav-icon" />
            <span>ユーザー</span>
          </RouterLink>
          <RouterLink
            to="/settings/backup"
            class="nav-link"
            :class="{ 'is-active': route.path === '/settings/backup' }"
          >
            <AppIcon name="backup" class="nav-icon" />
            <span>バックアップ</span>
          </RouterLink>
        </template>
      </nav>

      <div class="sidebar-footer">
        <div class="user-summary">
          <div style="min-width: 0">
            <div id="current-username" class="user-name">{{ authStore.user?.username ?? '' }}</div>
            <div id="current-user-role" class="user-role">{{ authStore.user?.role ?? '' }}</div>
          </div>
        </div>
        <div class="sidebar-actions">
          <button
            id="btn-toggle-theme"
            type="button"
            class="icon-btn"
            :aria-label="themeStore.theme === 'dark' ? 'ライトテーマに切替' : 'ダークテーマに切替'"
            :title="themeStore.theme === 'dark' ? 'ライトテーマ' : 'ダークテーマ'"
            @click="themeStore.toggle()"
          >
            <AppIcon :name="themeStore.theme === 'dark' ? 'sun' : 'moon'" :size="17" />
          </button>
          <button
            id="btn-logout"
            type="button"
            class="icon-btn"
            aria-label="ログアウト"
            title="ログアウト"
            @click="handleLogout"
          >
            <AppIcon name="logout" :size="17" />
          </button>
        </div>
      </div>
    </aside>

    <header class="mobile-topbar">
      <router-link to="/" class="brand" aria-label="mop ホーム">
        <span class="brand-word">mop</span>
      </router-link>
      <div class="mobile-topbar-actions">
        <button
          type="button"
          class="icon-btn"
          :aria-label="themeStore.theme === 'dark' ? 'ライトテーマに切替' : 'ダークテーマに切替'"
          @click="themeStore.toggle()"
        >
          <AppIcon :name="themeStore.theme === 'dark' ? 'sun' : 'moon'" :size="17" />
        </button>
        <button type="button" class="icon-btn" aria-label="ログアウト" @click="handleLogout">
          <AppIcon name="logout" :size="17" />
        </button>
      </div>
    </header>

    <main id="main-content" class="app-main">
      <slot />
    </main>

    <nav class="mobile-bottom-nav" aria-label="モバイルナビゲーション">
      <RouterLink to="/" class="mobile-nav-link" :class="{ 'router-link-active': isActive('/') }">
        <AppIcon name="overview" :size="19" />
        <span>概要</span>
      </RouterLink>
      <RouterLink to="/jobs" class="mobile-nav-link" :class="{ 'router-link-active': isActive('/jobs') }">
        <AppIcon name="jobs" :size="19" />
        <span>ジョブ</span>
      </RouterLink>
      <template v-if="isAdmin">
        <RouterLink
          to="/plugins"
          class="mobile-nav-link"
          :class="{ 'router-link-active': isActive('/plugins') }"
        >
          <AppIcon name="plugins" :size="19" />
          <span>プラグイン</span>
        </RouterLink>
        <RouterLink
          to="/settings"
          class="mobile-nav-link"
          :class="{ 'router-link-active': route.path.startsWith('/settings') }"
        >
          <AppIcon name="settings" :size="19" />
          <span>設定</span>
        </RouterLink>
      </template>
    </nav>
  </div>
</template>
