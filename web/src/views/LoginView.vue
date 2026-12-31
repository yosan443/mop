<script setup lang="ts">
import { ref, computed } from 'vue';
import { useRouter } from 'vue-router';
import { useAuthStore } from '../stores/auth';
import AuthLayout from '../layouts/AuthLayout.vue';
import AppIcon from '../components/AppIcon.vue';

const router = useRouter();
const authStore = useAuthStore();

const username = ref('');
const password = ref('');
const errorMessage = ref('');
const isSubmitting = ref(false);

const canRegister = computed(() => authStore.meta?.registration === 'open');

async function handleLogin() {
  errorMessage.value = '';

  if (!username.value.trim() || !password.value) {
    errorMessage.value = 'ユーザー名とパスワードを入力してください';
    return;
  }

  isSubmitting.value = true;
  try {
    await authStore.login(username.value.trim(), password.value);
    await router.push('/');
  } catch (err: any) {
    errorMessage.value = err.message || 'ログインに失敗しました';
  } finally {
    isSubmitting.value = false;
  }
}
</script>

<template>
  <AuthLayout title="ログイン" description="mop の管理画面にアクセスします">
    <div v-if="errorMessage" class="alert alert-error" id="login-error" role="alert">
      <AppIcon name="warning" :size="17" />
      <span>{{ errorMessage }}</span>
    </div>

    <form class="form-stack" @submit.prevent="handleLogin">
      <div class="form-group">
        <label class="form-label" for="username">ユーザー名</label>
        <input
          id="username"
          v-model="username"
          type="text"
          class="form-input"
          placeholder="ユーザー名"
          required
          autocomplete="username"
          autofocus
        />
      </div>

      <div class="form-group">
        <label class="form-label" for="password">パスワード</label>
        <input
          id="password"
          v-model="password"
          type="password"
          class="form-input"
          placeholder="パスワード"
          required
          autocomplete="current-password"
        />
      </div>

      <button id="btn-submit-login" type="submit" class="btn btn-primary btn-block" :disabled="isSubmitting">
        {{ isSubmitting ? 'ログイン中...' : 'ログイン' }}
      </button>
    </form>

    <template v-if="canRegister" #footer>
      <p>アカウントをお持ちでない場合は <router-link to="/register">新規登録</router-link></p>
    </template>
  </AuthLayout>
</template>
