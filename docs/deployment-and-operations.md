# mop デプロイメント・運用ガイド (Deployment and Operations)

本文書は、**mop** (master-of-process) デーモンおよび各種プラグインのインストール、初期設定、バックアップ・リストア、アップグレード、およびアンインストール手順をまとめた運用マニュアルです。

---

## 1. 前提要件とセキュリティ設計

### システム要件
- **OS**: Ubuntu 24.04 LTS / Debian 12 (Bookworm) 以降 (x86_64, aarch64)
- **Init / Service**: systemd (v245 以降推奨)
- **権限管理**: PolicyKit (polkitd / policykit-1)
- **コンテナ (任意)**: Docker Engine (bollard API 経由)

### セキュリティ不変条件 (SPEC §19)
- mop デーモンは **root で動作しません**。専用システムユーザー `mop` (グループ `mop`) で実行されます。
- `systemctl` や `docker` CLI のサブプロセス実行は行わず、D-Bus (`zbus`) および Docker Engine API (`bollard`) 経由でのみ制御します。
- 各プラグインは別プロセス・別システムユーザー (`mop-plugin-manga`, `mop-plugin-video`, `mop-plugin-download`, `mop-plugin-torrent` 等) として起動され、共有グループ `mop-ipc` (パーミッション `2770`) を介して Unix socket 通信を行います。本番の `mop.service` は `--systemd-transient` 付きで起動し、各プラグインを transient unit `mop-plugin-<id>.service` (`DynamicUser=yes`、書き込みは許可されたデータディレクトリのみ) として実行します。
- 非 root の `mop` デーモンは systemd 255 の `StartTransientUnit` に必要な polkit 詳細を得られないため、プラグイン起動は root の専用ヘルパー `mop-plugin-helper.service` (`/usr/libexec/mop/mop-plugin-helper`) に委譲します。ヘルパーは `/run/mop-helper/plugin.sock` (`0660 root:mop`) で `mop` UID からの要求のみを受け付け、root 所有のプラグイン配置と manifest を検証して固定生成した unit のみ起動します。ExecStart や User などの systemd プロパティをクライアントから受け取りません。polkit ルールは allowlist ユニットと `mop-plugin-*` のみ許可する厳格なままです。ヘルパーは `NoNewPrivileges=true` を維持しつつ、`/home` を含む既存の書き込み先を read-only マウントにせず ACL-aware な書き込み判定を行えるよう `ProtectSystem=full`, `ProtectHome=false` とし、資格情報切替のため `CAP_SETUID`/`CAP_SETGID` を明示します。

---

## 2. インストール手順

### リリース成果物の取得

GitHub Releases (`https://github.com/yosan443/mop/releases`) から最新版を取得します。
各リリースには `amd64` (x86_64) と `arm64` (aarch64) 向けの成果物が添付されます。

- `mop_<version>_<arch>.deb` / `mop-plugin-manga_<version>_<arch>.deb` / `mop-plugin-video_<version>_<arch>.deb` / `mop-plugin-download_<version>_<arch>.deb` / `mop-plugin-torrent_<version>_<arch>.deb`
- `mop-<version>-linux-<x86_64|aarch64>.tar.gz`
- `SHA256SUMS-<amd64|arm64>.txt`

```bash
# 例: amd64 ホスト (arm64 ホストでは amd64 を arm64、x86_64 を aarch64 に読み替え)
VERSION=1.1.0
curl -fsSLO "https://github.com/yosan443/mop/releases/download/v${VERSION}/SHA256SUMS-amd64.txt"
sha256sum -c SHA256SUMS-amd64.txt
```

リリース成果物は GitHub Actions の `Release` ワークフローがタグ `v*` の push で
両アーキテクチャ向けにビルドし、パッケージのスモークテスト通過後に公開します。

### A. Debian / Ubuntu パッケージ (.deb) によるインストール (推奨)

配布されている `.deb` パッケージを使用してインストールします。

```bash
# 依存パッケージのインストール (Ubuntu/Debian)
sudo apt-get update
sudo apt-get install -y systemd policykit-1 libsqlite3-0

# mop 本体および推奨プラグインのインストール
sudo dpkg -i mop_1.1.0_amd64.deb \
            mop-plugin-manga_1.1.0_amd64.deb \
            mop-plugin-video_1.1.0_amd64.deb \
            mop-plugin-download_1.1.0_amd64.deb \
            mop-plugin-torrent_1.1.0_amd64.deb

# 依存関係が不足している場合の修復
sudo apt-get install -f
```

インストール時に以下が自動実行されます:
1. システムグループ `mop`, `mop-ipc` の作成
2. システムユーザー `mop`, `mop-plugin-manga`, `mop-plugin-video`, `mop-plugin-download`, `mop-plugin-torrent` の作成
3. `mop` ユーザーへの `mop-ipc` および `systemd-journal` グループの付与
4. ディレクトリ `/var/lib/mop` (`0711 mop:mop`、デーモンが DB を書き込み、プラグイン専用ユーザーは traverse 可能だが一覧取得は不可), `/var/lib/mop/plugins` (`0755 root:root`、プラグイン配置ツリーの来歴検証のため root 所有のまま), `/var/lib/mop/backups`・`/var/log/mop` (`0750 mop:mop`) の作成。プラグイン用データディレクトリは既存データを変更・再帰 chown せず、未作成の場合のみ専用ユーザー所有・グループ `mop-ipc` (`0750`) で作成:
   - `/var/lib/mop/manga/{incoming,output,unknown,work}` (`mop-plugin-manga:mop-ipc`) — manga パッケージ postinst
   - `/var/lib/mop/video/{incoming,output,work}` (`mop-plugin-video:mop-ipc`) — video パッケージ postinst
   - `/var/lib/mop/downloads` (`mop-plugin-download:mop-ipc`) — download パッケージ postinst
   - `/var/lib/mop/torrents/{output,state}` (`mop-plugin-torrent:mop-ipc`) — torrent パッケージ postinst
5. 初回設定ファイル `/etc/mop/config.toml` の生成
6. polkit 認可ルール `/etc/polkit-1/rules.d/50-mop.rules` の生成
7. systemd サービス `mop-plugin-helper.service` の登録・起動と `mop.service` の自動起動有効化

### B. スタンドアロン tarball による手動インストール

パッケージマネージャを使用しない環境では、スタンドアロン tarball を利用します。

```bash
tar -xzf mop-1.1.0-linux-x86_64.tar.gz
cd mop-1.1.0-linux-x86_64

# インストーラを実行 (root 権限)
sudo ./install.sh
```

---

## 3. 初期セットアップと管理者アカウント登録

### 3.1 設定ファイルの確認 (`/etc/mop/config.toml`)

デーモン起動前に `/etc/mop/config.toml` を確認・編集します。

```toml
[server]
bind = "127.0.0.1:8787"
# public_url = "https://mop.example.com" # リバースプロキシ配下の場合

[database]
path = "/var/lib/mop/mop.db"

[auth]
registration = "first_user" # 最初の1ユーザーのみ管理者として登録可能
min_password_len = 10
session_hours = 12

[backup]
dir = "/var/lib/mop/backups"

[resources.systemd]
units = []
allow_actions = ["start", "stop", "restart"]

[resources.docker]
containers = []
label_selector = "mop.managed=true"
allow_actions = ["start", "stop", "restart"]

# 任意: ジョブ完了通知 (ntfy 互換 webhook)。詳細は 3.4 を参照
# [notifications.webhook]
# endpoint = "https://ntfy.example.com"
# topic = "mop"
# bearer_file = "/etc/mop/webhook-token"
```

allowlist は空で初期化されます。管理者はログイン後に `/settings` で実際の systemd ユニット / Docker コンテナ候補を取得し、管理する対象を選択して保存・適用します。候補取得や選択だけではリソースは表示・操作されません。

systemd ユニットを新たに管理対象にした場合、D-Bus 操作の許可ルールを root で再生成する必要があります。設定適用後に画面へ表示されるコマンドをコピーして実行してください。

```bash
sudo mop --config /etc/mop/config.toml polkit-rules --output /etc/polkit-1/rules.d/50-mop.rules
```

Web 画面は root 権限へ自動昇格せず、polkit ルールの書き換えも行いません。Docker コンテナの操作にはこの手順は不要です (Engine API の接続権限のみ必要)。

### 3.1.1 Docker コンテナを管理する場合の権限設定

mop デーモンは非 root ユーザー `mop` で動作し、Docker Engine API (`bollard`) で
`/var/run/docker.sock` に接続します。既定のパーミッションでは `mop` ユーザーに
アクセス権がないため、Docker 連携を使う場合は次のいずれかを設定してください。
Docker 連携が不要な場合 (systemd のみ管理する場合) は設定不要です。

1. `docker` グループに追加する (root 相当の権限を与える点に注意):

```bash
sudo usermod -aG docker mop
sudo systemctl restart mop.service
```

2. rootless Docker のソケットを使う:

```bash
sudo systemctl edit mop.service
```

```ini
[Service]
Environment=DOCKER_HOST=unix:///run/user/1000/docker.sock
```

(例: rootless Docker を実行しているユーザーの UID が 1000 の場合)

インストーラーは `docker` グループへの追加を自動では行いません。Docker ソケットに
接続できない場合、Docker リソースは表示されませんがデーモン自体は起動します。

### 3.2 サービスの起動

```bash
sudo systemctl start mop.service
sudo systemctl status mop.service
```

### 3.3 管理者アカウントの作成

ブラウザで `http://<サーバーIP>:8787` にアクセスします。
初回アクセス時はセットアップ画面が表示されます。管理者ユーザー名および 10 文字以上の強力なパスワードを入力して登録を完了します。
登録完了後、自動的に一般ユーザー登録は締め切られます (`registration = "first_user"` の場合)。

### 3.4 ジョブ完了通知 (ntfy 互換 webhook、任意)

M7 で追加された通知機能は、ジョブが終端状態 (`completed` / `failed` / `cancelled` など) に遷移したときに ntfy 互換の JSON (`{ "topic", "title", "message" }`) を設定した endpoint へ POST します。未設定の場合、通知ワーカーは起動せず外部通信も発生しません。

```toml
[notifications.webhook]
endpoint = "https://ntfy.example.com"   # ntfy のルート URL (http/https のみ)
topic = "mop"                          # 省略時は "mop"
bearer_file = "/etc/mop/webhook-token" # 0640 root:mop で配置
# bearer_env = "MOP_WEBHOOK_TOKEN"     # bearer_file とは併用不可
```

設定上の制約と挙動:
- `endpoint` は `http://` または `https://` のルート URL のみ。URL 内の認証情報 (`user:pass@`)、クエリ文字列、フラグメントは設定検証で拒否されます。
- HTTP リダイレクトには追従しません (設定した endpoint へのみ送信)。
- bearer トークンは実行時に `bearer_file` または `bearer_env` から読み込み、DB やバックアップには保存されません。`deploy/mop.service` には `EnvironmentFile` がないため `bearer_file` を推奨します:
  ```bash
  sudo sh -c 'printf "%s" "tk_xxxxxxxx" > /etc/mop/webhook-token'
  sudo chown root:mop /etc/mop/webhook-token
  sudo chmod 0640 /etc/mop/webhook-token
  ```
  token ファイルを更新した場合は `sudo systemctl restart mop.service` で再読み込みします。
- 配信は at-least-once です。失敗時は指数バックオフ (最大 300 秒) で最大 8 回再試行し、それでも失敗した行は諦めます。outbox (`notification_outbox`) には ID・試行回数・時刻・短いエラーコード (`http_<status>` / `network_error`) のみを保存し、endpoint URL・トークン・通知本文は保存しません。
- 通知本文に含まれるのは topic / title / message (job_id、ジョブ種別、終端状態) のみで、ログ本文やファイルパスは含まれません (SPEC §19.4)。

---

## 4. バックアップとリストア運用 (SPEC §15)

mop は SQLite の WAL モード稼働中であっても一貫性を保ったままオンラインバックアップを取得できます。

### 4.1 バックアップの作成

#### A. Web UI / HTTP API からの作成 (推奨)
管理者権限でログイン後、設定画面または API 経由で作成します。
- `POST /api/v1/backup`
  - バックグラウンドジョブ `backup.create` が起動
  - 監査ログ (`backup.create`) に記録
  - 作成されたアーカイブは `/var/lib/mop/backups/mop-backup-<timestamp>.tar.zst` に保存されます。

#### B. CLI からの手動作成
```bash
sudo -u mop mop backup create
```

### 4.2 バックアップ一覧の確認
```bash
sudo -u mop mop backup list
```

### 4.3 バックアップアーカイブの内容
バックアップアーカイブ (`.tar.zst`) には以下が含まれます:
- `manifest.json`: スキーマバージョン (v1)、mop バージョン、作成日時
- `database/mop.db`: `VACUUM INTO` による一貫したオンラインスナップショット
- `config/config.toml`: 機密情報 (`session_secret_key` 等) をマスクした設定
- `plugins/installed.json`: インストール済みプラグイン一覧
- `plugins/<id>/settings.json`: 各プラグインの適用済み設定
- `checksums.sha256`: アーカイブ内全ファイルの SHA-256 チェックサム

### 4.4 リストア手順 (オフライン復元)

復元はデータベースの整合性を保証するため、**mop デーモンを停止したオフライン状態**で行います。

```bash
# 1. サービスの停止
sudo systemctl stop mop.service

# 2. リストアの実行
sudo mop restore /var/lib/mop/backups/mop-backup-20260906T120000Z.tar.zst

# 3. サービスの再開
sudo systemctl start mop.service
```

リストア処理では以下が自動で行われます:
1. `mop.service` が停止しているかの確認 (D-Bus / host.sock 照合)
2. `checksums.sha256` によるアーカイブの改ざん・破損チェック
3. `manifest.json` のスキーマ互換性チェック
4. 既存データベースの退避バックアップ作成 (`mop.db.bak.<timestamp>`)
5. 残存する SQLite `-wal` / `-shm` 一時ファイルのクリーンアップ
6. データベースおよび設定ファイルの安全な書き戻し

---

## 5. アップグレードとロールバック

### アップグレード
```bash
# 新バージョンのパッケージを適用
sudo dpkg -i mop_1.1.0_amd64.deb mop-plugin-manga_1.1.0_amd64.deb

# データベースマイグレーションは起動時に自動適用されます
sudo systemctl restart mop.service
```

### ロールバック
旧バージョンのパッケージを再インストールし、アップグレード直前に作成したバックアップからリストアします。
```bash
sudo systemctl stop mop.service
sudo dpkg -i mop_1.1.0_amd64.deb
sudo mop restore /var/lib/mop/backups/pre-upgrade-backup.tar.zst
sudo systemctl start mop.service
```

---

## 6. アンインストール手順

### Debian / Ubuntu
```bash
# パッケージの削除 (設定ファイルとデータベースは保持)
sudo apt remove mop mop-plugin-manga mop-plugin-video mop-plugin-download mop-plugin-torrent

# 完全削除 (設定ファイル・ログを含めて削除する場合)
sudo apt purge mop mop-plugin-manga mop-plugin-video mop-plugin-download mop-plugin-torrent
# データベースも不要な場合は手動で削除
sudo rm -rf /var/lib/mop
```

### スタンドアロン tarball
```bash
cd mop-1.1.0-linux-x86_64
sudo ./uninstall.sh
```

---

## 7. トラブルシューティング

### サービスログの確認
mop は標準出力・標準エラー出力を journald に集約します。
```bash
# デーモンのリアルタイムログ
journalctl -u mop.service -f

# 直近のエラーログ
journalctl -u mop.service -p err -n 50
```

### プラグインが認識されない場合
1. プラグインディレクトリ `/var/lib/mop/plugins/<id>/<version>/` に `plugin.toml` とバイナリが存在するか確認します。
2. バイナリの実行権限 (0755) を確認します。
3. `/run/mop` が `0750 mop:mop-ipc`、`/run/mop/plugins` が `2770 mop:mop-ipc` になっているか確認します。デーモン起動時に自動修正されます。
4. `/var/lib/mop` が `0711` 以上で traverse 可能か確認します。`0750 mop:mop` のままだとプラグイン専用ユーザーがプラグインディレクトリやデータディレクトリに到達できません。
5. プラグイン配置ツリー (`/var/lib/mop/plugins` 配下) が `root:root` 所有で group/other 書き込み不可か確認します。パッケージ配置のプラグインが初回自動承認されるのは、この来歴検証を通過した場合のみです。
6. トランスジェント unit の状態を確認します:
   ```bash
   systemctl status mop-plugin-manga.service
   journalctl -u mop-plugin-manga.service -n 50
   ```
   起動に失敗する場合は特権ヘルパー `mop-plugin-helper.service` が active か (`systemctl status mop-plugin-helper.service`、`journalctl -u mop-plugin-helper.service`)、`/run/mop-helper/plugin.sock` が `0660 root:mop` か、`/etc/polkit-1/rules.d/50-mop.rules` に `mop-plugin-` プレフィックス許可があり `manage-unit-files` や unit 名なしフォールバックが含まれていないかを確認します。

### プラグインがデータディレクトリに書き込めない場合
`--systemd-transient` で起動したプラグインは `DynamicUser=yes` (により `ProtectSystem=strict`) で動作し、書き込めるのは manifest の `filesystem_write` と、設定の `*_dir` / `*_dirs` キー (絶対パスのみ) に対応するディレクトリだけです。特権ヘルパーは各パスを canonical 化し、プラグイン専用ユーザーの権限 (POSIX ACL と補助グループを含む) で書き込み可能な既存ディレクトリのみを `ReadWritePaths` に含めます。存在しないパスは追加せず、`/` や権限のないパスが含まれる要求は拒否します。カスタムパスを設定した場合は Apply / 再起動後に transient unit が再作成され、新しいパスが `ReadWritePaths` に反映されます。ディレクトリの Unix 所有者・パーミッション (専用プラグインユーザー所有 `0750`、または POSIX ACL で専用ユーザーに `rwx`) も併せて確認してください。パスに空白・引用符・バックスラッシュ・制御文字を含む設定値は拒否されます。

---

## 8. 追加プラグイン (`mop.download` / `mop.torrent`)

`mop-plugin-download` / `mop-plugin-torrent` は推奨パッケージに含まれ、`mop.download` / `mop.torrent` として自動検出・初回自動承認されます (SPEC §22.1, §23)。

### mop.download (URL ダウンローダー)
- ジョブ `download.url` (params: `{ url, filename? }`) で HTTP/HTTPS のファイルを取得します。投入は operator 以上、実行はサーバー側のジョブ認可・Origin 検証・レート制限・監査の対象です。
- 設定キー: `download_dir` (既定 `/var/lib/mop/downloads`、canonical 化後にこの配下であることを検証)、`overwrite` (既定 false)、`max_file_size_mib` (既定 4096)、`allow_private_networks` (既定 false)、`timeout_secs` (既定 600)。
- 宛先は各リダイレクトホップで再検証され、`allow_private_networks=false` では loopback / private 宛先を拒否、link-local は常に拒否します。保存は `.part-<ulid>` へのストリーミング後に atomic rename、失敗・キャンセル時は部分ファイルを削除します。
- 制限: zip 等の自動展開は行いません。URL 検証はリクエスト前の DNS 解決に基づくため、DNS リバインディングに対する完全防御ではありません (実行者は認証済み operator のみ)。既存ファイルは `overwrite=false` で上書きせず失敗します。

### mop.torrent (librqbit 組み込みクライアント)
- `librqbit` をライブラリとして組み込み、外部 CLI は起動しません。magnet または `.torrent` URL を追加し、pause / resume / remove (任意でファイル削除) を UI / RPC から操作します。カスタム RPC (`torrents.*`) は operator 以上の権限が必要です。
- 設定キー: `download_dir` (既定 `/var/lib/mop/torrents/output`)、`state_dir` (既定 `/var/lib/mop/torrents/state`。両方とも canonical 化後に `/var/lib/mop/torrents` 配下であることを検証)、`listen_port` (既定 4240)、`enable_dht` (既定 true)、`allow_private_networks` (既定 false、`.torrent` URL 取得時の宛先制限)。
- 外部公開する場合は `listen_port` (TCP/UDP) の開放・ポート転送を検討し、DHT の要否を決めてください。再起動時は `state_dir` からセッションを復元します。`remove` でファイル削除する場合は、全対象パスが `download_dir` 配下であることを検証します。
- 制限: ファイル選択ダウンロード、帯域制限、シーケンシャル DL は未実装です。viewer は torrent 一覧を取得できません (host proxy の既定により operator 以上)。プラグインカードの「監視」表示は `PluginStatus` 形式に合わせているため実態と合いません (表示上の制限)。
