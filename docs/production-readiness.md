# mop 実稼働前チェックリスト (Production Readiness)

最終更新: 2026-12-29

本文書は、**mop v1.1.0 (M7 Operability + 追加プラグイン `mop.download` / `mop.torrent` を含む)** を実稼働させる前に残っている作業を整理したチェックリストです。完了した項目にはチェックを入れ、未実施・未検証の項目は実稼働前に必ず解消してください。

---

## 1. 現状サマリ

### 実装済み

- v1.0.0 の M1〜M6（systemd / Docker / Compose 監視、認証・RBAC、ジョブ、プラグイン基盤、バックアップ/リストア、Web UI、パッケージ）と、v1.1.0 の M7・追加プラグイン
- M7 (Operability): 初回自動承認（trusted ID + provenance 検証）、設定スキーマフォーム、ランタイム状態 RPC、`publish_dir`、通知 webhook (ntfy outbox)
- 追加プラグイン:
  - `mop.download`: HTTP/HTTPS URL ダウンローダー（ジョブ `download.url`）
  - `mop.torrent`: `librqbit 9.1.0` 組み込み torrent クライアント

### 現在の作業ツリー状態

- M7・追加プラグイン (`mop.download` / `mop.torrent`)・パッケージ/CI/E2E/ドキュメントは `main` のコミット `7e3356f` に取り込み済み
- `.kilo/kilo.json` はリポジトリから削除し、`.gitignore` に `.kilo/` を追加済み
- 本チェックリストの P0 2.2 / P2 のうちコード・スクリプト・ドキュメントで解消できる項目は、追加コミット (スクリプト・systemd unit・supervisor の transient unit sandbox・ドキュメント) で対応済み
- `main` へ push 済み。リリースタグ `v1.1.0` と GitHub Release の配布物も公開済み（Release ワークフロー成功）。クリーン実機検証は未実施

### ローカル検証結果（WSL Linux / ext4 target で実施）

- [x] `cargo fmt --all -- --check`
- [x] `cargo clippy --workspace -- -D warnings`
- [x] `cargo test --workspace`
  - 新プラグイン: download 13 件、torrent 14 件を含む全テスト成功
- [x] `web`: `pnpm typecheck` / `pnpm build`
- [x] Playwright `e2e/tests/14_download_torrent_plugins.spec.ts`（2/2 成功）
- [x] パッケージスクリプトの構文チェック (`bash -n`)

### 追加検証結果（Linux サンドボックス、2026-12-29）

rustc/cargo 1.101.0、Node 20.20.2、pnpm 12.31.0、systemd 259.9 の環境で実施。

- [x] `cargo fmt --all -- --check` / `cargo clippy --workspace -- -D warnings` (exit 0) / `cargo test --workspace` (35 スイート、202 件成功、失敗 0。supervisor の新規テスト 3 件を含む)
- [x] `web`: `pnpm install --frozen-lockfile && pnpm typecheck && pnpm build`
- [x] `bash -n` (`scripts/build-deb.sh` / `scripts/build-tarball.sh` / `deploy/deb/postinst`)
- [x] `.deb` 5 種の生成 (`SKIP_BUILD=true RELEASE_BIN=target/debug` のデバッグバイナリで検証)。展開した postinst に `0711` 設定・manga/video データディレクトリ作成・`--systemd-transient`・通知設定コメント例が含まれることを確認
- [x] `scripts/smoke-test-package.sh` 成功 (メタデータ、`/health`、初回管理者登録、プラグイン 4 種の検出、アセット配信)
- [x] `scripts/build-tarball.sh` 成功、`install.sh` に同じ権限・ディレクトリ作成ロジックが含まれることを確認
- [x] リリースビルド (`cargo build --release`) と配布用成果物の生成
  - GitHub Actions の `release.yml` で amd64 / arm64 の両アーキテクチャをビルドし、公開済み（ローカルでは `--release` ビルドは未実行）
- [x] Playwright E2E をローカル実行 (21 件中 14 件成功、7 件失敗)
  - 初回実行ではプラグイン socket の起動待ちが 5 秒固定で、負荷の高い環境では `mop.manga` などの自動承認・起動が時間切れになっていた。`crates/mop-plugin/src/supervisor.rs` の待機時間を 20 秒へ延長し、失敗した spec の再実行では 11 件中 6 件成功・5 件失敗まで改善
  - 残る失敗の主な原因は、状態変更 API のレート制限超過 (`Rate limit exceeded: please try again later`)、2 vCPU 環境での UI 操作の時間切れ、`mop.torrent` の既定 state dir (`/var/lib/mop/torrents/state`) が一般ユーザーでは作成できないこと。レート制限と権限は緩和せず、E2E 側の調整で対応する
- [ ] 失敗している E2E spec の安定化 (レート制限内に収まるリクエスト間隔・テスト専用 state dir の指定など)

---

## 2. P0: これがないと本番に出せない項目

### 2.1 コミット・CI・リリース

- [x] 変更を論理的なコミットに分割してコミット (push 済み)
  - M7 Operability
  - `mop.download` / `mop.torrent`
  - パッケージ・CI・E2E・ドキュメント
- [x] `.kilo/kilo.json` などローカル環境固有ファイルをコミットから除外 (削除 + `.kilo/` を `.gitignore` に追加)
- [x] バージョンを `1.1.0` に決定（M7・追加プラグインを含むマイナーアップデートとして bump。`Cargo.toml` の workspace version と各 `plugin.toml` を同期）
- [x] リリースワークフロー `.github/workflows/release.yml` を追加
  - タグ `v*` の push（または手動実行）で `ubuntu-24.04` (amd64) と `ubuntu-24.04-arm` (arm64) の runner 上でリリースビルド、`.deb` 5 種、tarball、`SHA256SUMS-<arch>.txt` を生成し、パッケージのスモークテスト通過後に GitHub Release へ添付
  - `build-deb.sh` / `build-tarball.sh` の既定バージョンは `Cargo.toml` から自動取得するように変更
- [x] リリースタグ `v1.1.0` の作成と配布物の公開
  - https://github.com/yosan443/mop/releases/tag/v1.1.0
  - アセット: `mop` とプラグイン 4 種の `.deb`（amd64 / arm64）、`mop-1.1.0-linux-{x86_64,aarch64}.tar.gz`、`SHA256SUMS-{amd64,arm64}.txt`
  - ワークフロー実行 52473038596 が成功し、全アセットをダウンロードして `sha256sum -c` で検証済み。arm64 tarball に `mop` バイナリとプラグインが含まれること、`.deb` の `Version: 1.1.0` / `Architecture` を確認
- [ ] GitHub Actions の全ジョブ成功を確認
  - `rust-checks`（fmt / clippy / test）
  - `web-checks`（typecheck / build）
  - `e2e-tests`（**全 E2E スイート**、現在は新規 spec のみローカル実行済み）
  - `packaging-and-smoke-tests`（deb / tarball / smoke）

### 2.2 インストーラーの未対応箇所を修正

- [x] **`manga` / `video` の既定データディレクトリ作成が未実装**
  - `scripts/build-deb.sh` (postinst) と `scripts/build-tarball.sh` (install.sh) に追加:
    - `/var/lib/mop/manga/{incoming,output,unknown,work}` (`mop-plugin-manga:mop-ipc` 所有 `0750`)
    - `/var/lib/mop/video/{incoming,output,work}` (`mop-plugin-video:mop-ipc` 所有 `0750`)
    - `/var/lib/mop/downloads` (`mop-plugin-download:mop-ipc` 所有 `0750`)
    - `/var/lib/mop/torrents/{output,state}` (`mop-plugin-torrent:mop-ipc` 所有 `0750`)
  - いずれも **未作成の場合のみ** `install -d` で作成し、既存データの移動・削除・再帰 chown は行わない
- [x] `/var/lib/mop` の所有権・traverse 権限とプラグイン配置ツリーの所有権を修正
  - `/var/lib/mop` を `0711 mop:mop` に変更 (`deploy/mop.service` の `StateDirectory=mop` が起動時に設定する所有者と一致させ、デーモンが DB を書き込めるようにする)
  - `/var/lib/mop/plugins` は `0755 root:root` のまま維持 (provenance 検証の `root_owner=0` と一致させる)。`/var/lib/mop/backups`・`/var/log/mop` は非再帰で `mop:mop 0750`
  - プラグインデータディレクトリのグループ指定を、存在しない `mop-plugin-*` から実際に作成される共有グループ `mop-ipc` に修正 (`install -d -o mop-plugin-X -g mop-ipc -m 0750`)
  - `deploy/deb/postinst` (旧経路) も同じ方針に揃えた
- [x] `scripts/build-deb.sh` / `scripts/build-tarball.sh` / `deploy/deb/postinst` の構文チェック (`bash -n`) とパッケージ再生成・スモークテスト (下記 2.6)
- [x] README が参照していたルートの `config.toml.example` を追加（SPEC §6 の全設定キーと通知・Docker のコメント例を含む）
- [x] ネイティブ collector 初期化失敗時の黙った fake backend フォールバックを廃止し、`--fake-backend` / `resources.fake` を明示しない限り起動エラーにする (`crates/mop-cli/src/main.rs`)
- [x] `scripts/smoke-test-package.sh` の `mop` パッケージ検出グロブを `mop_[0-9]*_*.deb` に修正（ロケールによって `mop-plugin-*` を誤検出しないようにする）
- [ ] 旧インストールからのアップグレード実機確認 (`/var/lib/mop` が `0750 mop:mop` だった環境で postinst 後に `0711` へ戻るか、既存プラグインデータが保持されるか)

### 2.3 クリーンな Linux 実機検証（VM またはコンテナ）

Ubuntu 24.04 / Debian 12 のクリーン環境で以下を確認する。

- [ ] `.deb` 5 種をインストール（`mop`, `mop-plugin-manga`, `mop-plugin-video`, `mop-plugin-download`, `mop-plugin-torrent`）
- [ ] `mop.service` が非 root ユーザー `mop` で起動する
- [ ] `/health` 応答、初回セットアップ、ログイン、ロール別認可
- [ ] 各プラグインが別プロセス・専用ユーザー・transient systemd unit で起動する
- [ ] プラグイン socket のパーミッションが 0660、`mop-ipc` グループで通信できる
- [ ] 自動承認（trusted ID）がパッケージ配置ツリー（root 所有・非書込）で成功する
- [ ] サービス再起動・マシン再起動後にプラグインと設定が復帰する
- [ ] アンインストール / purge の挙動（データが消えないこと）を確認

### 2.4 実機能の動作確認（未検証領域）

- [ ] `mop.download`
  - [ ] 実 HTTP/HTTPS ファイルのダウンロード成功（進捗表示・atomic rename）
  - [ ] 既存ファイル上書き拒否（`overwrite=false`）と上書き許可
  - [ ] 大容量ファイルのサイズ上限超過とキャンセル時の部分ファイル削除
  - [ ] リダイレクト・SSRF 制限（loopback/private 既定拒否、link-local 常時拒否）
- [ ] `mop.torrent`
  - [ ] 実 magnet リンクの追加と実ダウンロード（メタデータ取得・ファイル保存）
  - [ ] `.torrent` URL 追加
  - [ ] pause / resume / remove（ファイル削除あり・なし）
  - [ ] **サービス再起動後のセッション復元**（`state_dir` 永続化）
  - [ ] ファイル削除の `download_dir` 外パス拒否
  - [ ] torrent プラグイン UI の operator+ 権限制御
- [ ] `mop.manga` / `mop.video`
  - [ ] 新既定パスでのディレクトリ監視・変換・出力先 `publish_dir`
  - [ ] 設定スキーマフォームの保存 → 差分 → Apply → graceful restart

### 2.5 バックアップ / リストアのリハーサル

- [ ] 本番相当データでバックアップ作成 → 別環境へリストア
- [ ] リストア後にログイン、プラグイン設定、ジョブ履歴、通知 outbox が整合する
- [ ] 秘密情報がバックアップに含まれないこと（webhook bearer 等）を確認
- [ ] **プラグインデータはバックアップ対象外**であることを認識し、別途バックアップ方針を決定
  - `/var/lib/mop/manga`
  - `/var/lib/mop/video`
  - `/var/lib/mop/downloads`
  - `/var/lib/mop/torrents`

### 2.6 プラグイン実行の sandbox (transient unit) 対応

本番の `deploy/mop.service` は `--systemd-transient` 付きで起動するように変更した (従来は既定 false で、本番では `mop` ユーザー直下の子プロセスとして起動されていた)。

- [x] `deploy/mop.service`: `ExecStart` に `--systemd-transient` を追加
- [x] `crates/mop-plugin/src/supervisor.rs`: transient unit に `ReadWritePaths=` を追加
  - manifest の `filesystem_write` (manga: `/var/lib/mop/manga`、video: `/var/lib/mop/video` を `plugin.toml` に追記) と、適用済み設定の `*_dir` / `*_dirs` キー (絶対パスのみ) を許可
  - ソケット作成先 `/run/mop/plugins` も許可 (`DynamicUser=yes` が implied する `ProtectSystem=strict` では `/run` も読み取り専用になるため)
  - 存在しないパスは `-` プレフィックスで systemd に無視させる
- [x] polkit ルールは `mop-plugin-*` プレフィックスの transient unit 作成を既に許可 (`generate_polkit_rules`)
- [ ] 実機で transient unit 起動・ソケット通信・データ書き込み・設定変更後の再起動を検証 (2.4)

---

## 3. P1: 本番運用に向けた設定

### 3.1 `/etc/mop/config.toml`

- [ ] `[server] bind` / `public_url` の設定
- [ ] リバースプロキシ + TLS の設定（LAN での PWA インストールは HTTPS 必須。localhost のみ例外）
- [ ] systemd allowlist（対象 unit と `allow_actions`）の設定
- [ ] Docker / Compose の allowlist と `mop.managed=true` ラベル付与
- [ ] 設定値の検証とデーモン再起動
- [ ] Docker コンテナを管理する場合、`mop` ユーザーを `docker` グループに追加するか rootless Docker の `DOCKER_HOST` を systemd drop-in で指定する（手順は `docs/deployment-and-operations.md` §3.1.1。インストーラーは自動付与しない）

### 3.2 polkit ルールの再生成

パッケージの postinst はインストール時のデフォルト設定に対して polkit ルールを生成する。allowlist 変更後は必ず再生成する。

- [ ] `mop --config /etc/mop/config.toml polkit-rules --output /etc/polkit-1/rules.d/50-mop.rules`
- [ ] `mop.service` / D-Bus 経由の操作が operator 権限で成功することを確認

### 3.3 通知設定（M7 §22.5）

- [ ] `[notifications]` の HTTP(S) endpoint と ntfy topic を設定
- [ ] bearer トークンの渡し方を決定
  - `deploy/mop.service` に `EnvironmentFile` がないため、**`bearer_file`（例: `/etc/mop/webhook-token`、0640 root:mop）を推奨**
  - `bearer_env` を使う場合は systemd unit に環境変数の受け渡しを追加
- [ ] テスト通知 / ジョブ完了通知の配信と失敗時リトライを確認
- [ ] 通知未設定時に外部通信が発生しないことを確認

### 3.4 認証・認可・運用

- [ ] 初期管理者アカウント作成と強力なパスワード設定
- [ ] 一般ユーザー登録モード（`first_user` / closed 等）の確認
- [ ] `admin` / `operator` / `viewer` のロール設計と実ユーザー割り当て
- [ ] 監査ログの確認手順を運用に組み込む

### 3.5 ネットワーク・ストレージ

- [ ] torrent `listen_port`（既定 4240）の TCP/UDP 開放・ポート転送要否を決定
- [ ] DHT 有効化可否を決定（既定 true）
- [ ] `mop.download` / `mop.torrent` の `allow_private_networks` は既定 false のまま運用（LAN 取得が必要な場合のみ明示的に有効化）
- [ ] `/var/lib/mop/torrents` と `/var/lib/mop/downloads` のディスク容量監視・アラート
- [ ] `manga` / `video` の入出力ディレクトリ容量と権限の確認（専用ユーザーのみアクセス）

---

## 4. P2: ドキュメント・仕上げ

- [x] 通知設定（endpoint / topic / bearer_file / 制限事項）を `README.md` / `docs/deployment-and-operations.md` に追記
- [x] 新プラグイン 2 種（`mop.download` / `mop.torrent`）の導入手順・設定・既知の制限を追記
- [x] `docs/deployment-and-operations.md` 内の古いバージョン表記（`0.1.0` / `0.2.0`）を `1.0.0` に更新
- [x] `build-deb.sh` / `build-tarball.sh` の既定 config.example に通知セクションのコメント例を追加
- [x] `SPEC.md` と実装の最終照合（§22 / §23）: §22.3 の既定パス、§22.5 の通知 (ntfy JSON / bearer 参照 / redirect 拒否 / outbox)、§23 の設定キー・既定値・制限を実装と照合し差異なし

### 既知の制限・仕様上の割り切り

- `mop.torrent` のカスタム RPC（`torrents.list` 等）は host proxy の既定により **operator 以上**。viewer は torrent 一覧を取得できない
- torrent のファイル選択ダウンロード、帯域制限、シーケンシャル DL は未実装（今回のスコープ外）
- `mop.download` の URL 宛先検証はリクエスト前の DNS 解決チェックであり、DNS リバインディングに対する完全防御ではない（認証済み operator のみ実行可能）
- `config.apply` はホストによるプラグイン再起動前提。torrent セッションの再起動時復元は実機で要確認
- `mop.download` / `mop.torrent` の `status` は既存 `PluginStatus` 形式に合わせているため、プラグインカードの「監視」表示は実態と合わない（表示上の問題）
- manga watcher のローカル処理のジョブ化は M7 の対象外

---

## 5. 検証コマンド一覧

```bash
# Rust
cargo fmt --all -- --check
cargo clippy --workspace -- -D warnings
cargo test --workspace

# Web
cd web && pnpm install && pnpm typecheck && pnpm build

# E2E（全件）
cd e2e && pnpm install && npx playwright install --with-deps chromium && pnpm test

# パッケージ + smoke（Linux）
bash ./scripts/build-deb.sh
bash ./scripts/build-tarball.sh
bash ./scripts/smoke-test-package.sh
```

---

## 6. 完了条件 (Definition of Done)

以下がすべて満たされた時点で実稼働可能と判断する。

1. すべての変更がコミットされ、GitHub Actions の全ジョブが成功している
2. `manga` / `video` を含む全プラグインのインストーラーが専用ユーザーと既定ディレクトリを正しく準備する
3. クリーンな Ubuntu 24.04 / Debian 12 環境で `.deb` インストール・起動・再起動復帰・アンインストールが確認できている
4. `mop.download` の実ファイル取得と `mop.torrent` の実 torrent 取得・再起動復元が確認できている
5. バックアップ/リストアのリハーサルが成功している
6. 本番設定（TLS、allowlist、polkit 再生成、通知、RBAC、ストレージ監視）が完了している
7. 運用手順書（通知・新プラグイン・制限事項）が更新されている

---

## 関連ファイル

- `SPEC.md`（§19 不変条件、§22 M7、§23 追加プラグイン）
- `README.md`
- `docs/deployment-and-operations.md`
- `scripts/build-deb.sh`
- `scripts/build-tarball.sh`
- `scripts/smoke-test-package.sh`
- `e2e/global-setup.ts`
- `e2e/tests/14_download_torrent_plugins.spec.ts`
- `plugins/download/`
- `plugins/torrent/`
