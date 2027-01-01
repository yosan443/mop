<script setup lang="ts">
import { ref, computed } from 'vue';
import { useRouter } from 'vue-router';
import { useAuthStore } from '../stores/auth';
import AuthLayout from '../layouts/AuthLayout.vue';
import AppIcon from '../components/AppIcon.vue';
import { t } from '../i18n';
import { errorText } from '../apiError';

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
    errorMessage.value = t('ユーザー名とパスワードを入力してください', 'Enter your username and password');
    return;
  }

  isSubmitting.value = true;
  try {
    await authStore.login(username.value.trim(), password.value);
    await router.push('/');
  } catch (err: any) {
    errorMessage.value = errorText(err, 'ログインに失敗しました', 'Sign-in failed');
  } finally {
    isSubmitting.value = false;
  }
}
</script>

<template>
  <AuthLayout :title="t('ログイン', 'Sign in')" :description="t('mop の管理画面にアクセスします', 'Access the mop console')">
    <div v-if="errorMessage" class="alert alert-error" id="login-error" role="alert">
      <AppIcon name="warning" :size="17" />
      <span>{{ errorMessage }}</span>
    </div>

    <form class="form-stack" @submit.prevent="handleLogin">
      <div class="form-group">
        <label class="form-label" for="username">{{ t('ユーザー名', 'Username') }}</label>
        <input
          id="username"
          v-model="username"
          type="text"
          class="form-input"
          :placeholder="t('ユーザー名', 'Username')"
          required
          autocomplete="username"
          autofocus
        />
      </div>

      <div class="form-group">
        <label class="form-label" for="password">{{ t('パスワード', 'Password') }}</label>
        <input
          id="password"
          v-model="password"
          type="password"
          class="form-input"
          :placeholder="t('パスワード', 'Password')"
          required
          autocomplete="current-password"
        />
      </div>

      <button id="btn-submit-login" type="submit" class="btn btn-primary btn-block" :disabled="isSubmitting">
        {{ isSubmitting ? t('ログイン中...', 'Signing in...') : t('ログイン', 'Sign in') }}
      </button>
    </form>

    <template v-if="canRegister" #footer>
      <p>{{ t('アカウントをお持ちでない場合は', 'Need an account?') }} <router-link to="/register">{{ t('新規登録', 'Create one') }}</router-link></p>
    </template>
  </AuthLayout>
</template>
