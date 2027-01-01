<script setup lang="ts">
import { locale, tr } from '../i18n';
import { apiError, errorText } from '../apiError';
import { ref, onMounted, computed } from 'vue';
import { useAuthStore, type User, type UserRole } from '../stores/auth';
import AppShell from '../layouts/AppShell.vue';
import PageHeader from '../components/PageHeader.vue';
import AppIcon from '../components/AppIcon.vue';

const authStore = useAuthStore();

const users = ref<User[]>([]);
const isLoading = ref(false);
const errorMessage = ref('');
const successMessage = ref('');

const showCreateModal = ref(false);
const newUsername = ref('');
const newPassword = ref('');
const newRole = ref<UserRole>('viewer');
const isSubmitting = ref(false);
const modalError = ref('');

const minPasswordLen = computed(() => authStore.meta?.min_password_len ?? 10);
const currentUser = computed(() => authStore.user);

onMounted(async () => {
  await fetchUsers();
});

async function fetchUsers() {
  isLoading.value = true;
  errorMessage.value = '';
  try {
    const res = await fetch('/api/v1/users', { credentials: 'include' });
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      throw apiError(res.status, data, 'ユーザー一覧の取得に失敗しました', 'Failed to load users');
    }
    users.value = await res.json();
  } catch (err: any) {
    errorMessage.value = errorText(err, 'ユーザー一覧の取得に失敗しました', 'Failed to load users');
  } finally {
    isLoading.value = false;
  }
}

async function handleCreateUser() {
  modalError.value = '';
  if (!newUsername.value.trim() || !newPassword.value) {
    modalError.value = tr('ユーザー名とパスワードを入力してください');
    return;
  }
  if (newPassword.value.length < minPasswordLen.value) {
    modalError.value = tr('パスワードは {0} 文字以上である必要があります', { 0: (minPasswordLen.value) });
    return;
  }

  isSubmitting.value = true;
  try {
    const res = await fetch('/api/v1/users', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
      body: JSON.stringify({
        username: newUsername.value.trim(),
        password: newPassword.value,
        role: newRole.value,
      }),
    });

    const data = await res.json();
    if (!res.ok) throw apiError(res.status, data, 'ユーザー作成に失敗しました', 'Failed to create the user');

    successMessage.value = tr('ユーザー {0} を作成しました', { 0: (data.username) });
    showCreateModal.value = false;
    newUsername.value = '';
    newPassword.value = '';
    newRole.value = 'viewer';
    await fetchUsers();
  } catch (err: any) {
    modalError.value = errorText(err, 'ユーザー作成に失敗しました', 'Failed to create the user');
  } finally {
    isSubmitting.value = false;
  }
}

async function handleRoleChange(user: User, role: UserRole) {
  if (user.role === role) return;
  try {
    const res = await fetch(`/api/v1/users/${user.id}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
      body: JSON.stringify({ role }),
    });
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      throw apiError(res.status, data, 'ロール変更に失敗しました', 'Failed to change the role');
    }
    successMessage.value = tr('{0} のロールを {1} に変更しました', { 0: (user.username), 1: (roleLabel(role)) });
    await fetchUsers();
  } catch (err: any) {
    errorMessage.value = errorText(err, 'ロール変更に失敗しました', 'Failed to change the role');
  }
}

async function handleToggleDisable(user: User) {
  const disabled = !user.disabled;
  try {
    const res = await fetch(`/api/v1/users/${user.id}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      credentials: 'include',
      body: JSON.stringify({ disabled }),
    });
    if (!res.ok) {
      const data = await res.json().catch(() => ({}));
      throw apiError(res.status, data, '状態変更に失敗しました', 'Failed to change the status');
    }
    successMessage.value = disabled
      ? tr('{0} を無効化しました', { 0: user.username })
      : tr('{0} を有効化しました', { 0: user.username });
    await fetchUsers();
  } catch (err: any) {
    errorMessage.value = errorText(err, '状態変更に失敗しました', 'Failed to change the status');
  }
}

function roleLabel(role: string) {
  switch (role) {
    case 'admin': return tr('管理者');
    case 'operator': return tr('操作者');
    case 'viewer': return tr('閲覧者');
    default: return role;
  }
}

function formatDateTime(iso: string) {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return d.toLocaleString(locale.value === 'ja' ? 'ja-JP' : 'en-US', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
  });
}
</script>

<template>
  <AppShell>
    <div class="page users-page">
      <PageHeader :title="tr('ユーザー')" :description="tr('アカウントと権限の管理')">
        <template #actions>
          <button id="btn-open-create-user" class="btn btn-primary btn-sm" @click="showCreateModal = true">
            <AppIcon name="plus" :size="15" />
            {{ tr('新規ユーザー') }}
          </button>
        </template>
      </PageHeader>

      <div v-if="successMessage" class="alert alert-success" role="status">
        <AppIcon name="check" :size="17" />
        <span>{{ successMessage }}</span>
      </div>

      <div v-if="errorMessage" class="alert alert-error" role="alert">
        <AppIcon name="warning" :size="17" />
        <span>{{ errorMessage }}</span>
      </div>

      <div class="table-container">
        <table class="table" id="users-table">
          <thead>
            <tr>
              <th>{{ tr('ユーザー名') }}</th>
              <th>{{ tr('ロール') }}</th>
              <th>{{ tr('状態') }}</th>
              <th>{{ tr('作成日時') }}</th>
              <th class="col-actions">{{ tr('操作') }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-if="isLoading">
              <td colspan="5" class="table-message">{{ tr('読み込み中...') }}</td>
            </tr>
            <tr v-else-if="users.length === 0">
              <td colspan="5" class="table-message">{{ tr('ユーザーがいません') }}</td>
            </tr>
            <tr v-for="u in users" :key="u.id" :id="`user-row-${u.username}`">
              <td>
                <span class="username">{{ u.username }}</span>
                <span v-if="u.id === currentUser?.id" class="badge badge-neutral self-badge">{{ tr('自分') }}</span>
              </td>
              <td>
                <select
                  class="input role-select"
                  :value="u.role"
                  :disabled="u.id === currentUser?.id"
                  :aria-label="tr('{0} のロール', { 0: (u.username) })"
                  @change="(e) => handleRoleChange(u, (e.target as HTMLSelectElement).value as UserRole)"
                >
                  <option value="admin">{{ tr('管理者') }}</option>
                  <option value="operator">{{ tr('操作者') }}</option>
                  <option value="viewer">{{ tr('閲覧者') }}</option>
                </select>
              </td>
              <td>
                <span v-if="u.disabled" class="badge badge-danger">{{ tr('無効') }}</span>
                <span v-else class="badge badge-success">{{ tr('有効') }}</span>
              </td>
              <td class="date-cell">{{ formatDateTime(u.created_at) }}</td>
              <td class="col-actions">
                <button
                  v-if="u.id !== currentUser?.id"
                  class="btn btn-secondary btn-xs"
                  @click="handleToggleDisable(u)"
                >
                  {{  u.disabled ? tr('有効化') : tr('無効化')  }}
                </button>
                <span v-else class="self-note">{{ tr('変更不可') }}</span>
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-if="showCreateModal" class="modal-backdrop" @click.self="showCreateModal = false" role="presentation">
      <div class="modal-dialog" role="dialog" aria-modal="true" aria-labelledby="create-user-title">
        <div class="modal-header">
          <h3 class="modal-title" id="create-user-title">{{ tr('新規ユーザーを作成') }}</h3>
          <button class="btn-close" type="button" :aria-label="tr('閉じる')" @click="showCreateModal = false">
            <AppIcon name="x" :size="18" />
          </button>
        </div>

        <form @submit.prevent="handleCreateUser">
          <div class="modal-body">
            <div v-if="modalError" class="alert alert-error" role="alert">
              <span>{{ modalError }}</span>
            </div>

            <div class="form-group">
              <label class="form-label" for="new-username">{{ tr('ユーザー名') }}</label>
              <input
                id="new-username"
                v-model="newUsername"
                type="text"
                class="form-input"
                placeholder="operator_user"
                required
                autofocus
              />
            </div>

            <div class="form-group">
              <label class="form-label" for="new-password">{{ tr('パスワード') }}</label>
              <input
                id="new-password"
                v-model="newPassword"
                type="password"
                class="form-input"
                :placeholder="tr('{0}文字以上', { 0: (minPasswordLen) })"
                required
                autocomplete="new-password"
              />
              <span class="form-help">{{  minPasswordLen  }} {{ tr('文字以上') }}</span>
            </div>

            <div class="form-group">
              <label class="form-label" for="new-role">{{ tr('ロール') }}</label>
              <select id="new-role" v-model="newRole" class="input">
                <option value="viewer">{{ tr('閲覧者 (状態とログの閲覧のみ)') }}</option>
                <option value="operator">{{ tr('操作者 (リソース操作とジョブ実行)') }}</option>
                <option value="admin">{{ tr('管理者 (すべての権限)') }}</option>
              </select>
            </div>
          </div>

          <div class="modal-footer">
            <button type="button" class="btn btn-secondary" @click="showCreateModal = false">{{ tr('キャンセル') }}</button>
            <button id="btn-submit-new-user" type="submit" class="btn btn-primary" :disabled="isSubmitting">
              {{  isSubmitting ? tr('作成中...') : tr('作成する')  }}
            </button>
          </div>
        </form>
      </div>
    </div>
  </AppShell>
</template>

<style scoped>
.users-page {
  max-width: 1040px;
}

.username {
  font-weight: 600;
}

.self-badge {
  margin-left: 6px;
  font-size: 10px;
}

.role-select {
  width: auto;
  min-width: 108px;
  font-size: 12.5px;
  height: 32px;
  padding-top: 3px;
  padding-bottom: 3px;
}

.date-cell {
  color: var(--mop-text-muted);
  font-size: 12px;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.col-actions {
  text-align: right;
  width: 1%;
  white-space: nowrap;
}

.table-message {
  text-align: center;
  color: var(--mop-text-muted);
  padding: 28px 16px;
}

.self-note {
  font-size: 11.5px;
  color: var(--mop-text-dim);
}
</style>
