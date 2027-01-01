import { defineStore } from 'pinia';
import { ref } from 'vue';
import { apiError } from '../apiError';

export type UserRole = 'admin' | 'operator' | 'viewer';

export interface User {
  id: string;
  username: string;
  role: UserRole;
  disabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface AuthMeta {
  needs_setup: boolean;
  registration: 'first_user' | 'open' | 'closed';
  min_password_len: number;
  is_fake_backend?: boolean;
}

export const useAuthStore = defineStore('auth', () => {
  const user = ref<User | null>(null);
  const meta = ref<AuthMeta | null>(null);
  const isInitialized = ref(false);
  const isLoading = ref(false);
  const error = ref<string | null>(null);

  async function fetchMeta(): Promise<AuthMeta> {
    const res = await fetch('/api/v1/auth/meta', {
      credentials: 'include',
    });
    const data: any = await res.json().catch(() => ({}));
    if (!res.ok) {
      throw apiError(res.status, data, '認証情報の取得に失敗しました', 'Failed to load authentication metadata');
    }
    meta.value = data;
    return data;
  }

  async function fetchMe(): Promise<User | null> {
    try {
      const res = await fetch('/api/v1/auth/me', {
        credentials: 'include',
      });
      if (res.status === 401) {
        user.value = null;
        return null;
      }
      const data: any = await res.json().catch(() => ({}));
      if (!res.ok) {
        throw apiError(res.status, data, 'セッションの取得に失敗しました', 'Failed to load the user session');
      }
      user.value = data;
      return data;
    } catch {
      user.value = null;
      return null;
    }
  }

  async function initialize(): Promise<void> {
    isLoading.value = true;
    try {
      await fetchMeta();
      await fetchMe();
    } finally {
      isInitialized.value = true;
      isLoading.value = false;
    }
  }

  async function login(username: string, password: string): Promise<User> {
    error.value = null;
    const res = await fetch('/api/v1/auth/login', {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
      },
      credentials: 'include',
      body: JSON.stringify({ username, password }),
    });

    const data = await res.json().catch(() => ({}));
    if (!res.ok) {
      const err = apiError(res.status, data, 'ログインに失敗しました', 'Sign-in failed');
      error.value = err.message;
      throw err;
    }

    user.value = data as User;
    if (meta.value) {
      meta.value.needs_setup = false;
    }
    return data as User;
  }

  async function register(username: string, password: string): Promise<User> {
    error.value = null;
    const res = await fetch('/api/v1/auth/register', {
      method: 'POST',
      headers: {
        'Content-Type': 'application/json',
      },
      credentials: 'include',
      body: JSON.stringify({ username, password }),
    });

    const data = await res.json().catch(() => ({}));
    if (!res.ok) {
      const err = apiError(res.status, data, 'アカウント作成に失敗しました', 'Account creation failed');
      error.value = err.message;
      throw err;
    }

    user.value = data as User;
    if (meta.value) {
      meta.value.needs_setup = false;
    }
    return data as User;
  }

  async function logout(): Promise<void> {
    await fetch('/api/v1/auth/logout', {
      method: 'POST',
      credentials: 'include',
    });
    user.value = null;
    await fetchMeta();
  }

  return {
    user,
    meta,
    isInitialized,
    isLoading,
    error,
    initialize,
    fetchMeta,
    fetchMe,
    login,
    register,
    logout,
  };
});
