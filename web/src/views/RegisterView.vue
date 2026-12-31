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

async function handleRegister() {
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
    errorMessage.value = err.message || 'アカウント作成に失敗しました';
  } finally {
    isSubmitting.value = false;
  }
}
</script>

<template>
  <AuthLayout title="新規ユーザー登録" description="mop アカウントを作成します (既定権限: 閲覧者)">
    <div v-if="errorMessage" class="alert alert-error" id="register-error" role="alert">
      <AppIcon name="warning" :size="17" />
      <span>{{ errorMessage }}</span>
    </div>

    <form class="form-stack" @submit.prevent="handleRegister">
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

      <button id="btn-submit-register" type="submit" class="btn btn-primary btn-block" :disabled="isSubmitting">
        {{ isSubmitting ? '登録中...' : 'アカウントを作成' }}
      </button>
    </form>

    <template #footer>
      <p>既にアカウントをお持ちの場合は <router-link to="/login">ログイン</router-link></p>
    </template>
  </AuthLayout>
</template>
