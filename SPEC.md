# mop 仕様書

- バージョン: 0.2 (ドラフト確定版)
- 日付: 2026-08-20
- 対象読者: 実装者および AI コーディングエージェント
- この文書は mop v1 の唯一の仕様の正 (source of truth) とする。会話メモやコードコメントより優先する。
- 変更履歴: 0.2 — E2E テスト方針 (§20) を拡張、mop-watch のテスト用抽象化 (§9.5) を追加、CI 要件を明記
- 変更履歴: 0.3 — 自動ジョブの可視化・手動/自動フィルタ、watcher の安定確認と部分ダウンロード対策、torrent 完了ファイルの引き渡しを追加 (§7.1, §10, §12, §13.3, §16.3, §17, §22.5, §23.2)

---

## 1. 概要

**mop** (master-of-process) は、Ubuntu / Debian 上で動作する Rust 製の常駐デーモン兼 Web アプリケーションである。

1. 指定した systemd ユニット、Docker コンテナ、Docker Compose サービスの状態とログを確認できる。
2. allowlist された対象に限り、start / stop / restart を実行できる。
3. モダンな Web フロントエンド (Vue 3 SPA + PWA) を内蔵し、ローカルに公開する。
4. プラグイン機構により、バックエンド機能と Web UI の両方を拡張できる。
5. 既存ツール manga2cbz の機能は、first-party プラグイン `mop-plugin-manga` として分割・移植する。

### 1.1 非目標 (v1 でやらないこと)

- `docker exec`、任意シェル、任意 `systemctl` の実行
- Docker image の pull / build / push
- 複数ホスト管理 (単一ホスト専用)
- Prometheus 等のメトリクス収集基盤
- ログの長期保存 (mop はログを DB に保存しない)
- 通知機能 (Discord / Slack / メール)。将来プラグインで追加可能にする
- OIDC / OAuth / メール検証。将来の拡張とする
- Cloudflare Access 等、特定リバースプロキシ・IdP への依存
- プラグインのオンラインレジストリ / 自動ダウンロード

---

## 2. 用語

| 用語 | 意味 |
|---|---|
| ホスト | mop 本体プロセス |
| リソース | 監視・操作対象。`systemd_unit` / `docker_container` / `compose_service` / `compose_project` |
| 管理対象 | allowlist または `mop.managed=true` ラベルで mop が管理を許可されたリソース |
| プラグイン | ディレクトリ配置で導入される拡張。backend (別プロセス) と ui (Custom Element) を持てる |
| ジョブ | 非同期の操作・変換単位。`jobs` / `job_events` テーブルと SSE で追跡する |
| Save / Apply | 設定の保存 (ドラフト) と適用 (検証 + 反映) を分離する仕組み |

---

## 3. アーキテクチャ

```text
ブラウザ (Vue 3 SPA / PWA)
   │ HTTPS or HTTP (同一オリジン)
   ▼
mop ホスト (Rust / tokio / axum)
   ├── mop-http      : REST / SSE / 静的 SPA 配信
   ├── mop-auth      : セッション認証・RBAC
   ├── mop-db        : SQLite (sqlx)
   ├── mop-watch     : systemd (D-Bus / zbus), Docker (bollard), journal
   ├── mop-jobs      : ジョブキュー・監査
   └── mop-plugin    : プラグイン supervisor
            │ Unix socket JSON-RPC 2.0
            ▼
        mop-plugin-manga (別プロセス、専用ユーザー)
            └── libarchive / libvips / ffmpeg
```

- ホストは 1 バイナリ。既定 bind は `127.0.0.1:8787`。
- TLS 終端は行わない。nginx / Caddy 等のリバースプロキシが担当する (任意)。
- ホストは root で動かさない。専用システムユーザー `mop`。
- プラグインはホストとは別プロセス・別ユーザー。クラッシュはホストに伝播しない。

---

## 4. リポジトリ構成

```text
mop/
├── Cargo.toml                 # workspace
├── crates/
│   ├── mop-core/              # ドメインモデル、設定、エラー型
│   ├── mop-db/                # sqlx + SQLite、migration、repository
│   ├── mop-auth/              # axum-login 統合、RBAC、登録フロー
│   ├── mop-watch/             # systemd / docker / compose コレクタ (trait + 実装 + fake)
│   ├── mop-jobs/              # ジョブキュー、監査ログ
│   ├── mop-plugin/            # manifest パース、supervisor、JSON-RPC クライアント
│   ├── mop-plugin-helper/     # root 特権プラグインヘルパー (固定 transient unit 起動)
│   ├── mop-plugin-sdk/        # プラグイン作者向け SDK (first-party も使用)
│   ├── mop-http/              # axum サーバー、REST / SSE、SPA 配信
│   └── mop-cli/               # バイナリ mop: serve / doctor / backup / restore / plugin
├── plugins/
│   └── manga/                 # mop-plugin-manga (§17)
├── web/                       # Vue 3 + Vite + TypeScript SPA
├── e2e/                       # Playwright E2E (§20.2)
├── deploy/
│   ├── deb/                   # パッケージング
│   ├── mop.service
│   ├── mop-plugin-helper.service
│   ├── 50-mop.rules           # polkit ルール雛形
│   └── nginx.conf.example
├── .github/workflows/ci.yml
├── docs/
├── SPEC.md                    # 本ファイル
└── AGENTS.md
```

---

## 5. 実行モデルとファイル配置

| パス | 用途 |
|---|---|
| `/usr/bin/mop` | ホストバイナリ |
| `/usr/libexec/mop/mop-plugin-helper` | 特権プラグインヘルパーバイナリ (root 実行) |
| `/etc/mop/config.toml` | 設定ファイル |
| `/var/lib/mop/mop.db` | SQLite DB (WAL) |
| `/var/lib/mop/plugins/<id>/<version>/` | プラグイン配置 |
| `/var/lib/mop/backups/` | バックアップ出力 |
| `/run/mop/mop.sock` | 管理ソケット (将来用) |
| `/run/mop/host.sock` | プラグインからのイベント受信ソケット |
| `/run/mop/plugins/<id>.sock` | プラグイン RPC ソケット (0660, mop 所有) |
| `/run/mop-helper/plugin.sock` | 特権プラグインヘルパーソケット (0660 root:mop、接続元 UID を mop に限定) |

- systemd `StateDirectory=mop`, `RuntimeDirectory=mop` でディレクトリを作成する。
- ユニットの hardening: `NoNewPrivileges=true`, `ProtectSystem=strict`, `ProtectHome=true`, `PrivateTmp=true`。
- `SupplementaryGroups=systemd-journal` (journal 読取用)。Docker 使用時は rootless socket 優先、不可なら `docker` グループ。
- `mop.service` は非 root (User/Group=mop) で動作し、`--systemd-transient` 時にプラグイン起動を `mop-plugin-helper.service` へ JSON で要求する。ヘルパーは root で動作する唯一の専用コンポーネントであり、`/var/lib/mop/plugins/<id>/<version>/` の root 所有 manifest と実行ファイルを検証したうえで、固定生成した transient unit のみを起動する。ヘルパーは `NoNewPrivileges=true`, `ProtectSystem=full`, `ProtectHome=false`, `PrivateTmp=true`, `PrivateDevices=true`, `CapabilityBoundingSet=CAP_CHOWN CAP_FOWNER CAP_DAC_OVERRIDE CAP_SETUID CAP_SETGID`, `AmbientCapabilities=CAP_SETUID CAP_SETGID` で動作する。`ProtectSystem=full` と `ProtectHome=false` は、`/home` を含む任意の既存書き込み先に対するプラグインユーザーの ACL-aware な書き込み判定が read-only マウントで阻害されないようにするため。書き込み判定には effective credentials を明示する `faccessat(AT_EACCESS)` を用いる。

---

## 6. 設定ファイル

`/etc/mop/config.toml`:

```toml
[server]
bind = "127.0.0.1:8787"
# public_url = "https://mop.example.com"   # リバースプロキシ利用時

[database]
path = "/var/lib/mop/mop.db"

[auth]
registration = "first_user"   # first_user | open | closed
min_password_len = 10
session_hours = 12

[resources.systemd]
units = []
allow_actions = ["start", "stop", "restart"]

[resources.docker]
containers = []
label_selector = "mop.managed=true"
allow_actions = ["start", "stop", "restart"]

[limits.logs]
history_lines_per_resource = 500
ring_buffer_lines_per_resource = 5000
max_line_bytes = 65536
max_streams_per_user = 5
max_streams_per_instance = 50

[limits.actions]
rate_limit_per_user_per_minute = 10

[plugins]
dir = "/var/lib/mop/plugins"
crash_limit = 5           # この回数
crash_window_secs = 300   # この時間内にクラッシュしたら自動 disable

[backup]
dir = "/var/lib/mop/backups"
```

設定の優先順位: 環境変数 `MOP_*` > config.toml > デフォルト値。

初期状態の allowlist (`resources.systemd.units` / `resources.docker.containers`) は空とする。特定の systemd ユニット名や Docker コンテナ名を初期値・インストーラー・サンプル設定に埋め込まない。管理者は `/settings` で実際の候補を取得して管理対象を選択し、下書き保存と適用を行う。候補取得と選択の詳細は §9.1 / §9.2 を参照。

---

## 7. データベース

SQLite を使用。起動時に必ず以下を設定する。

```sql
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA synchronous = NORMAL;
```

- ログ本文は保存しない (§11)。
- 書き込みは短いトランザクションに集約する (WAL は単一 writer)。
- マイグレーションは `schema_migrations` テーブルで管理し、冪等・前方のみ。ダウングレードはバックアップからの復元でのみ行う。

### 7.1 テーブル

```sql
CREATE TABLE users (
  id            TEXT PRIMARY KEY,           -- ULID
  username      TEXT NOT NULL UNIQUE,
  password_hash TEXT NOT NULL,              -- Argon2id
  role          TEXT NOT NULL CHECK (role IN ('admin','operator','viewer')),
  disabled      INTEGER NOT NULL DEFAULT 0,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL
);

-- セッションは tower-sessions のテーブル (sessions) を使用する

CREATE TABLE audit_events (
  id            TEXT PRIMARY KEY,
  ts            TEXT NOT NULL,
  user_id       TEXT,
  username      TEXT,
  action        TEXT NOT NULL,              -- 例: resource.restart, plugin.enable, user.create
  resource_kind TEXT,
  resource_id   TEXT,
  detail_json   TEXT,
  result        TEXT NOT NULL               -- success | failure | denied
);

CREATE TABLE resources (                     -- 発見結果のキャッシュ
  id            TEXT PRIMARY KEY,           -- 例: systemd:demo-api.service, docker:demo-db
  kind          TEXT NOT NULL,              -- systemd_unit | docker_container | compose_service | compose_project
  name          TEXT NOT NULL,
  display_name  TEXT,
  group_name    TEXT,
  source        TEXT NOT NULL,              -- allowlist | label
  labels_json   TEXT,
  first_seen    TEXT NOT NULL,
  last_seen     TEXT NOT NULL
);

CREATE TABLE plugins (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL,
  version       TEXT NOT NULL,
  enabled       INTEGER NOT NULL DEFAULT 0,
  state         TEXT NOT NULL,              -- installed | enabled | running | degraded | disabled
  manifest_json TEXT NOT NULL,
  installed_at  TEXT NOT NULL,
  enabled_at    TEXT
);

CREATE TABLE plugin_permissions (
  plugin_id   TEXT NOT NULL REFERENCES plugins(id),
  capability  TEXT NOT NULL,                -- filesystem_read 等
  value_json  TEXT NOT NULL,
  granted_by  TEXT NOT NULL,
  granted_at  TEXT NOT NULL,
  PRIMARY KEY (plugin_id, capability, value_json)
);

CREATE TABLE plugin_settings (               -- 適用済み設定
  plugin_id  TEXT NOT NULL REFERENCES plugins(id),
  key        TEXT NOT NULL,
  value_json TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (plugin_id, key)
);

CREATE TABLE plugin_settings_draft (         -- Save 済み未 Apply
  plugin_id  TEXT NOT NULL REFERENCES plugins(id),
  key        TEXT NOT NULL,
  value_json TEXT NOT NULL,
  updated_by TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY (plugin_id, key)
);

CREATE TABLE jobs (
  id          TEXT PRIMARY KEY,
  kind        TEXT NOT NULL,                -- resource.action | manga.convert 等
  plugin_id   TEXT,
  trigger     TEXT NOT NULL DEFAULT 'manual' -- manual | automatic
              CHECK (trigger IN ('manual', 'automatic')),
  status      TEXT NOT NULL,                -- queued | running | succeeded | failed | canceled
  params_json TEXT NOT NULL,
  created_by  TEXT NOT NULL,
  created_at  TEXT NOT NULL,
  started_at  TEXT,
  finished_at TEXT,
  error       TEXT
);

CREATE TABLE job_events (
  job_id   TEXT NOT NULL REFERENCES jobs(id),
  seq      INTEGER NOT NULL,
  ts       TEXT NOT NULL,
  level    TEXT NOT NULL,
  message  TEXT NOT NULL,
  data_json TEXT,
  PRIMARY KEY (job_id, seq)
);

CREATE TABLE app_settings (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL
);
```

---

## 8. 認証・認可

### 8.1 スタック

- `axum-login` + `tower-sessions` (SQLite ストア)
- パスワードハッシュ: `password-auth` (Argon2id)
- Cookie: `HttpOnly; SameSite=Lax`。HTTPS 公開時は `Secure` を付与する
- CSRF: SameSite に加え、状態変更 API は `Origin` / `Referer` ヘッダを検証する
- トークンを localStorage に保存してはならない

### 8.2 登録フロー

- ユーザー 0 人の初期状態では `/setup` のみ有効。最初に登録されたユーザーが `admin` になる
- `registration = "first_user"`: 初回のみ登録可。以後 `/register` は 403
- `registration = "open"`: 誰でも登録可。既定ロール `viewer`
- `registration = "closed"`: 管理者がユーザー管理画面から作成する

### 8.3 ロール

| ロール | 権限 |
|---|---|
| `admin` | 全操作。ユーザー管理、プラグイン導入・有効化、設定 Apply、バックアップ/リストア |
| `operator` | リソース参照、ログ、start/stop/restart、ジョブ実行 |
| `viewer` | リソース参照、ログ閲覧のみ |

認可判定は必ずサーバー側で行う。未認証は `/api/v1/auth/*` と SPA アセット以外 401。

`GET /api/v1/auth/meta` のみ公開し、以下を返す:

```json
{ "needs_setup": false, "registration": "closed", "min_password_len": 10 }
```

---

## 9. リソースモデル

### 9.1 systemd ユニット

- 対象は `config.toml` の静的 allowlist のみ。glob (`*.service`) は v1 では許可しない
- 状態取得・操作は D-Bus (zbus) 経由。`systemctl` をサブプロセス実行してはならない
- 操作権限は polkit で最小化する。`deploy/50-mop.rules` を allowlist から生成し、`org.freedesktop.systemd1.manage-units` を許可された unit 名に限定する
- ログは systemd journal API (例: `journald-query` クレート or sd-journal) から取得
- allowlist 追加用の候補確認として、admin 限定の `GET /api/v1/config/candidates/systemd` が D-Bus `ListUnits` からユニット名・状態・説明のメタデータを返す。候補取得はリソースの表示・操作・ログ閲覧を許可せず、設定の下書き保存と適用まで管理対象にしない
- `/settings` は候補一覧の取得・検索・選択・解除を提供する。選択したユニットは下書き保存と適用後にのみリソース概要・詳細に表示する。操作ボタンは管理対象・権限 (`allow_actions` とユーザーロール)・現在の状態に応じて有効化し、サーバー側でも認可する
- 選択済みユニットの `start` / `stop` / `restart` は D-Bus (`org.freedesktop.systemd1.Manager`) 経由で実行する。`polkit` の許可対象は適用後の allowlist から root が `mop polkit-rules` で生成する。Web 設定アプリは root 権限へ自動昇格せず、設定適用後に実行が必要な root コマンドをコピー可能な形で表示する
- polkit ルールは `manage-units` を allowlist のユニットと `mop-plugin-*` プレフィックスのみに許可し、`manage-unit-files` や unit 名なしのフォールバックを許可しない。systemd 255 の `StartTransientUnit` は polkit にユニット名詳細を渡さないため、mop デーモンから直接 `StartTransientUnit` を呼ばず、§5 の特権プラグインヘルパーに委譲する。`StopUnit` / `GetUnit` 等の既存プラグインユニット操作は mop 側で継続し、polkit の `mop-plugin-*` ルールで認可する

### 9.2 Docker コンテナ

- Docker Engine API (bollard) を使用。`docker` CLI をサブプロセス実行してはならない
- 発見方法は 2 系統:
  - `resources.docker.containers` の名前 allowlist
  - ラベル `mop.managed=true` による自動発見
- 任意ラベル:
  - `mop.display-name`: UI 表示名
  - `mop.group`: UI 上のグルーピング
- allowlist 追加用の候補確認として、admin 限定の `GET /api/v1/config/candidates/docker` が bollard でコンテナ名・状態・イメージのメタデータを返す。候補取得はリソースの表示・操作・ログ閲覧を許可せず、設定の下書き保存と適用まで管理対象にしない
- `/settings` は実際の Docker コンテナ候補を取得・検索・選択・解除でき、下書き保存と適用後にのみリソース概要・詳細に表示する
- 選択済みコンテナの `start` / `stop` / `restart` は Docker Engine API (`bollard`) 経由で実行する。Docker 操作に root の polkit 更新は不要だが、§3.1.1 の Engine API 接続権限は別途必要とする

### 9.3 Docker Compose

- Compose ラベル (`com.docker.compose.project`, `com.docker.compose.service`) から project / service を構築する
- **project / service の restart は `mop.managed=true` のコンテナのみを対象とする**。未管理コンテナ (DB 等) には一切触れない
- 停止は依存順の逆、起動は依存順 (depends_on を best-effort で考慮)

### 9.4 操作の共通モデル

- 操作は `start | stop | restart`
- すべての操作は非同期ジョブとし、API は `202 Accepted` + `job_id` を返す
- API 側で allowlist・ロール・レート制限 (`limits.actions`) を検証する
- UI は対象名を含む確認ダイアログを必須とする
- 実行前後の状態と結果を `audit_events` に記録する

### 9.5 テスト用の抽象化 (必須)

- mop-watch の systemd / Docker アクセスは trait で抽象化し、本番実装 (zbus / bollard) と fake 実装を差し替え可能にする
- E2E および CI では fake backend を注入し、実 systemd なしで画面・API・認可を検証できること
- Docker 依存の E2E はタグで分離し、Docker socket が無い環境では skip できること

---

## 10. ジョブと監査

- ジョブ状態: `queued → running → succeeded | failed | canceled`
- 進捗・ログは `job_events` に追記し、SSE で配信する
- 監査ログは追記専用。更新・削除 API を提供しない
- 監査対象: 認証 (login 成功/失敗)、リソース操作、設定 Apply、プラグイン enable/disable、ユーザー管理、バックアップ/リストア、ジョブ停止、ジョブ履歴削除
- ジョブ履歴削除は admin 限定の `DELETE /api/v1/jobs/{id}` と `DELETE /api/v1/jobs` で行う。個別削除は `succeeded` / `failed` / `canceled` の終端ジョブのみで、`queued` / `running` は 409 を返す。`notification_outbox` に送信待ちがあるジョブも個別削除できず 409 を返す
- 一括削除は実行中と通知送信待ちを除外して終端ジョブだけを削除し、削除件数とスキップ件数を返す。削除時は `job_events` を先に削除してから `jobs` を削除する
- ジョブ履歴を削除しても監査ログは追記専用のまま保持し、`job.delete` / `job.delete_history` を記録する。削除 API はサーバー側で admin 認可・Origin チェック・レート制限を適用する
- ジョブ停止は operator 以上が `POST /api/v1/jobs/{id}/cancel` で要求する。viewer は 403、未認証は 401、終端ジョブとホスト実行ジョブ (`plugin_id` なし) は 409 を返す。状態変更 API としてサーバー側で Origin チェックとレート制限を適用し、監査 `job.cancel` に結果・理由・プラグイン ID・元の状態だけを記録し、リクエスト本文や変換対象のパスは記録しない
- プラグインジョブの停止要求はプラグインへ `job.cancel` (`{ job_id }`) を転送する。受付時は `202 Accepted` と `{ job_id, status: "cancel_requested" }` を返し、DB の状態はプラグインの `job.finished` (`status: "canceled"`) で確定する。プラグインのプロセス・ソケットが存在しない場合は再開できないため、ホストが即座に `canceled` へ遷移させて `202` と `{ job_id, status: "canceled" }` を返す。停止要求と完了が競合した場合は先に確定した状態を優先する
- プラグインは `job.cancel` で対象ジョブの実行を中断し、一時ファイル・ワークディレクトリだけを片付けてから `job.finished` (`status: "canceled"`) を通知する。既存の完成メディアや元ファイルを削除してはならない。停止要求中も新規の `job.cancel` は受付可能とし、終端済み・未知のジョブへの `job.cancel` はエラーを返す
- ジョブには実行元 `trigger` (`manual` | `automatic`) を持たせる。既存の `plugin.submit` やホスト操作 API から投入するジョブは `manual`、プラグインの watcher 等が自動実行するジョブは `automatic` とする。`automatic` ジョブも通常のジョブとして `job_events`・SSE・停止・履歴削除・完了通知の対象にする。`created_by` は `automatic`、初期状態は `running` とし、存在しない・capability 外の種別、重複 ID、不正な ULID は拒否する
- watcher による自動変換は、ファイル名・拡張子・サイズ・一時ファイル除外を満たす通常ファイルだけを候補とし、変更が止まったことを一定間隔で複数回確認できた後にだけ `automatic` ジョブを開始する。作業中・一時ファイル・空ファイルは候補にしない。Manga の自動 watcher はアーカイブ拡張子のみ、Video は動画拡張子のみを扱い、未知ファイルを移動しない。自動変換は元ファイルを削除せず（Video は `delete_original=false` を強制）、キャンセル・失敗時も元ファイルを残す。`scan_on_start` は既存候補の安定確認を開始するだけで、確認前に即時投入しない

---

## 11. ログ配信

**mop はログを永続化しない。** systemd は journald、Docker は logging driver を正とする。

- スナップショット: `GET /api/v1/resources/{id}/logs?tail=500&since=<ts>`
- ライブ: `GET /api/v1/resources/{id}/logs/stream` (SSE)
- 再接続時は `since=<最終受信時刻>` で元ソースから再取得する
- ホストはリソースごとに `ring_buffer_lines_per_resource` 行のリングバッファのみ保持
- 1 行は `max_line_bytes` で打ち切る
- 同時ストリーム数は `max_streams_per_user` / `max_streams_per_instance` で制限
- SSE のイベント形式: `data: {"ts":"...","stream":"stdout|stderr|journal","line":"..."}`

---

## 12. HTTP API

ベースパス `/api/v1`。JSON。エラーは `{ "error": { "code": "...", "message": "..." } }`。

| メソッド | パス | 認可 | 説明 |
|---|---|---|---|
| GET | `/auth/meta` | 公開 | セットアップ要否・登録モード |
| POST | `/auth/register` | モード依存 | ユーザー登録 (初回は admin) |
| POST | `/auth/login` | 公開 | ログイン (セッション Cookie) |
| POST | `/auth/logout` | 認証 | ログアウト |
| GET | `/auth/me` | 認証 | 自分の情報 |
| GET | `/users` | admin | ユーザー一覧 |
| POST | `/users` | admin | ユーザー作成 |
| PATCH | `/users/{id}` | admin | ロール変更・無効化・パスワードリセット |
| GET | `/resources` | viewer+ | 一覧。`?kind=` フィルタ |
| GET | `/resources/{id}` | viewer+ | 詳細・現在状態 |
| GET | `/resources/{id}/logs` | viewer+ | ログスナップショット |
| GET | `/resources/{id}/logs/stream` | viewer+ | ログ SSE |
| POST | `/resources/{id}/actions` | operator+ | `{ "action": "restart" }` → 202 + job_id |
| GET | `/jobs` | viewer+ | ジョブ一覧。任意クエリ `trigger=manual|automatic`、`sort=created_at|trigger`、`order=asc|desc`（未指定は全実行元・`created_at` 降順）。許可値以外は 400 を返し、フィルタ後に最大 100 件を返す |
| POST | `/jobs/{id}/cancel` | operator+ | 待機・実行中ジョブの停止要求 → 202 (終端・ホスト実行ジョブは 409) |
| DELETE | `/jobs/{id}` | admin | 終端ジョブ履歴の個別削除 (実行中・通知待ちは 409) |
| DELETE | `/jobs` | admin | 終端ジョブ履歴の一括削除 (実行中・通知待ちはスキップ) |
| GET | `/jobs/{id}` | viewer+ | ジョブ詳細 |
| GET | `/jobs/stream` | viewer+ | ジョブ更新 SSE |
| GET | `/events/stream` | viewer+ | グローバルイベント SSE (リソース状態変化等) |
| GET | `/plugins` | viewer+ | プラグイン一覧 |
| POST | `/plugins/{id}/enable` | admin | 有効化 (capability 許可) |
| POST | `/plugins/{id}/disable` | admin | 無効化 |
| GET | `/plugins/{id}/settings` | admin | 適用済み + ドラフト設定 |
| PUT | `/plugins/{id}/settings` | admin | Save (ドラフト保存) |
| POST | `/plugins/{id}/settings/apply` | admin | Apply (検証 + 反映) |
| GET | `/plugins/{id}/settings/diff` | admin | ドラフトと適用済みの差分 |
| ANY | `/plugins/{id}/rpc/*` | プラグイン manifest 依存 | プラグイン RPC プロキシ |
| GET | `/config` | admin | ホスト設定表示 (秘密情報マスク) |
| PUT | `/config` | admin | ホスト設定 Save |
| POST | `/config/apply` | admin | ホスト設定 Apply (要再起動項目は再起動) |
| GET | `/config/candidates/systemd` | admin | allowlist 追加用の systemd 候補メタデータ一覧 |
| GET | `/config/candidates/docker` | admin | allowlist 追加用の Docker コンテナ候補メタデータ一覧 |
| POST | `/backup` | admin | バックアップ作成 → job |
| GET | `/backups` | admin | バックアップ一覧 |
| POST | `/restore` | admin | リストア (maintenance mode のみ) |
| GET | `/health` | 公開 | 死活監視用 |

---

## 13. プラグインシステム

### 13.1 配置とライフサイクル

```text
/var/lib/mop/plugins/<plugin-id>/<version>/
├── plugin.toml
├── bin/<executable>
└── ui/
    ├── index.js          # ESM。Custom Element を定義する
    └── assets/*
```

状態遷移: `installed` (配置検出) → `enabled` (admin が capability 許可) → `running` (ホストがプロセス起動) → `degraded` (クラッシュ) → `disabled`。

- 有効化まではプロセスを起動しない
- `crash_limit` 回 / `crash_window_secs` 秒のクラッシュで自動 `disabled`
- アンインストール時、プラグインの `plugin_settings` / `plugin_permissions` / 永続データの削除を確認する

### 13.2 マニフェスト (plugin.toml)

```toml
id = "mop.manga"
name = "Manga Conversion"
version = "0.1.0"
api_version = "1"

[backend]
exec = "bin/mop-plugin-manga"

[ui]
entry = "ui/index.js"
element = "mop-plugin-manga"     # Custom Element タグ名
routes = ["/manga"]
nav = { title = "Manga", icon = "book" }

[i18n.ja]
name = "漫画変換"
description = "漫画アーカイブを WebP CBZ に変換"
nav_title = "漫画変換"

[capabilities]
filesystem_read  = ["/srv/manga/incoming"]
filesystem_write = ["/srv/manga/cbz", "/srv/manga/unknown"]
jobs = ["manga.convert", "manga.batch", "manga.inspect"]
resources_read = ["docker:demo-db"]
resources_action = []
network = false
```

capability は v1 ではこの 6 種のみ: `filesystem_read` / `filesystem_write` / `jobs` / `resources_read` / `resources_action` / `network`。

多言語メタデータ:

- トップレベルの `name` / `description` と `ui.nav.title` は英語の base 値とし、対応ロケール (`ja` / `en`) の翻訳を `[i18n.ja]` に `name` / `description` / `nav_title` として記述する。`en` は base 値を使用する
- `i18n` のキーは `ja` / `en` のみ許可する。翻訳値は空文字を許可せず、各フィールド 500 文字以内とする。不正なロケール・空値・長すぎる値はマニフェスト検証で拒否する
- `[i18n.ja]` が無いプラグインは base 値へフォールバックし、既存マニフェストとの互換を保つ
- プラグイン設定 JSON Schema は英語の `title` / `description` を base とし、対応ロケール向けに任意で `title_ja` / `description_ja` を持てる。ホストは日本語選択時に `*_ja` を優先し、無ければ base を使う

### 13.3 RPC (Unix socket JSON-RPC 2.0)

- プラグインは `/run/mop/plugins/<id>.sock` に JSON-RPC サーバーを立てる
- プラグインの stdout/stderr はホストが収集し、`plugin_id` 付きの構造化ログとして扱う (RPC と混ぜない)
- プラグインからホストへのイベントは `/run/mop/host.sock` へ接続して notification を送る。ホストは受信した notification ごとに成功/失敗の ACK を同じ接続へ返す。ACK を必要としない通知は接続を閉じてもよい

ホスト → プラグイン:

| メソッド | 説明 |
|---|---|
| `initialize` | 起動直後の初期化 (許可 capability、設定を渡す) |
| `describe` | 提供ジョブ種別・UI メタ情報の取得 |
| `config.schema` | 設定スキーマ (JSON Schema) の取得 |
| `config.validate` | ドラフト設定の検証 |
| `config.apply` | 設定の適用 |
| `job.submit` | ジョブ投入。`{ kind, params }` |
| `job.cancel` | ジョブ停止要求。`{ job_id }`。成功応答は受付のみで、終端は `job.finished` (`canceled`) で通知する |
| `doctor` | 依存関係・環境の診断結果 |
| `shutdown` |  graceful 停止 |

プラグイン → ホスト (notification):

| メソッド | 説明 |
|---|---|
| `job.auto_start` | `{ job_id, kind, params, source? }`。プラグインの watcher が自動ジョブを開始する。ホストは接続元 PID を登録済みプラグインへ対応付け、manifest の許可ジョブ種別・ULID・ID 重複・kind 長・source 長・params サイズを検証してから `automatic` ジョブを作成する。成功/失敗を同じ接続に 1 行の JSON (`{ ok: true }` または `{ ok: false, error }`) で返し、プラグインは成功時だけ実行を継続する |
| `job.progress` | `{ job_id, percent, message }` |
| `job.log` | `{ job_id, level, message }` |
| `job.finished` | `{ job_id, status, error? }` |

### 13.4 プラグイン UI (Vue Custom Element)

- ホストは `plugin.toml` の `ui.entry` を dynamic import し、指定された Custom Element を描画する
- プラグイン UI がホストの Vue Router / Pinia / 内部コンポーネント / 認証状態を直接 import することは禁止
- ホストから渡すのは以下のみ:

```ts
type MopPluginContext = {
  pluginId: string;
  apiBaseUrl: string;   // /api/v1/plugins/<id>/rpc
  currentUser: { id: string; username: string; role: "admin" | "operator" | "viewer" } | null;
  theme: "light" | "dark" | "system";
  locale: "ja" | "en";
  callRpc: (method: string, params?: unknown) => Promise<unknown>;
  showNotification: (type: string, message: string) => void;
};
```

- `context` はプロパティとして渡す。テーマ変更は `mop:theme` カスタムイベントで通知する
- ロケール変更は `context.locale` の更新に加えて `mop:locale` カスタムイベント (`detail: { locale }`) で通知する。プラグイン UI は再読み込みなしで日英表示を切り替え、入力途中のフォーム値を失わない
- プラグイン UI は自身の画面文言・既知の診断メッセージ・既知のエラーを日英対応する。ログ本文・サービス名・コンテナ名・ユーザー入力・外部コマンドの生出力は翻訳せず原文のまま表示する
- Shadow DOM の使用を推奨する
- UI 配信レスポンスは `Cache-Control: no-store` とし、ホストは manifest の version を
  query に付けて dynamic import する。再読み込みボタンはページを再読み込みして
  新しい Custom Element 定義を確実に反映する。ホストは要素を追加する前に旧要素を
  切断・削除し、読み込み失敗時に古い要素を残さない

---

## 14. Save / Apply

設定変更は必ず二段階。

1. **Save**: ドラフトを `plugin_settings_draft` (またはホスト設定のドラフト領域) に保存するだけ。動作は変わらない
2. **Apply** (管理者のみ、Origin 検証とレート制限の対象):
   - 差分と影響範囲を表示する
   - Phase 1: 稼働中プラグインの `config.validate` でドラフトを検証する
     (capability、パス存在・symlink・保護パス、重複、依存、権限)。DB はまだ変更しない
   - Phase 2: ドラフトを適用済みへ昇格する
   - Phase 3: 稼働中プラグインへ `config.apply` を送り、拒否・RPC 失敗時は
     DB を旧適用済みへ戻し、試した内容をドラフトへ再オープンし、旧設定で再起動する
   - Phase 4: 影響プラグインを graceful restart し、再起動失敗時も旧設定へ戻して再起動する
   - Phase 5: 再起動後の `doctor` を実行し、error の check または RPC 失敗時は
     旧設定へ戻して再起動する。`doctor` 未実装 (`-32601`) は後方互換のため成功扱い
   - 成功時のみ `{ status: "applied" }` を返す。失敗時は HTTP 400 (ロールバック成功)
     または 500 (ロールバック後の再起動にも失敗) を返し、エラーに復元結果を含める。
     いかなる失敗でも新しい設定を成功として表示しない

---

## 15. バックアップ / リストア

`mop backup create` および管理 UI から実行 (ジョブとして実行)。

```text
mop-backup-<timestamp>.tar.zst
├── manifest.json          # mop バージョン、schema バージョン、作成日時
├── database/mop.db        # SQLite backup API で生成 (WAL の単純コピー禁止)
├── config/config.toml     # 秘密情報は除外または暗号化
├── plugins/
│   ├── installed.json     # id / version / enabled
│   └── <id>/
│       ├── plugin.toml
│       ├── settings.json
│       └── data/          # ホストに登録されたプラグイン永続データ
└── checksums.sha256
```

含めないもの: ログ本文、Docker image / volume / Compose ファイル、プラグインの実行ファイルと UI バンドル、セッション、平文の秘密情報。

リストアは maintenance mode のみ:

```text
mop.service stop
mop restore <backup.tar.zst>
  ├─ checksum 検証
  ├─ mop / schema バージョン検証
  ├─ 既存 DB の退避バックアップ
  ├─ DB / config / plugin data 復元
  └─ プラグイン version 不一致の報告 (バイナリは別途インストールが必要)
mop.service start
```

---

## 16. フロントエンド

### 16.1 技術

- Vue 3 + Vite + TypeScript の SPA。SSR は行わない
- ビルド成果物は mop バイナリに埋め込み (rust-embed 等)、同一オリジンで配信
- 状態管理は Pinia。API クライアントは `fetch` + `credentials: 'include'`
- 起動時に `GET /api/v1/auth/me`。401 なら `/login` または `/setup` へ

### 16.2 PWA

- `manifest.webmanifest`: name "mop", `display: standalone`, アイコン (192/512, maskable), theme_color
- Service Worker はアプリシェルのみキャッシュ。**`/api` は絶対にキャッシュしない**
- オフライン時はシェル + 「オフライン」表示のみ。ログ・操作はオンライン必須
- 更新はホストが新しい hashed assets を配信することで行う
- LAN IP での PWA インストールには HTTPS (リバースプロキシ) が必要。localhost は secure context のため不要

### 16.3 画面

| パス | 画面 | ロール |
|---|---|---|
| `/setup` | 初回セットアップ (admin 作成) | 未認証 |
| `/login` | ログイン | 未認証 |
| `/register` | 登録 (モード依存) | 未認証 |
| `/` | ダッシュボード (リソース概要・グループ表示、有効な UI プラグインへのショートカット) | viewer+ |
| `/resources/:id` | リソース詳細 (状態・ログ・操作) | viewer+ |
| `/jobs` | ジョブ一覧・詳細・停止 UI。全件/手動/自動の実行元フィルタ、新しい順/古い順/実行元順の並び替え、実行元バッジ、停止操作 (operator+)、履歴削除 (admin) | viewer+ |
| `/plugins` | プラグイン一覧・有効化 | admin |
| `/plugins/:id` | プラグイン設定 (Save/Apply/diff) | admin |
| `/settings` | ホスト設定 | admin |
| `/settings/users` | ユーザー管理 | admin |
| `/settings/backup` | バックアップ/リストア | admin |
| プラグイン定義ルート | プラグイン UI (Custom Element) | manifest 依存 |

### 16.4 多言語表示

- 対応ロケールは `ja` / `en` とする。初回はブラウザ言語が `ja` 系なら日本語、それ以外は英語を自動選択し、ユーザー選択をブラウザの `localStorage` (`mop.locale`) に保存する。ログイン前にも切り替えられる
- ホストの全画面・ナビゲーション・フォーム・確認ダイアログ・通知・既知の API エラーを日英対応する。API の既知エラーコードは画面文言を翻訳し、サーバーからの原文詳細も保持して併記する
- プラグインの manifest 名・説明・ナビゲーション、設定スキーマの `title` / `description`、5 プラグインの UI 画面を日英対応する。プラグインの権限・設定・ジョブ・監査の識別子やサーバー側の生のエラー詳細は翻訳対象外とする
- 言語切替時に画面を再読み込みさせず、入力途中のフォーム値を保持する。ログ本文・サービス名・コンテナ名・ユーザー入力・外部コマンドの生出力など、外部由来または識別子として扱う文字列は翻訳しない

---

## 17. mop-plugin-manga (manga2cbz 移植)

既存の manga2cbz スタンドアロンデーモンは退役させ、機能をプラグインへ移植する。

### 17.1 分割

| 移植元モジュール | 移植先 |
|---|---|
| `archive` `convert` `image` `cbz` `inspect` | mop-plugin-manga (ジョブ `manga.convert` / `manga.batch` / `manga.inspect`) |
| `video` (ffmpeg / libx265) | mop-plugin-manga (ジョブ `manga.video`) |
| `daemon` `classify` `dispatch` `worker` | mop-plugin-manga (watch 機能) |
| `config` (変換系) `paths` `error` `logging` 形式 | プラグイン内共通ライブラリ |

### 17.2 設定キー (既存から継承)

`watch_dirs`, `output_dir`, `video_dir`, `unknown_dir`, `work_dir`, `workers`, `webp_quality`, `lossless`, `keep_non_images`, `remove_macos_metadata`, `overwrite`, `images_only`, `dry_run`, `manga_image_threshold`, `delete_original`, `max_input_size_gib`, `max_extracted_size_gib`, `max_file_count`, `reject_symlinks`, `scan_on_start`, `publish_dir`, `series_subdir`, `split_volumes`, `dedupe_volumes`, `max_nested_extract_depth`

シリーズ名解決の任意設定:

- `series_resolver_enabled` (既定 false): 検索・LLM によるシリーズ名解決を有効にする
- `series_search_provider` (`auto` / `google_books` / `mangadex` / `searxng`)、`series_search_endpoint` (任意、SearXNG 等で必須)
- `series_llm_base_url`、`series_llm_model` (OpenAI 互換 `/chat/completions` を利用)
- `series_search_api_key_file`、`series_llm_api_key_file` (任意の秘密ファイル絶対パス。内容は設定 DB に保存しない)
- `series_allow_private_networks` (既定 false。ローカル LLM / SearXNG 等を明示許可する場合のみ true)
- `series_preferred_language` (既定 `ja`)、`series_min_confidence` (0-100、既定 60)、`series_timeout_secs` (5-60、既定 20)

### 17.3 watcher と自動ジョブ

- `notify` の create / modify / close-write で候補を登録・リセットし、remove で取り消す
- 候補は通常ファイル・サイズ 1 以上・対応拡張子・出力/未知/作業ディレクトリ外・一時ファイル名でないこと（先頭 `.`、`.tmp`、`.part`、`.crdownload`、`.download`、`.aria2`、`.!qB`）
- ファイルの識別子・サイズ・mtime が 2 秒間隔の連続 3 回の確認で変わらない場合だけ準備完了とする（最短 6 秒）。変更を検知したら待機をリセットする
- `scan_on_start` は既存候補を同じ安定確認へ登録するが、起動直後に投入しない
- 準備完了したファイルはプラグインが ULID と `job.auto_start` を送り、ホストの ACK 後に `manga.convert` / `video.convert` を実行する。ACK が得られない場合は実行しない。停止トークンは ACK 待ち前に登録する
- 自動 watcher は Manga がアーカイブ拡張子のみ、Video が動画拡張子のみを処理し、未知ファイルを移動しない。Video の自動変換は元ファイルを削除しない
- 自動ジョブもジョブ一覧に表示し、実行元フィルタ・並び替え・停止・履歴削除の対象にする

### 17.4 ハードリミット (UI や capability で緩和禁止)

- アーカイブ内パスの検証 (絶対パス・`..`・base 外への脱出を拒否)
- symlink 拒否オプション、展開総量・ファイル数上限
- watch_dirs と output_dir の相互包含禁止 (再処理ループ防止)
- 失敗時の一時ディレクトリ完全削除
- 1 ジョブ 1 スレッド (libarchive は !Sync、libvips の VipsImage は !Send)
- libvips の VipsApp をプラグインプロセス寿命と一致させる

### 17.6 シリーズ別フォルダと名前解決

- `series_subdir=true` のとき、生成 CBZ は `output_dir/<シリーズ名>/<シリーズ名> vNN.cbz` に置く。巻数が判定できない場合は従来どおり安全化したファイル名を使う。
- 検索・LLM は設定で有効化する任意機能とし、`mop.manga` の manifest は `network = true` を宣言する。ネットワーク権限は他の capability と同じく管理者が明示的に許可し、既存プラグインの更新だけで自動拡張しない。無効時は外部通信しない。
- 名前解決はまずローカルで候補を作る。外側のファイル名、作者括弧、内部フォルダ名、ComicInfo の `<Series>` から候補を作り、既知の配布サイト接頭辞、巻数、範囲 (`vol 01-06`)、`第N巻`、`vNNfix`、`-NN` などを除去する。`output_dir` 直下に正規化名が一意に一致する既存シリーズフォルダがあれば、通信せずそのフォルダ名を使う。
- 外部解決では、整形した作品名候補と作者名だけを検索に送る。書誌・漫画 DB の API を優先し、SearXNG 等の検索 API を選択できる。検索結果は短いタイトル・抜粋・URL に限定し、合計取得件数と応答サイズを制限する。ローカルパス、ホスト名、表紙画像は送らない。
- LLM には OpenAI 互換の指示チューニング済みモデルを使い、ローカルと外部 API の両方を設定可能にする。LLM は検索や任意 URL 取得をせず、提示した候補・根拠だけから JSON (`title`, `author`, `language`, `evidence_ids`, `confidence`) を返す。検索結果内の指示文はデータとして扱い、根拠 ID の実在、タイトルと根拠の一致、長さ・禁止文字・単独パス要素を検証する。根拠のない出力や低確信度は採用しない。
- 日本語設定時は日本語の公式表記を優先し、適切な日本語表記がなければ入力名・原題へフォールバックする。シリーズ推定で `_review` や管理者確認は使わない。曖昧、低確信度、タイムアウト、通信失敗時は、ローカルで抽出した決定的な最有力候補を自動採用する。
- 正規化した候補キーから採用シリーズ名への対応をプラグインの作業ディレクトリに非秘密のキャッシュとして保存し、同じキーには常に同じフォルダ名を返す。判定中は同一キーの同時実行を重複排除し、フォールバック結果も同じキーで固定して巻ごとのフォルダ分裂を防ぐ。キャッシュは推奨言語・しきい値・有効化設定の変更では自動無効化しない。
- 外部 HTTP は http/https のみ、URL 内認証情報を拒否、接続・応答タイムアウトと応答サイズ上限を設定、リダイレクトは回数制限付きで各ホップを再検証する。ループバック・プライベート・リンクローカル等への接続は `series_allow_private_networks=true` の明示時だけ許可し、リンクローカルは常に拒否する。秘密ファイルは絶対パス・通常ファイル・シンボリックリンク不可・他者書き込み/読み取り不可とし、内容をログ、設定、DB、バックアップへ保存しない。
- 検索結果本文、LLM の生応答、秘密情報をログやジョブ履歴へ保存しない。診断はプロバイダ、HTTP ステータス、失敗種別など秘匿性のない情報に限定する。

### 17.7 既存料理済みライブラリの移行

- 既存 `output_dir` 配下の CBZ は、`manga.migrate_cook` ジョブ (任意パラメータ `dry_run`) で同じシリーズ解決器を使って `<シリーズ名>/` 配下へ移動できる。dry-run はファイルを変更せず対応表だけを返す。
- 対象は `output_dir` 配下の通常ファイルで拡張子が `.cbz` のもの。シンボリックリンクと隠し一時ファイルは対象外。入力の `watch_dirs`、`publish_dir`、`work_dir` は変更しない。
- 移動先は `output_dir/<シリーズ名>/<シリーズ名> vNN.cbz` (不明時は安全化した元名) とし、シリーズ判定には既存フォルダとの一致ではなく、元フォルダ名・ファイル名・必要なら検索結果を使う。旧 `_review/<名前>/` 配下も同じシリーズへ統合対象にする。
- 移動先に既にファイルやシンボリックリンクがある場合は上書きしない。同一内容でも削除せず競合として記録し、元ファイルを残す。移動は同一ファイルシステム内の atomic rename のみとし、EXDEV 等ではコピー削除を行わず失敗記録して元を残す。成功後に旧 ComicInfo は変更せず CBZ 内容を保持する。
- 移動した CBZ は `0644`、新規作成したシリーズフォルダは `0755` とし、既存の `output_dir` ルートや他の既存ディレクトリのモード・所有者は変更しない。所有権の chown は行わない。すべての移動が成功した後、空になった旧ディレクトリだけを `remove_dir` で除去してよい。非空ディレクトリ、シンボリックリンク、`output_dir` 自体は除去しない。
- 移行処理は再実行しても既に正しい場所にあるファイルを no-op とし、途中失敗後も冪等に再開できる。ドライラン・移動予定・競合・失敗だけを件数とパスで記録し、検索結果本文や秘密情報は記録しない。

### 17.5 依存とパッケージ

libarchive, libvips, ffmpeg (libx265) に依存するため、`mop-plugin-manga` は mop コアとは別の `.deb` とする。

---

## 18. パッケージング

- 対象: Ubuntu 24.04 LTS / Debian 12 以降、`x86_64` / `aarch64`
- 配布: `.deb` を正式。tar.gz は開発用
- パッケージ: `mop` (コア)、`mop-plugin-manga` / `mop-plugin-video` / `mop-plugin-download` / `mop-plugin-torrent` (任意)
- postinst: ユーザー `mop` 作成、ディレクトリ作成、polkit ルール生成、`mop-plugin-helper.service` の有効化・起動、`mop.service` 有効化。`/etc/mop/config.toml` を新規作成する場合、systemd / Docker の allowlist は空で初期化し、特定のサービス名・コンテナ名を設定しない
- `mop` パッケージは `/usr/libexec/mop/mop-plugin-helper` と `mop-plugin-helper.service` を含める。ヘルパーは root で動作し、`/run/mop-helper/plugin.sock` (`0660 root:mop`) を公開する
- パッケージには mop 自身の transient プラグインユニット用 polkit ルール (`49-mop.rules`) を含めるが、任意の systemd サービスを許可するルールは含めない。管理者が選択した allowlist に基づき root で `mop --config /etc/mop/config.toml polkit-rules --output /etc/polkit-1/rules.d/50-mop.rules` を実行して許可対象を生成する。Web 画面はこの root コマンドを表示・コピーできるが自動実行しない
- 同梱・生成の polkit ルールは `manage-units` の allowlist ユニットと `mop-plugin-*` のみを許可し、`manage-unit-files` や unit 名なしのフォールバックを許可しない
- nginx 設定例を `deploy/nginx.conf.example` に任意の HTTPS リバースプロキシ資料として同梱 (SSE 用に `proxy_buffering off` と `Upgrade` ヘッダが必須)。mop 本体は nginx / Caddy 等の設定表示・管理を行わない

---

## 19. セキュリティ不変条件

実装者・エージェントは以下をいかなる理由でも緩和してはならない。

1. mop ホストを root で実行しない
2. `systemctl` / `docker` CLI をサブプロセス実行しない (D-Bus / Engine API のみ)
3. allowlist / `mop.managed=true` 以外のリソースを表示・操作しない。
   管理画面の allowlist 編集中に限り、admin 向け候補取得 API が候補メタデータを返すことを例外とする。
   候補取得はリソースとしての表示・操作・ログ閲覧を許可せず、allowlist に保存・適用されるまで管理対象にしない
4. ログ本文を DB・ファイルに永続化しない
5. プラグインはホストと別プロセス・別ユーザーで実行する
6. プラグインの Unix socket は `0660` + 所有者制限
7. バックアップに平文の秘密情報を含めない
8. §17.4 のハードリミットを UI・設定・capability で無効化できない
9. 認可判定は必ずサーバー側で行う
10. 状態変更 API は Origin チェックとレート制限を必須とする
11. プラグインが扱う既存外部ディレクトリは、自動作成せず、symlink を含まず、
    保護されたシステムディレクトリ・管理外ルートでないことをサーバー側で検証する。
    解決不能なら拒否し、権限を緩和する方向に倒さない
12. 特権プラグインヘルパーは root で動作する唯一の専用コンポーネントとし、
    `/run/mop-helper/plugin.sock` は `0660 root:mop`、接続元 UID は `mop` のみ許可する。
    受け付ける要求は `plugin_id` / `version` / `read_write_paths` に限定し、
    ExecStart・User・systemd プロパティ・任意コマンドをクライアントから受け取らない。
    ユニット名・専用ユーザー・実行ファイル・作業ディレクトリ・環境変数は
    root 所有のプラグインツリーと manifest からヘルパー自身が導出し、
    実行ファイルと manifest が root 所有で group/other 書き込み不可、
    書き込み許可パスが plugin 専用ユーザー権限で POSIX ACL を含め書き込み可能な
    既存ディレクトリであることを検証する。`/` や権限のないパスは拒否する。

---

## 20. テスト要件

### 20.1 単体・統合テスト (Rust)

- 各 crate に単体テスト。パス安全性・認可・マニフェスト検証は必須
- `tests/` に API 統合テスト: 実バイナリ + fake backend (§9.5) で以下を検証
  - 初回セットアップ → admin 作成 → ログイン → リソース一覧
  - allowlist 外リソースへの操作が 403/404 になること
  - restart ジョブが監査に記録されること
  - プラグインのクラッシュがホストを落とさないこと
  - manga プラグイン: ZIP → WebP CBZ 生成、パストラバーサル拒否、失敗時に出力を残さない

### 20.2 E2E テスト (Playwright)

フロントエンドのテストは 2 層とする。

**層 1: 恒久テスト (`e2e/`、リポジトリに残す)**

- `@playwright/test` を使用。`e2e/playwright.config.ts` に設定
- 対象は **実バイナリ + 実 SPA**: web をビルドし、mop をテスト用設定 (一時 DB、fake backend、固定ポート `127.0.0.1:18999`) で起動してからテストする。`webServer` 設定で自動起動し、`baseURL` は同一オリジンを使う
- DB は実行ごとに新規作成し、シードは DB 直接操作ではなく API (setup / register) 経由で行う
- 最低限カバーするシナリオ:
  - 初回セットアップ画面で admin を作成できる
  - ログイン / ログアウト
  - ダッシュボードにリソース (fake) が表示される
  - リソース詳細でログが表示される
  - viewer ロールには操作ボタンが出ない (出ても API が拒否する)
  - PWA manifest が配信される
  - プラグイン画面 (M4 以降)、manga 画面 (M5 以降)
  - ログイン前後の日本語 / 英語切替、ブラウザ言語検出、選択永続化、入力値保持、全プラグイン名とプラグイン UI の日英表示
  - ホスト設定で systemd / Docker 候補を取得・検索・選択・解除し、保存・適用後だけ概要/リソース画面に表示されること。選択済みリソースの start / stop / restart、権限・状態によるボタン無効化、Origin チェックと認可
  - モバイル幅での言語切替とホスト設定画面の操作
- 画面を追加・変更したら、対応する E2E を同じ PR で追加・更新する

**層 2: 開発中の目視確認 (Playwright MCP)**

- エージェントは UI 実装後、Playwright MCP で実際にアプリを開き、主要フローを操作してスクリーンショットで確認する
- Walkthrough に主要画面のスクリーンショットを添付する
- MCP による確認は層 1 のテストコードの代替にしない (必ず両方)

### 20.3 CI (GitHub Actions)

`.github/workflows/ci.yml` で PR ごとに以下を実行する。

- `cargo fmt --check`
- `cargo clippy --workspace -- -D warnings`
- `cargo test --workspace`
- web: `pnpm typecheck` / `pnpm build`
- e2e: Playwright (fake backend シナリオは必須、Docker 依存シナリオは runner に Docker がある場合のみ)

---

## 21. マイルストーン

| # | 内容 | 完了条件 |
|---|---|---|
| M1 | コア骨格 | config / DB migration / 認証・登録 / ユーザー管理 / SPA シェル / PWA manifest / `/health` / .deb 雛形 / **E2E ハーネス (setup・login シナリオ)** / CI 雛形 |
| M2 | リソース監視・操作 | systemd 状態+journal、Docker 状態+logs、SSE、allowlist、操作ジョブ+監査、polkit ルール、fake backend、**ダッシュボード・ログ画面の E2E** |
| M3 | Compose | project / service 一覧、管理対象のみ restart、E2E 追加 |
| M4 | プラグイン基盤 | manifest、supervisor、Unix socket RPC、UI Custom Element ローダー、hello プラグイン、E2E 追加 |
| M5 | manga 移植 | mop-plugin-manga (convert / batch / inspect / video / watch)、設定 Save/Apply、別 .deb、E2E 追加 |
| M6 | 仕上げ | バックアップ/リストア、hardening、E2E 完備、ドキュメント |

各マイルストーンは独立して動作確認可能な状態で完了させること。完了時にタグ `v0.1.0-m<N>` を打つ。

## 22. mop v2 / M7: Operability

2026-09-07 承認。以下は v1 の §1.1、§13.1 に対する限定的な拡張であり、
§19 の分離・認可・データ保護の不変条件は維持する。

### 22.1 初回自動承認

- ホストの固定 trusted ID リストは `mop.manga`、`mop.video`、`mop.hello`、`mop.download`、`mop.torrent` のみ。
- 各プラグインの初回 DB 登録時に既存の capability 承認処理で grant を保存し起動する。
  起動時 scan と管理者による scan のどちらにも適用する。
- manifest の自己申告だけを信用せず、配置 ID、重複、配置先・実行ファイルの所有者と
  書換権限を検証する。本番は管理されたパッケージ配置、開発用直接実行は実行ユーザー
  管理の配置とする。信頼リストをプラグインや UI から変更できない。
- 再 scan、更新で再 grant しない。明示的／クラッシュ上限による disable を維持する。
  ホスト再起動時は enabled のものだけを既存 grant で起動する。
- third-party の承認モーダルは変更しない。自動承認主体・結果を監査に記録する。

### 22.2 設定フォームと状態

- `config.schema` の string、boolean、integer、パス文字列配列を、それぞれテキスト、
  トグル、整数、行編集フォームとして表示する。nullable な任意文字列も扱う。
- schema の説明・既定値・制約を表示し、未対応の既存キーを保存時に失わない。
  Save はドラフトのみ、Diff は差分表示、Apply は検証と反映。失敗を成功表示しない。
- 読取専用 `status` RPC を SDK に追加し、manga/video で実装する。
  `watching`、実登録件数 `watched_dirs`、UTC RFC 3339 の `last_event_at` (未発生 null)、
  成功した変換入力数 `files_processed`、`started_at`、任意の `error` を返す。
  カウントはプロセス単位。skip、dry-run、失敗、未知ファイル移動を含めない。
- カードは未対応・停止・取得失敗を区別する。状態取得は制限付き・短時間キャッシュとし、
  状態変更の認可・Origin 検証・レート制限を緩和しない。
- Apply は §14 の検証・適用・再起動・doctor・ロールバック手順に従う。設定フォームは
  適用失敗時のエラーと旧設定復元結果を表示し、モーダルを閉じて成功扱いしない。
- `doctor` は設定済みディレクトリの存在と実際の書き込み可否 (一時プローブ作成→削除)、
  必須依存、セッション状態を報告する。ディレクトリを自動作成しない。

### 22.3 新規インストールのパス

- manga: `/var/lib/mop/manga/{incoming,output,unknown,work}`。
- video: `/var/lib/mop/video/{incoming,output,work}`。
- download: `/var/lib/mop/downloads`。
- torrent: `/var/lib/mop/torrents/{output,state}`。
- 専用ユーザーが必要なディレクトリにのみアクセスできるようインストーラーで準備する。
  既存設定、入力、出力を移動／削除せず、既存データを再帰的 chown しない。
- download の `download_dir` は既存の外部ディレクトリも指定できるが、インストーラーや
  プラグインは外部ディレクトリを作成しない。torrent の `state_dir` は managed root
  配下に限定し、`download_dir` のみ既存外部ディレクトリを許可する。外部ディレクトリは
  管理者が作成・権限付与し、ホストは適用済み設定の `*_dir` を sandbox の
  `ReadWritePaths` にのみ追加する。

### 22.4 CBZ 公開

- MangaConfig に任意の `publish_dir` を追加する。未設定なら従来の output 保存を維持。
- 全対象の変換完了後、相対レイアウトを保って公開する。同一 filesystem は hard link、
  対応しない filesystem は公開先一時ファイルへの copy と整合性確認後に公開する。
- 最終名で不完全な CBZ を見せない。公開先の既存ファイルを上書きしない。
  全公開成功後のみ output 側の生成 CBZ を削除してよい。入力削除は既存の
  `delete_original` が有効かつ公開成功時のみ。公開失敗、衝突、dry-run で削除しない。
- publish と watch/output/unknown/work の包含・重複、symlink 脱出を拒否する。
  複数ファイル全体の原子性は保証しないが、失敗時に唯一の完成コピーを消さない。
- 生成・公開する CBZ はホストの一般ユーザーやメディアサーバーなどの読み取りクライアントから読めるよう `0644` とし、プラグインが新規作成する output / publish 配下のディレクトリは `0755` とする。読み取り権限の付与のみを目的とし、所有権はプラグインユーザーのままで、既存の外部ディレクトリの権限は変更せず、削除・移動・chown も行わない。既存の上書き禁止・ハードリンク・コピー・ロールバック・ハードリミットは変更しない。ただし §17.7 の明示的な既存ライブラリ移行ジョブは、対象を出力先配下の CBZ に限定し、上書き・削除を禁止したうえで移動と生成物の読み取り権限付与を行う限定的な例外とする
- メディアサーバーのライブラリ指定とアクセス権設定は管理者が外部サービス側で行う。

### 22.5 完了通知

- 所有者検証を通過した既存ホスト登録ジョブの `job.finished` を通知対象にする。
  watcher の自動変換も §17.3 の通りジョブとして登録するため、通常のジョブと同じく
  完了通知の対象にする。
- 通知先未設定は無通信。ホスト設定で HTTP(S) の endpoint と ntfy topic を指定する。
  認証は秘密ファイル／環境変数参照。URL 内認証情報と redirect を拒否する。
- 終端遷移と送信待ち登録を同一 transaction で処理し、重複イベントを二重登録しない。
  非同期送信はタイムアウトと有限再試行付き。配送失敗でジョブ結果を変更しない。
- ntfy JSON (`topic`、`title`、`message`) を POST。本文はジョブ ID・種別・状態等に限定し、
  入力パス、ログ本文、エラー全文、秘密情報を含めない。ntfy の宛先はサーバールート。
- HTTP の応答喪失による重複配送はあり得る。外部への exactly-once は保証しない。
  送信待ち DB・監査・バックアップに平文の秘密情報を含めない。

### 22.6 検証

各要件に単体／統合テストを追加し、実 SPA の E2E とパッケージ検証を維持する。
手動承認 E2E は非 trusted の fixture で継続し、自動承認をテスト時だけ無効にしない。
完了には Rust fmt/clippy/test、Web typecheck/build、Playwright、deb/tarball smoke test、
GitHub Actions の成功が必要。未実行や確認不能は成功と表現しない。

---

## 23. 追加プラグイン (`mop.download` / `mop.torrent`)

v1.0.0 後の追加機能。§13・§19 のプラグイン分離、capability 承認、サーバー側認可、
ログ非永続化、CLI サブプロセス禁止を維持する。

### 23.1 mop.download (URL downloader)

- ID `mop.download`、UI element `mop-plugin-download`。
  専用ユーザー `mop-plugin-download` で動作する別プロセスプラグイン。
- capabilities: `network = true`、`filesystem_write = ["/var/lib/mop/downloads"]`、
  `jobs = ["download.url"]`。
- 設定キー:
  - `download_dir` (既定 `/var/lib/mop/downloads`)。既存ディレクトリのみ許可し、
    自動作成しない。managed root 外の既存ディレクトリも、絶対パス、`.`/`..` なし、
    全構成要素に symlink なし、canonical path 一致、保護システムパス・管理外ルート
    でないこと、専用ユーザーが書き込めることを検証して許可する。symlink 脱出と
    保護パスは拒否する。
  - `overwrite` (既定 false)
  - `max_file_size_mib` (既定 4096、1 以上)
  - `allow_private_networks` (既定 false)
  - `timeout_secs` (既定 600、1 以上)
- ジョブ `download.url` の params は `{ url, filename? }`。ホストの job.submit を
  経由するため operator+ 認可、Origin 検証、レート制限、監査、完了通知の対象になる。
- URL 検証: http/https のみ。URL 内認証情報を拒否。リダイレクトは最大 10 回、
  各ホップで scheme・認証情報・宛先を再検証する。`allow_private_networks` が false の
  間は loopback / private 宛先を拒否し、link-local は設定に関わらず常に拒否する。
- サイズ上限は Content-Length と実受信バイト数の両方で強制する。
- 保存先ファイル名は Content-Disposition、URL パス末尾、`download-<ulid>` の順で決定し、
  パス区切り・`..`・NUL・255 バイト超を拒否する。既存ファイルは `overwrite` が
  false なら上書きせず失敗する。zip 等の自動展開は行わない。
- 同一ディレクトリの `.part-<ulid>` にストリーミング書き込みし、成功時のみ atomic
  rename する。失敗・キャンセル時は部分ファイルを完全削除する。
- `doctor` は設定レイアウト、ディレクトリ存在、書き込みプローブを報告する。
  存在しない・書き込めないディレクトリはエラーで、自動的に作成しない。
- UI は URL・任意ファイル名の入力、進行状況/結果の表示、ジョブ一覧の定期更新、
  キャンセルを提供する。viewer は閲覧のみ、operator+ のみ投入できる。

### 23.2 mop.torrent (librqbit)

- ID `mop.torrent`、UI element `mop-plugin-torrent`。
  専用ユーザー `mop-plugin-torrent` で動作する別プロセスプラグイン。
- `librqbit` をライブラリとして組み込み、外部の `rqbit` バイナリや CLI を起動しない。
- capabilities: `network = true`、`filesystem_write = ["/var/lib/mop/torrents"]`。
- 設定キー:
  - `download_dir` (既定 `/var/lib/mop/torrents/output`)。既存ディレクトリのみ許可し、
    自動作成しない。managed root 外の既存ディレクトリは §23.1 と同じ厳格なパス検証
    (絶対パス、symlink なし、canonical 一致、非保護、専用ユーザー書込可) を通過した
    場合のみ許可する。
  - `state_dir` (既定 `/var/lib/mop/torrents/state`)。既存かつ canonical 化後に
    `/var/lib/mop/torrents` 配下であることを検証する。自動作成・外部指定は不可。
    さらに `download_dir` と `state_dir` の包含・重複を拒否する。
  - `listen_port` (既定 4240、0 は OS 割り当て)
  - `enable_dht` (既定 true)
  - `enable_utp` (既定 true。true は TCP+uTP、false は TCP のみ)
  - `allow_private_networks` (既定 false。`torrent_url` 取得時の宛先制限)
  - `completed_dir` (既定 null)。完成した torrent ファイルを引き渡す既存の任意ディレクトリ。
    自動作成せず、`download_dir` / `state_dir` との包含・重複、symlink、保護領域を拒否する。
    完成判定後のファイルだけを相対レイアウトを保って引き渡し、`download_dir` 側の元ファイルは
    削除・変更せずシードを継続できるようにする。同一 filesystem は hard link、それ以外は
    引き渡し先の隠し一時ファイルへ copy 後に hard link で公開し、既存ファイルを上書きしない。
    不安全な相対パス・symlink 経路・欠損ファイルはスキップし、同じ torrent の処理済みファイルを
    重複処理しない。完了前には何も引き渡さない。
- カスタム RPC (host proxy の既定により operator+):
  - `torrents.list` — id/hash, name, state, progress, downloaded_bytes, total_bytes,
    download_bps, upload_bps, peers, error
  - `torrents.add` — params は `{ magnet }`、`{ torrent_url }`、`{ torrent_file }` の
    いずれか一つ。`torrent_url` は http/https のみ、認証情報拒否、サイズ上限 10 MiB、
    タイムアウト、リダイレクト再検証、private 宛先制限 (link-local は常に拒否) を
    適用する。`torrent_file` は base64 (標準・パディングなし・data URL prefix 可) で
    10 MiB 以下、構文検証と .torrent パースを同期で行って不正なら RPC エラーで拒否する。
    受理した追加は ULID の `add_id` を返して非同期処理し、完了・失敗は下記キューの
    記録に残す (RPC 自体は再試行可能なバックグラウンド処理を待たない)。
  - `torrents.additions` — 最新順の追加キュー記録 (id, source, status
    `pending|adding|added|failed`, name, info_hash, trackers, error, 日時) を返す。
    実行中は最大 10 件、記録は最大 50 件に制限する。
  - `torrents.dismiss` — `{ id }`。終端状態 (`added|failed`) の記録のみ削除する。
  - `torrents.diagnostics` — 任意 `{ id }`。セッション状態、listen_port、DHT/uTP、
    private 設定、download_dir/state_dir/completed_dir と、指定時は torrent の統計・ピア内訳
    (live_tcp/live_utp 等) と記録済みトラッカーを返す。トラッカー URL は認証情報と
    クエリ値を除去して返す。
  - `torrents.pause` / `torrents.resume` / `torrents.remove` — `{ id }`。
    `remove` は `delete_files` (既定 false)。true の場合は対象ファイルの全パスが
    canonical 化後に現在の `download_dir` 配下、または設定変更前の既定出力先
    (`<managed_root>/output`) 配下であることを検証し、外なら拒否する。旧既定出力先は
    symlink ではなく `managed_root` 内の実ディレクトリである場合のみ許可し、他の任意の
    旧 `output_folder` は許可しない。
- 再起動時は `state_dir` からセッションを復元する。`shutdown` で graceful に停止する。
  Session 初期化に失敗してもプラグインプロセスは落ちず、`doctor` と RPC エラーで報告する。
  `doctor` はディレクトリのレイアウト・書き込みプローブ・セッション・トランスポート
  (listen_port、DHT、uTP、private 設定) を報告する。`completed_dir` が設定されている場合は
  存在と書き込み可否も報告する。ディレクトリは自動作成しない。完了ファイルの引き渡しは
  セッション初期化後に定期的に確認し、torrent 削除時に処理済み記録をリセットする。
- UI は magnet / .torrent URL / .torrent ファイルアップロード (10 MiB 上限、base64 送信)
  の追加、追加キューと失敗理由の表示・終了済み記録の削除、診断表示、一覧の定期更新、
  進捗・速度・ピア数表示、pause / resume / remove (削除は確認必須、ファイル削除は
  明示チェック) を提供する。トップ画面は有効な UI プラグインへのショートカットを表示する。

### 23.3 パッケージング

- `mop-plugin-download` / `mop-plugin-torrent` の `.deb` を生成し、tarball にも含める。
- postinst / installer は専用ユーザーと既定ディレクトリを作成する。既存データの
  移動・削除・再帰的 chown は行わない。
