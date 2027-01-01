<script setup lang="ts">
import { computed, onMounted } from 'vue';
import { useRoute, useRouter } from 'vue-router';
import { useAuthStore } from '../stores/auth';
import { usePluginStore, parsePluginManifest, pluginPrimaryRoute, localizedPluginName, localizedPluginNavTitle } from '../stores/plugins';
import { useThemeStore } from '../stores/theme';
import AppIcon from '../components/AppIcon.vue';
import LanguageSwitcher from '../components/LanguageSwitcher.vue';
import { t } from '../i18n';

const authStore = useAuthStore();
const pluginStore = usePluginStore();
const themeStore = useThemeStore();
const route = useRoute();
const router = useRouter();

const isAdmin = computed(() => authStore.user?.role === 'admin');
const roleLabel = computed(() => {
  const role = authStore.user?.role;
  if (role === 'admin') return t('管理者', 'Administrator');
  if (role === 'operator') return t('操作者', 'Operator');
  if (role === 'viewer') return t('閲覧者', 'Viewer');
  return role ?? '';
});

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
        name: localizedPluginName(p),
        title: localizedPluginNavTitle(p),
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
    <a class="skip-link" href="#main-content">{{  t('本文へ移動', 'Skip to content')  }}</a>

    <aside class="sidebar" :aria-label="t('メインナビゲーション', 'Main navigation')">
      <router-link to="/" class="brand" :aria-label="t('mop ホーム', 'mop home')">
        <span class="brand-word">mop</span>
        <span class="brand-meta">master-of-process</span>
      </router-link>

      <nav class="sidebar-nav">
        <RouterLink to="/" class="nav-link" :class="{ 'is-active': isActive('/') }">
          <AppIcon name="overview" class="nav-icon" />
          <span>{{  t('概要', 'Overview')  }}</span>
        </RouterLink>
        <RouterLink id="nav-jobs" to="/jobs" class="nav-link" :class="{ 'is-active': isActive('/jobs') }">
          <AppIcon name="jobs" class="nav-icon" />
          <span>{{  t('ジョブ', 'Jobs')  }}</span>
        </RouterLink>

        <template v-if="pluginLinks.length">
          <div class="nav-section-label">{{  t('ツール', 'Tools')  }}</div>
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
          <div class="nav-section-label">{{  t('管理', 'Administration')  }}</div>
          <RouterLink id="nav-plugins" to="/plugins" class="nav-link" :class="{ 'is-active': isActive('/plugins') }">
            <AppIcon name="plugins" class="nav-icon" />
            <span>{{  t('プラグイン', 'Plugins')  }}</span>
          </RouterLink>
          <RouterLink to="/settings" class="nav-link" :class="{ 'is-active': route.path === '/settings' }">
            <AppIcon name="settings" class="nav-icon" />
            <span>{{  t('ホスト設定', 'Host settings')  }}</span>
          </RouterLink>
          <RouterLink
            id="nav-users"
            to="/settings/users"
            class="nav-link"
            :class="{ 'is-active': route.path === '/settings/users' }"
          >
            <AppIcon name="users" class="nav-icon" />
            <span>{{  t('ユーザー', 'Users')  }}</span>
          </RouterLink>
          <RouterLink
            to="/settings/backup"
            class="nav-link"
            :class="{ 'is-active': route.path === '/settings/backup' }"
          >
            <AppIcon name="backup" class="nav-icon" />
            <span>{{  t('バックアップ', 'Backup')  }}</span>
          </RouterLink>
        </template>
      </nav>

      <div class="sidebar-footer">
        <div class="user-summary">
          <div style="min-width: 0">
            <div id="current-username" class="user-name">{{ authStore.user?.username ?? '' }}</div>
            <div id="current-user-role" class="user-role">{{ roleLabel }}</div>
          </div>
        </div>
        <div class="sidebar-actions">
          <LanguageSwitcher select-id="locale-select-desktop" />
          <button
            id="btn-toggle-theme"
            type="button"
            class="icon-btn"
            :aria-label="themeStore.theme === 'dark' ? t('ライトテーマに切替', 'Switch to light theme') : t('ダークテーマに切替', 'Switch to dark theme')"
            :title="themeStore.theme === 'dark' ? t('ライトテーマ', 'Light theme') : t('ダークテーマ', 'Dark theme')"
            @click="themeStore.toggle()"
          >
            <AppIcon :name="themeStore.theme === 'dark' ? 'sun' : 'moon'" :size="17" />
          </button>
          <button
            id="btn-logout"
            type="button"
            class="icon-btn"
            :aria-label="t('ログアウト', 'Sign out')"
            :title="t('ログアウト', 'Sign out')"
            @click="handleLogout"
          >
            <AppIcon name="logout" :size="17" />
          </button>
        </div>
      </div>
    </aside>

    <header class="mobile-topbar">
      <router-link to="/" class="brand" :aria-label="t('mop ホーム', 'mop home')">
        <span class="brand-word">mop</span>
      </router-link>
      <div class="mobile-topbar-actions">
        <LanguageSwitcher select-id="locale-select-mobile" />
        <button
          type="button"
          class="icon-btn"
          :aria-label="themeStore.theme === 'dark' ? t('ライトテーマに切替', 'Switch to light theme') : t('ダークテーマに切替', 'Switch to dark theme')"
          @click="themeStore.toggle()"
        >
          <AppIcon :name="themeStore.theme === 'dark' ? 'sun' : 'moon'" :size="17" />
        </button>
        <button type="button" class="icon-btn" :aria-label="t('ログアウト', 'Sign out')" @click="handleLogout">
          <AppIcon name="logout" :size="17" />
        </button>
      </div>
    </header>

    <main id="main-content" class="app-main">
      <slot />
    </main>

    <nav class="mobile-bottom-nav" :aria-label="t('モバイルナビゲーション', 'Mobile navigation')">
      <RouterLink to="/" class="mobile-nav-link" :class="{ 'router-link-active': isActive('/') }">
        <AppIcon name="overview" :size="19" />
        <span>{{  t('概要', 'Overview')  }}</span>
      </RouterLink>
      <RouterLink to="/jobs" class="mobile-nav-link" :class="{ 'router-link-active': isActive('/jobs') }">
        <AppIcon name="jobs" :size="19" />
        <span>{{  t('ジョブ', 'Jobs')  }}</span>
      </RouterLink>
      <template v-if="isAdmin">
        <RouterLink
          to="/plugins"
          class="mobile-nav-link"
          :class="{ 'router-link-active': isActive('/plugins') }"
        >
          <AppIcon name="plugins" :size="19" />
          <span>{{  t('プラグイン', 'Plugins')  }}</span>
        </RouterLink>
        <RouterLink
          to="/settings"
          class="mobile-nav-link"
          :class="{ 'router-link-active': route.path.startsWith('/settings') }"
        >
          <AppIcon name="settings" :size="19" />
          <span>{{  t('設定', 'Settings')  }}</span>
        </RouterLink>
      </template>
    </nav>
  </div>
</template>
