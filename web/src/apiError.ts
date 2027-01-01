import { t } from './i18n';

export class ApiError extends Error {
  code?: string;
  status?: number;
  rawMessage?: string;

  constructor(message: string, code?: string, status?: number, rawMessage?: string) {
    super(message);
    this.name = 'ApiError';
    this.code = code;
    this.status = status;
    this.rawMessage = rawMessage;
  }
}

function appendDetail(base: string, detail: string | undefined): string {
  if (!detail) return base;
  return `${base}${t('（詳細: ', ' (details: ')}${detail}${t('）', ')')}`;
}

function stripPrefix(raw: string | undefined, prefix: string): string | undefined {
  if (!raw) return undefined;
  return raw.startsWith(prefix) ? raw.slice(prefix.length) : raw;
}

function localizedMessageForCode(code: string | undefined, raw: string | undefined): string | null {
  switch (code) {
    case 'INVALID_CREDENTIALS':
      return t('ユーザー名またはパスワードが正しくありません', 'Invalid username or password');
    case 'USER_DISABLED':
      return t('このアカウントは無効化されています', 'This account is disabled');
    case 'SETUP_ALREADY_COMPLETED':
      return t('初期セットアップは既に完了しています', 'Initial setup has already been completed');
    case 'SETUP_REQUIRED':
      return t('初期セットアップが必要です', 'Initial setup is required');
    case 'REGISTRATION_CLOSED':
      return t('新規登録は停止しています', 'New user registration is closed');
    case 'RESOURCE_LOCKED':
      return t('別の操作が実行中です。完了してから再試行してください', 'Another action is in progress. Try again when it finishes.');
    case 'RATE_LIMIT_EXCEEDED':
      return t('操作回数の上限に達しました。しばらく待ってから再試行してください', 'Too many requests. Wait a moment and try again.');
    case 'CSRF_ORIGIN_MISMATCH':
      return t('リクエスト元が一致しないため拒否しました', 'The request origin did not match and was rejected.');
    case 'BAD_REQUEST':
      return appendDetail(
        t('リクエストが不正です', 'Invalid request'),
        stripPrefix(raw, 'Bad request: '),
      );
    case 'UNAUTHORIZED':
      return t('ログインが必要です', 'You must sign in');
    case 'FORBIDDEN':
      if (raw && raw.includes('CAPABILITY_REQUIRED')) {
        return appendDetail(
          t('この操作を行う権限がありません', 'You do not have permission to perform this action'),
          stripPrefix(raw, 'Forbidden: '),
        );
      }
      return t('この操作を行う権限がありません', 'You do not have permission to perform this action');
    case 'USER_EXISTS':
      return t('このユーザー名は既に使われています', 'This username is already in use');
    case 'INVALID_PASSWORD':
      return appendDetail(
        t('パスワードが要件を満たしていません', 'The password does not meet the requirements'),
        raw?.replace(/^Password does not meet minimum requirements:\s*/, ''),
      );
    case 'NOT_FOUND':
      return t('対象が見つかりません', 'The requested item was not found');
    case 'RESOURCE_NOT_FOUND':
      return t('対象のリソースが見つかりません', 'The requested resource was not found');
    case 'ACTION_NOT_ALLOWED':
      return appendDetail(
        t('このリソースではその操作は許可されていません', 'That action is not allowed on this resource'),
        raw,
      );
    case 'VALIDATION_ERROR':
      return appendDetail(
        t('入力内容が正しくありません', 'The input is invalid'),
        stripPrefix(raw, 'Validation error: '),
      );
    case 'PLUGIN_ERROR':
      return appendDetail(
        t('プラグインでエラーが発生しました', 'The plugin reported an error'),
        stripPrefix(raw, 'Plugin error: '),
      );
    case 'INTERNAL_ERROR':
    case 'DATABASE_ERROR':
      return t('サーバー内部でエラーが発生しました', 'An internal server error occurred');
    default:
      return raw || null;
  }
}

export function apiError(
  status: number,
  data: any,
  fallbackJa: string,
  fallbackEn: string,
): ApiError {
  const raw = data?.error?.message;
  const message = localizedMessageForCode(data?.error?.code, raw) || t(fallbackJa, fallbackEn);
  return new ApiError(message, data?.error?.code, status, raw);
}

export function errorText(err: unknown, fallbackJa: string, fallbackEn: string): string {
  const error = err as { code?: string; message?: string; rawMessage?: string } | null;
  const raw = error?.rawMessage ?? error?.message;
  const localized = localizedMessageForCode(error?.code, raw);
  return localized || (error?.message ? error.message : t(fallbackJa, fallbackEn));
}
