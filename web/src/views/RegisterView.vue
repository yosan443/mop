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
const confirmPassword = ref('');
const errorMessage = ref('');
const isSubmitting = ref(false);

const minPasswordLen = computed(() => authStore.meta?.min_password_len ?? 10);

async function handleRegister() {
  errorMessage.value = '';

  if (!username.value.trim()) {
    errorMessage.value = t('ユーザー名を入力してください', 'Enter a username');
    return;
  }

  if (password.value.length < minPasswordLen.value) {
    errorMessage.value = t(
      'パスワードは {min} 文字以上である必要があります',
      'The password must be at least {min} characters long',
      { min: minPasswordLen.value },
    );
    return;
  }

  if (password.value !== confirmPassword.value) {
    errorMessage.value = t('パスワードが一致しません', 'The passwords do not match');
    return;
  }

  isSubmitting.value = true;
  try {
    await authStore.register(username.value.trim(), password.value);
    await router.push('/');
  } catch (err: any) {
    errorMessage.value = errorText(err, 'アカウント作成に失敗しました', 'Account creation failed');
  } finally {
    isSubmitting.value = false;
  }
}
</script>

<template>
  <AuthLayout :title="t('新規ユーザー登録', 'Create account')" :description="t('mop アカウントを作成します (既定権限: 閲覧者)', 'Create a mop account (default role: viewer)')">
    <div v-if="errorMessage" class="alert alert-error" id="register-error" role="alert">
      <AppIcon name="warning" :size="17" />
      <span>{{ errorMessage }}</span>
    </div>

    <form class="form-stack" @submit.prevent="handleRegister">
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
          :placeholder="t('{min}文字以上', 'At least {min} characters', { min: minPasswordLen })"
          required
          autocomplete="new-password"
        />
        <span class="form-help">{{ t('{min} 文字以上', 'At least {min} characters', { min: minPasswordLen }) }}</span>
      </div>

      <div class="form-group">
        <label class="form-label" for="confirmPassword">{{ t('パスワード (確認)', 'Confirm password') }}</label>
        <input
          id="confirmPassword"
          v-model="confirmPassword"
          type="password"
          class="form-input"
          :placeholder="t('パスワードを再入力', 'Enter the password again')"
          required
          autocomplete="new-password"
        />
      </div>

      <button id="btn-submit-register" type="submit" class="btn btn-primary btn-block" :disabled="isSubmitting">
        {{ isSubmitting ? t('登録中...', 'Creating...') : t('アカウントを作成', 'Create account') }}
      </button>
    </form>

    <template #footer>
      <p>{{ t('既にアカウントをお持ちの場合は', 'Already have an account?') }} <router-link to="/login">{{ t('ログイン', 'Sign in') }}</router-link></p>
    </template>
  </AuthLayout>
</template>
