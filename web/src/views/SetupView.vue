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

async function handleSetup() {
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
    errorMessage.value = errorText(err, '初期セットアップに失敗しました', 'Initial setup failed');
  } finally {
    isSubmitting.value = false;
  }
}
</script>

<template>
  <AuthLayout :title="t('初期セットアップ', 'Initial setup')" :description="t('最初の管理者アカウントを作成します', 'Create the first administrator account')">
    <div v-if="errorMessage" class="alert alert-error" id="setup-error" role="alert">
      <AppIcon name="warning" :size="17" />
      <span>{{ errorMessage }}</span>
    </div>

    <form class="form-stack" @submit.prevent="handleSetup">
      <div class="form-group">
        <label class="form-label" for="username">{{ t('管理者ユーザー名', 'Administrator username') }}</label>
        <input
          id="username"
          v-model="username"
          type="text"
          class="form-input"
          placeholder="admin"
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

      <button id="btn-submit-setup" type="submit" class="btn btn-primary btn-block" :disabled="isSubmitting">
        {{ isSubmitting ? t('作成中...', 'Creating...') : t('管理者アカウントを作成して開始', 'Create administrator account and start') }}
      </button>
    </form>
  </AuthLayout>
</template>
