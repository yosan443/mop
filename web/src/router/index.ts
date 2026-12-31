import { createRouter, createWebHistory, type RouteRecordRaw } from 'vue-router';
import { useAuthStore } from '../stores/auth';
import { usePluginStore, resolvePluginByPath } from '../stores/plugins';
import DashboardView from '../views/DashboardView.vue';
import ResourceDetailView from '../views/ResourceDetailView.vue';
import LoginView from '../views/LoginView.vue';
import SetupView from '../views/SetupView.vue';
import RegisterView from '../views/RegisterView.vue';
import UsersView from '../views/UsersView.vue';
import PluginsView from '../views/PluginsView.vue';
import PluginSettingsView from '../views/PluginSettingsView.vue';
import PluginContainerView from '../views/PluginContainerView.vue';
import JobsView from '../views/JobsView.vue';
import HostSettingsView from '../views/HostSettingsView.vue';
import BackupView from '../views/BackupView.vue';

const routes: RouteRecordRaw[] = [
  {
    path: '/',
    name: 'dashboard',
    component: DashboardView,
    meta: { requiresAuth: true },
  },
  {
    path: '/resources/:id',
    name: 'resource-detail',
    component: ResourceDetailView,
    meta: { requiresAuth: true },
  },
  {
    path: '/setup',
    name: 'setup',
    component: SetupView,
  },
  {
    path: '/login',
    name: 'login',
    component: LoginView,
  },
  {
    path: '/register',
    name: 'register',
    component: RegisterView,
  },
  {
    path: '/jobs',
    name: 'jobs',
    component: JobsView,
    meta: { requiresAuth: true },
  },
  {
    path: '/plugins',
    name: 'plugins',
    component: PluginsView,
    meta: { requiresAuth: true, requiresAdmin: true },
  },
  {
    path: '/plugins/:id',
    name: 'plugin-settings',
    component: PluginSettingsView,
    meta: { requiresAuth: true, requiresAdmin: true },
  },
  {
    path: '/settings',
    name: 'host-settings',
    component: HostSettingsView,
    meta: { requiresAuth: true, requiresAdmin: true },
  },
  {
    path: '/settings/users',
    name: 'users',
    component: UsersView,
    meta: { requiresAuth: true, requiresAdmin: true },
  },
  {
    path: '/settings/backup',
    name: 'backup',
    component: BackupView,
    meta: { requiresAuth: true, requiresAdmin: true },
  },
  {
    path: '/:pathMatch(.*)*',
    name: 'plugin-route',
    component: PluginContainerView,
    meta: { requiresAuth: true },
  },
];

const router = createRouter({
  history: createWebHistory(),
  routes,
});

router.beforeEach(async (to) => {
  const authStore = useAuthStore();

  if (!authStore.isInitialized) {
    await authStore.initialize();
  }

  const needsSetup = authStore.meta?.needs_setup ?? false;
  const isAuthenticated = !!authStore.user;
  const isAdmin = authStore.user?.role === 'admin';

  if (needsSetup) {
    if (to.path !== '/setup') {
      return { path: '/setup' };
    }
    return true;
  }

  if (to.path === '/setup') {
    return isAuthenticated ? { path: '/' } : { path: '/login' };
  }

  if (to.meta.requiresAuth && !isAuthenticated) {
    return { path: '/login' };
  }

  if ((to.path === '/login' || to.path === '/register') && isAuthenticated) {
    return { path: '/' };
  }

  if (to.meta.requiresAdmin && !isAdmin) {
    return { path: '/' };
  }

  if (to.name === 'plugin-route') {
    const pluginStore = usePluginStore();
    if (pluginStore.plugins.length === 0) {
      await pluginStore.fetchPlugins();
    }
    if (!resolvePluginByPath(pluginStore.plugins, to.path)) {
      return { path: '/' };
    }
  }

  return true;
});

export default router;
