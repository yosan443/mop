# mop Web UI — 主要フロー

SPEC.md §16.3 に沿った現行 UI の操作と、E2E が依存している主な ID を記録する。

## 認証

1. 未認証で `/` を開く → `/login` へリダイレクト。
2. `/setup` で初期 admin を作成 → ダッシュボードへ遷移。
3. `/login` でログイン → ダッシュボードへ遷移。失敗時はエラー表示。
4. 登録モードが `open` のとき `/register` でユーザー登録できる。
5. 共通シェルのログアウト（`#btn-logout`）→ ログイン画面へ戻る。

## 共通シェル

1. デスクトップは左サイドバー、モバイルは上部バーと下部タブで移動する。
2. テーマ切替（`#btn-toggle-theme`）は localStorage の `mop.theme` に永続化する。
3. 管理メニュー（プラグイン・ホスト設定・ユーザー・バックアップ）は admin のみ表示する。
4. manifest の `ui.nav` と主ルートからプラグインメニューを表示する。

## ダッシュボード `/`

1. リソース一覧を取得し、状態サマリー（`#stat-total`, `#stat-running`, `#stat-stopped`, `#stat-failed`）を表示する。
2. Systemd / Docker Compose をグループ表示する（`#section-compose-projects` など）。
3. リソース行から詳細画面へ遷移する（`#btn-detail-...`）。
4. 行から再起動操作を行い、確認後ジョブを投入する（`#btn-restart-...`）。
5. allowlist 外リソースには未管理バッジを表示する（`#badge-unmanaged-...`）。
6. 有効な UI プラグインへのショートカットを表示する（`#plugin-shortcuts`, `#plugin-shortcut-mop-...`）。
7. リソースイベントを SSE で受け取り状態表示を更新する。

## リソース詳細 `/resources/:id`

1. 状態、稼働時間、メモリ、CPU、active/sub state を表示する。
2. ログビューア（`LogViewer`）でスナップショット取得・検索・自動スクロール切替（`#log-search-input`, `#btn-toggle-autoscroll`, `#log-terminal-container`）ができる。
3. 操作ボタンから確認モーダルを経由して再起動・開始・停止を実行する。
4. ログ SSE を受け取り表示を更新する。

## ジョブ `/jobs`

1. ジョブ一覧を取得し、状態バッジ（`[data-test="job-status"]`）とジョブ詳細を表示する。
2. 進行中ジョブを SSE で更新する。
3. 行を展開してイベント履歴を確認できる。
4. 失敗ジョブのエラー内容を表示する。

## プラグイン `/plugins`

1. admin のみプラグイン一覧を表示し、再スキャン（refresh）できる。
2. プラグインを有効化・無効化できる（capability 許可モーダルを含む）。
3. 「開く」は manifest の `ui.primary` ルートへ、「設定」は `/plugins/:id` へ遷移する。
4. 設定ページでスキーマフォームの下書き保存、差分表示、Apply を行う。
5. 設定 Apply 失敗時はロールバック結果を表示し、成功として扱わない。

## ホスト設定 `/settings`

1. admin のみ表示し、`GET /api/v1/config` の適用済み設定をフォームへ読み込む。
2. 下書き保存（`#btn-save-host-config`）は `PUT /api/v1/config` で保存する。
3. 適用（`#btn-apply-host-config`）は `POST /api/v1/config/apply` で設定ファイルへ反映する。
4. 設定ファイルの場所と存在有無、再起動要否を表示する。

## バックアップ `/settings/backup`

1. admin のみ表示し、`GET /api/v1/backups` の一覧を表示する。
2. 作成ボタン（`#btn-create-backup`）で `POST /api/v1/backups` を実行し、ジョブを監視する。
3. リストアはオンラインでは実行せず、サービス停止・CLI 実行・起動の手順を表示する。

## プラグイン UI

1. manifest の `[ui].routes` で定義したルートを開くと、`ui.entry` を version query 付きで動的 import し、`ui.element` の Custom Element を表示する。
2. Custom Element には `{ pluginId, apiBaseUrl, currentUser, theme, callRpc, showNotification }` の context を設定する。
3. 読み込み失敗時はエラーを表示し、再読み込みボタンでページを再読み込みする。
4. 未定義ルートは `/` へ戻す。

## ユーザー管理 `/settings/users`

1. admin のみユーザー一覧をテーブル表示する（`#nav-users` から遷移）。
2. 新規ユーザー作成モーダル（`#btn-open-create-user`, `#new-username`, `#new-password`, `#new-role`, `#btn-submit-new-user`）で作成する。
3. ロール変更、無効化、パスワードリセットを行う。

## バックエンド API の既存契約

- 認証: `auth/meta`, `auth/register`, `auth/login`, `auth/logout`, `auth/me`
- リソース: `resources`, `resources/:id`, logs, logs/stream, actions
- ジョブ: `jobs`, `jobs/:id`, `jobs/stream`, `events/stream`
- プラグイン: `plugins`, refresh, enable, disable, settings, settings/diff, settings/apply, rpc, ui
- 設定: `GET /config`, `PUT /config`, `POST /config/apply`
- バックアップ: `POST /backups`, `GET /backups`, `POST /restore`
- ヘルス: `GET /health`
- 状態変更 API は Origin 検証とレート制限の対象。認可はサーバー側で強制する。
