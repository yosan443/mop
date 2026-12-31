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
const confirmPassword = ref('');
const errorMessage = ref('');
const isSubmitting = ref(false);

const minPasswordLen = computed(() => authStore.meta?.min_password_len ?? 10);

async function handleSetup() {
  errorMessage.value = '';

  if (!username.value.trim()) {
    errorMessage.value = 'ユーザー名を入力してください';
    return;
  }

  if (password.value.length < minPasswordLen.value) {
    errorMessage.value = `パスワードは ${minPasswordLen.value} 文字以上である必要があります`;
    return;
  }

  if (password.value !== confirmPassword.value) {
    errorMessage.value = 'パスワードが一致しません';
    return;
  }

  isSubmitting.value = true;
  try {
    await authStore.register(username.value.trim(), password.value);
    await router.push('/');
  } catch (err: any) {
    errorMessage.value = err.message || '初期セットアップに失敗しました';
  } finally {
    isSubmitting.value = false;
  }
}
</script>

<template>
  <AuthLayout title="初期セットアップ" description="最初の管理者アカウントを作成します">
    <div v-if="errorMessage" class="alert alert-error" id="setup-error" role="alert">
      <AppIcon name="warning" :size="17" />
      <span>{{ errorMessage }}</span>
    </div>

    <form class="form-stack" @submit.prevent="handleSetup">
      <div class="form-group">
        <label class="form-label" for="username">管理者ユーザー名</label>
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
        <label class="form-label" for="password">パスワード</label>
        <input
          id="password"
          v-model="password"
          type="password"
          class="form-input"
          :placeholder="`${minPasswordLen}文字以上`"
          required
          autocomplete="new-password"
        />
        <span class="form-help">{{ minPasswordLen }} 文字以上</span>
      </div>

      <div class="form-group">
        <label class="form-label" for="confirmPassword">パスワード (確認)</label>
        <input
          id="confirmPassword"
          v-model="confirmPassword"
          type="password"
          class="form-input"
          placeholder="パスワードを再入力"
          required
          autocomplete="new-password"
        />
      </div>

      <button id="btn-submit-setup" type="submit" class="btn btn-primary btn-block" :disabled="isSubmitting">
        {{ isSubmitting ? '作成中...' : '管理者アカウントを作成して開始' }}
      </button>
    </form>
  </AuthLayout>
</template>
