use std::path::PathBuf;

use mop_plugin_common::archive::ExtractLimits;
pub use mop_plugin_common::paths::normalize;
use serde::{Deserialize, Serialize};

const DEFAULT_WATCH_DIR: &str = "/var/lib/mop/manga/incoming";
const DEFAULT_OUTPUT_DIR: &str = "/var/lib/mop/manga/output";
const DEFAULT_UNKNOWN_DIR: &str = "/var/lib/mop/manga/unknown";
const DEFAULT_WORK_DIR: &str = "/var/lib/mop/manga/work";

fn default_watch_dir() -> PathBuf {
    PathBuf::from(DEFAULT_WATCH_DIR)
}

fn default_output_dir() -> PathBuf {
    PathBuf::from(DEFAULT_OUTPUT_DIR)
}

fn default_unknown_dir() -> PathBuf {
    PathBuf::from(DEFAULT_UNKNOWN_DIR)
}

fn default_work_dir() -> PathBuf {
    PathBuf::from(DEFAULT_WORK_DIR)
}

/// Resolved runtime configuration for mop-plugin-manga.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MangaConfig {
    pub watch_dirs: Vec<PathBuf>,
    pub output_dir: PathBuf,
    pub unknown_dir: PathBuf,
    pub work_dir: PathBuf,
    #[serde(default)]
    pub publish_dir: Option<PathBuf>,
    pub workers: usize,
    pub webp_quality: i32,
    pub lossless: bool,
    pub keep_non_images: bool,
    pub remove_macos_metadata: bool,
    pub overwrite: bool,
    pub images_only: bool,
    pub dry_run: bool,
    pub manga_image_threshold: usize,
    pub delete_original: bool,
    pub series_subdir: bool,
    pub split_volumes: bool,
    pub dedupe_volumes: bool,
    pub max_nested_extract_depth: usize,
    pub max_input_size_gib: u64,
    pub max_extracted_size_gib: u64,
    pub max_file_count: usize,
    pub reject_symlinks: bool,
    pub scan_on_start: bool,
    pub series_resolver_enabled: bool,
    pub series_search_provider: String,
    #[serde(default)]
    pub series_search_endpoint: Option<String>,
    #[serde(default)]
    pub series_search_api_key_file: Option<String>,
    #[serde(default)]
    pub series_llm_base_url: Option<String>,
    pub series_llm_model: String,
    #[serde(default)]
    pub series_llm_api_key_file: Option<String>,
    pub series_allow_private_networks: bool,
    pub series_preferred_language: String,
    pub series_min_confidence: i32,
    pub series_timeout_secs: u64,
}

impl Default for MangaConfig {
    fn default() -> Self {
        MangaConfig {
            watch_dirs: vec![default_watch_dir()],
            output_dir: default_output_dir(),
            unknown_dir: default_unknown_dir(),
            work_dir: default_work_dir(),
            publish_dir: None,
            workers: 2,
            webp_quality: 92,
            lossless: false,
            keep_non_images: true,
            remove_macos_metadata: true,
            overwrite: false,
            images_only: false,
            dry_run: false,
            manga_image_threshold: 5,
            delete_original: false,
            series_subdir: true,
            split_volumes: true,
            dedupe_volumes: true,
            max_nested_extract_depth: 3,
            max_input_size_gib: 20,
            max_extracted_size_gib: 100,
            max_file_count: 100_000,
            reject_symlinks: true,
            scan_on_start: true,
            series_resolver_enabled: false,
            series_search_provider: "auto".to_string(),
            series_search_endpoint: None,
            series_search_api_key_file: None,
            series_llm_base_url: None,
            series_llm_model: String::new(),
            series_llm_api_key_file: None,
            series_allow_private_networks: false,
            series_preferred_language: "ja".to_string(),
            series_min_confidence: 60,
            series_timeout_secs: 20,
        }
    }
}

fn validate_endpoint_syntax(label: &str, raw: &str) -> Result<(), String> {
    let parsed =
        url::Url::parse(raw.trim()).map_err(|e| format!("{label} is not a valid URL: {e}"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!("{label} must use http or https"));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(format!("{label} must not contain URL credentials"));
    }
    if parsed.host_str().is_none() {
        return Err(format!("{label} must contain a host"));
    }
    Ok(())
}

fn validate_secret_path(label: &str, raw: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let path = std::path::Path::new(raw);
    if !path.is_absolute() {
        return Err(format!("{label} must be an absolute path"));
    }
    let meta =
        std::fs::symlink_metadata(path).map_err(|e| format!("{label} cannot be read: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("{label} must be a regular file, not a symlink"));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err(format!(
            "{label} must not be accessible by group or other users (use mode 0600)"
        ));
    }
    Ok(())
}

impl MangaConfig {
    pub fn as_extract_limits(&self) -> ExtractLimits {
        ExtractLimits {
            max_extracted_size_gib: self.max_extracted_size_gib,
            max_file_count: self.max_file_count,
            reject_symlinks: self.reject_symlinks,
            remove_macos_metadata: self.remove_macos_metadata,
        }
    }
}

impl From<&MangaConfig> for ExtractLimits {
    fn from(cfg: &MangaConfig) -> Self {
        cfg.as_extract_limits()
    }
}

impl MangaConfig {
    pub fn validate_layout(&self) -> Result<(), String> {
        if self.watch_dirs.is_empty() {
            return Err("At least one watch_dir must be configured".to_string());
        }
        if self.webp_quality < 1 || self.webp_quality > 100 {
            return Err(format!(
                "webp_quality must be between 1 and 100, got {}",
                self.webp_quality
            ));
        }
        if self.workers == 0 {
            return Err("workers must be at least 1".to_string());
        }

        // Mutual non-overlap between watch_dirs and [output_dir, unknown_dir, work_dir]
        for out in [&self.output_dir, &self.unknown_dir, &self.work_dir] {
            let out_norm = normalize(out);
            for w in &self.watch_dirs {
                let w_norm = normalize(w);
                if out_norm.starts_with(&w_norm) {
                    return Err(format!(
                        "directory ({}) is inside watch dir ({}); refusing to avoid a reprocessing loop",
                        out_norm.display(),
                        w_norm.display()
                    ));
                }
                if w_norm.starts_with(&out_norm) {
                    return Err(format!(
                        "watch dir ({}) is inside directory ({}); refusing to avoid a reprocessing loop",
                        w_norm.display(),
                        out_norm.display()
                    ));
                }
            }
        }

        // Mutual non-overlap between output_dir and unknown_dir
        let out_norm = normalize(&self.output_dir);
        let unk_norm = normalize(&self.unknown_dir);
        if out_norm.starts_with(&unk_norm) || unk_norm.starts_with(&out_norm) {
            return Err(format!(
                "output_dir ({}) and unknown_dir ({}) must not overlap",
                out_norm.display(),
                unk_norm.display()
            ));
        }

        // publish_dir (when set) must not overlap or nest any other managed directory.
        if let Some(publish) = &self.publish_dir {
            let pub_norm = normalize(publish);
            for w in &self.watch_dirs {
                let w_norm = normalize(w);
                if pub_norm.starts_with(&w_norm) || w_norm.starts_with(&pub_norm) {
                    return Err(format!(
                        "publish_dir ({}) must not overlap watch dir ({})",
                        pub_norm.display(),
                        w_norm.display()
                    ));
                }
            }
            for out in [&self.output_dir, &self.unknown_dir, &self.work_dir] {
                let out_norm = normalize(out);
                if pub_norm.starts_with(&out_norm) {
                    return Err(format!(
                        "publish_dir ({}) is inside directory ({}); refusing to avoid a reprocessing loop",
                        pub_norm.display(),
                        out_norm.display()
                    ));
                }
                if out_norm.starts_with(&pub_norm) {
                    return Err(format!(
                        "directory ({}) is inside publish_dir ({}); refusing to avoid a reprocessing loop",
                        out_norm.display(),
                        pub_norm.display()
                    ));
                }
            }
        }

        if self.series_min_confidence < 0 || self.series_min_confidence > 100 {
            return Err(format!(
                "series_min_confidence must be between 0 and 100, got {}",
                self.series_min_confidence
            ));
        }
        if !(5..=60).contains(&self.series_timeout_secs) {
            return Err(format!(
                "series_timeout_secs must be between 5 and 60, got {}",
                self.series_timeout_secs
            ));
        }
        if !matches!(
            self.series_search_provider.as_str(),
            "auto" | "google_books" | "mangadex" | "searxng"
        ) {
            return Err(format!(
                "series_search_provider must be auto, google_books, mangadex, or searxng, got {}",
                self.series_search_provider
            ));
        }
        if self.series_preferred_language.trim().is_empty()
            || self.series_preferred_language.len() > 32
        {
            return Err("series_preferred_language must be a short non-empty language tag".into());
        }
        if self.series_resolver_enabled {
            if self
                .series_llm_base_url
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
                || self.series_llm_model.trim().is_empty()
            {
                return Err(
                    "series_llm_base_url and series_llm_model are required when the series resolver is enabled"
                        .into(),
                );
            }
            if self.series_search_provider == "searxng"
                && self
                    .series_search_endpoint
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .is_empty()
            {
                return Err(
                    "series_search_endpoint is required for the searxng search provider".into(),
                );
            }
            for (label, value) in [
                (
                    "series_search_endpoint",
                    self.series_search_endpoint.as_deref(),
                ),
                ("series_llm_base_url", self.series_llm_base_url.as_deref()),
            ] {
                if let Some(url) = value.filter(|v| !v.trim().is_empty()) {
                    validate_endpoint_syntax(label, url)?;
                }
            }
        }
        for (label, file) in [
            (
                "series_search_api_key_file",
                self.series_search_api_key_file.as_deref(),
            ),
            (
                "series_llm_api_key_file",
                self.series_llm_api_key_file.as_deref(),
            ),
        ] {
            if let Some(path) = file.filter(|v| !v.trim().is_empty()) {
                validate_secret_path(label, path)?;
            }
        }
        Ok(())
    }

    /// JSON Schema definition for config.schema RPC
    pub fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "MangaConfig",
            "title_ja": "漫画変換設定",
            "type": "object",
            "properties": {
                "watch_dirs": {
                    "type": "array",
                    "items": { "type": "string", "format": "path" },
                    "default": [DEFAULT_WATCH_DIR],
                    "title": "Watch directories",
                    "description": "Directories monitored for incoming manga archives",
                    "title_ja": "監視ディレクトリ",
                    "description_ja": "漫画アーカイブの受信を監視するディレクトリ"
                },
                "output_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_OUTPUT_DIR,
                    "title": "Output directory",
                    "description": "Destination directory for converted CBZ archives",
                    "title_ja": "出力ディレクトリ",
                    "description_ja": "変換した CBZ アーカイブの保存先"
                },
                "unknown_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_UNKNOWN_DIR,
                    "title": "Unknown directory",
                    "description": "Destination directory for unrecognized files",
                    "title_ja": "未分類ディレクトリ",
                    "description_ja": "判別できなかったファイルの保存先"
                },
                "work_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_WORK_DIR,
                    "title": "Work directory",
                    "description": "Temporary extraction and staging directory",
                    "title_ja": "作業ディレクトリ",
                    "description_ja": "展開と一時処理を行うディレクトリ"
                },
                "publish_dir": {
                    "type": ["string", "null"],
                    "format": "path",
                    "default": null,
                    "title": "Publish directory",
                    "description": "Optional destination for completed CBZ archives (e.g. a media server library). When unset, completed archives stay in output_dir",
                    "title_ja": "公開ディレクトリ",
                    "description_ja": "完成した CBZ を置く任意のディレクトリ（メディアサーバーのライブラリなど）。未設定の場合、完成したアーカイブは output_dir に残ります"
                },
                "workers": {
                    "type": "integer",
                    "minimum": 1,
                    "default": 2,
                    "title": "Workers",
                    "description": "Number of concurrent conversion threads",
                    "title_ja": "並列数",
                    "description_ja": "同時変換スレッド数"
                },
                "webp_quality": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 100,
                    "default": 92,
                    "title": "WebP quality",
                    "description": "Lossy WebP compression quality (1-100)",
                    "title_ja": "WebP 品質",
                    "description_ja": "非可逆 WebP 圧縮品質 (1-100)"
                },
                "lossless": {
                    "type": "boolean",
                    "default": false,
                    "title": "Lossless",
                    "description": "Encode images using lossless WebP compression",
                    "title_ja": "可逆圧縮",
                    "description_ja": "画像を可逆 WebP で圧縮する"
                },
                "images_only": {
                    "type": "boolean",
                    "default": false,
                    "title": "Images only",
                    "description": "Drop non-image files from output CBZ",
                    "title_ja": "画像のみ",
                    "description_ja": "出力 CBZ から画像以外のファイルを除外する"
                },
                "keep_non_images": {
                    "type": "boolean",
                    "default": true,
                    "title": "Keep non-image files",
                    "description": "Keep non-image files inside the output CBZ",
                    "title_ja": "画像以外も保持",
                    "description_ja": "出力 CBZ に画像以外のファイルを残す"
                },
                "remove_macos_metadata": {
                    "type": "boolean",
                    "default": true,
                    "title": "Remove macOS metadata",
                    "description": "Ignore __MACOSX metadata files when classifying archives",
                    "title_ja": "macOS メタデータを除外",
                    "description_ja": "アーカイブ判別時に __MACOSX メタデータを無視する"
                },
                "delete_original": {
                    "type": "boolean",
                    "default": false,
                    "title": "Delete original",
                    "description": "Delete source archive after successful conversion",
                    "title_ja": "元ファイルを削除",
                    "description_ja": "変換成功後に元のアーカイブを削除する"
                },
                "dry_run": {
                    "type": "boolean",
                    "default": false,
                    "title": "Dry run",
                    "description": "Validate archives without writing output",
                    "title_ja": "テスト実行",
                    "description_ja": "出力を書き込まずにアーカイブを検証する"
                },
                "manga_image_threshold": {
                    "type": "integer",
                    "default": 5,
                    "title": "Manga image threshold",
                    "description": "Minimum image count to classify an archive as manga",
                    "title_ja": "漫画判定の画像数しきい値",
                    "description_ja": "アーカイブを漫画と判定する最小画像数"
                },
                "overwrite": {
                    "type": "boolean",
                    "default": false,
                    "title": "Overwrite",
                    "description": "Overwrite destination CBZ if it already exists",
                    "title_ja": "上書き",
                    "description_ja": "既存の出力 CBZ があれば上書きする"
                },
                "series_subdir": {
                    "type": "boolean",
                    "default": true,
                    "title": "Series subdirectory",
                    "description": "Place each series under its own subdirectory in the output",
                    "title_ja": "シリーズ別サブディレクトリ",
                    "description_ja": "シリーズごとに出力先のサブディレクトリへ分ける"
                },
                "split_volumes": {
                    "type": "boolean",
                    "default": true,
                    "title": "Split volumes",
                    "description": "Split multi-volume archives into separate CBZ files",
                    "title_ja": "巻ごとに分割",
                    "description_ja": "複数巻をまとめたアーカイブを巻別の CBZ に分割する"
                },
                "dedupe_volumes": {
                    "type": "boolean",
                    "default": true,
                    "title": "Deduplicate volumes",
                    "description": "Skip volumes that already exist in the output",
                    "title_ja": "重複巻をスキップ",
                    "description_ja": "出力に既に存在する巻をスキップする"
                },
                "max_nested_extract_depth": {
                    "type": "integer",
                    "minimum": 0,
                    "default": 3,
                    "title": "Max nested extract depth",
                    "description": "Maximum depth for nested archive extraction",
                    "title_ja": "最大ネスト展開深度",
                    "description_ja": "入れ子アーカイブを展開する最大の深さ"
                },
                "max_input_size_gib": {
                    "type": "integer",
                    "minimum": 0,
                    "default": 20,
                    "title": "Max input size (GiB)",
                    "description": "Reject input archives larger than this many GiB",
                    "title_ja": "最大入力サイズ (GiB)",
                    "description_ja": "これより大きい入力アーカイブを拒否する"
                },
                "max_extracted_size_gib": {
                    "type": "integer",
                    "minimum": 0,
                    "default": 100,
                    "title": "Max extracted size (GiB)",
                    "description": "Refuse extraction when the decompressed size would exceed this many GiB",
                    "title_ja": "最大展開サイズ (GiB)",
                    "description_ja": "展開後のサイズがこの上限を超える場合は展開しない"
                },
                "max_file_count": {
                    "type": "integer",
                    "minimum": 0,
                    "default": 100000,
                    "title": "Max file count",
                    "description": "Refuse extraction when the archive contains more than this many entries",
                    "title_ja": "最大ファイル数",
                    "description_ja": "アーカイブ内のエントリ数がこの上限を超える場合は展開しない"
                },
                "reject_symlinks": {
                    "type": "boolean",
                    "default": true,
                    "title": "Reject symlinks",
                    "description": "Reject archives containing symbolic links",
                    "title_ja": "シンボリックリンクを拒否",
                    "description_ja": "シンボリックリンクを含むアーカイブを拒否する"
                },
                "scan_on_start": {
                    "type": "boolean",
                    "default": true,
                    "title": "Scan on start",
                    "description": "Scan watch_dirs on startup for existing files",
                    "title_ja": "起動時にスキャン",
                    "description_ja": "起動時に watch_dirs を走査して既存ファイルを処理する"
                },
                "series_resolver_enabled": {
                    "type": "boolean",
                    "default": false,
                    "title": "Series resolver",
                    "description": "Use configured bibliographic search and an LLM to estimate canonical series names (falls back to deterministic names)",
                    "title_ja": "シリーズ名解決",
                    "description_ja": "設定した検索と LLM で正式なシリーズ名を推定する（失敗時は決定的な名前へ自動フォールバック）"
                },
                "series_search_provider": {
                    "type": "string",
                    "default": "auto",
                    "title": "Search provider",
                    "description": "auto, google_books, mangadex, or searxng",
                    "title_ja": "検索プロバイダ",
                    "description_ja": "auto、google_books、mangadex、searxng のいずれか"
                },
                "series_search_endpoint": {
                    "type": ["string", "null"],
                    "default": null,
                    "title": "Search endpoint",
                    "description": "Optional search API base URL (required for searxng)",
                    "title_ja": "検索エンドポイント",
                    "description_ja": "検索 API のベース URL（SearXNG では必須）"
                },
                "series_search_api_key_file": {
                    "type": ["string", "null"],
                    "default": null,
                    "title": "Search API key file",
                    "description": "Optional absolute path to a mode 0600 secret file",
                    "title_ja": "検索 API キーファイル",
                    "description_ja": "検索 API キーを書いた権限 0600 の秘密ファイルの絶対パス"
                },
                "series_llm_base_url": {
                    "type": ["string", "null"],
                    "default": null,
                    "title": "LLM base URL",
                    "description": "OpenAI-compatible API base URL, local or external",
                    "title_ja": "LLM ベース URL",
                    "description_ja": "ローカルまたは外部の OpenAI 互換 API のベース URL"
                },
                "series_llm_model": {
                    "type": "string",
                    "default": "",
                    "title": "LLM model",
                    "description": "Instruction-tuned model identifier",
                    "title_ja": "LLM モデル",
                    "description_ja": "指示チューニング済みモデルの識別子"
                },
                "series_llm_api_key_file": {
                    "type": ["string", "null"],
                    "default": null,
                    "title": "LLM API key file",
                    "description": "Optional absolute path to a mode 0600 secret file",
                    "title_ja": "LLM API キーファイル",
                    "description_ja": "LLM API キーを書いた権限 0600 の秘密ファイルの絶対パス"
                },
                "series_allow_private_networks": {
                    "type": "boolean",
                    "default": false,
                    "title": "Allow private networks",
                    "description": "Allow resolver requests to private/loopback addresses (for local LLM or search services)",
                    "title_ja": "プライベートネットワークを許可",
                    "description_ja": "ローカル LLM / 検索サービス向けにプライベート・ループバック接続を許可する"
                },
                "series_preferred_language": {
                    "type": "string",
                    "default": "ja",
                    "title": "Preferred language",
                    "description": "Preferred canonical title language tag",
                    "title_ja": "優先言語",
                    "description_ja": "正式タイトルとして優先する言語タグ"
                },
                "series_min_confidence": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 100,
                    "default": 60,
                    "title": "Minimum confidence",
                    "description": "Minimum LLM confidence for accepting an estimated title",
                    "title_ja": "最低確信度",
                    "description_ja": "推定タイトルを採用する最低確信度 (0-100)"
                },
                "series_timeout_secs": {
                    "type": "integer",
                    "minimum": 5,
                    "maximum": 60,
                    "default": 20,
                    "title": "Resolver timeout (seconds)",
                    "description": "Total timeout budget for search and LLM resolution",
                    "title_ja": "解決タイムアウト (秒)",
                    "description_ja": "検索と LLM 解決に使う合計タイムアウト"
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout_cfg(watch: &str, output: &str, unknown: &str, work: &str) -> MangaConfig {
        MangaConfig {
            watch_dirs: vec![PathBuf::from(watch)],
            output_dir: PathBuf::from(output),
            unknown_dir: PathBuf::from(unknown),
            work_dir: PathBuf::from(work),
            ..MangaConfig::default()
        }
    }

    #[test]
    fn test_validate_layout_overlap_rejection() {
        // output nested inside watch is rejected
        assert!(
            layout_cfg("/srv/manga", "/srv/manga/cbz", "/srv/unknown", "/srv/work")
                .validate_layout()
                .is_err()
        );
        // watch nested inside output is rejected
        assert!(layout_cfg(
            "/srv/manga/incoming",
            "/srv/manga",
            "/srv/unknown",
            "/srv/work"
        )
        .validate_layout()
        .is_err());
        // disjoint siblings are valid
        assert!(layout_cfg(
            "/srv/manga/incoming",
            "/srv/manga/cbz",
            "/srv/manga/unknown",
            "/srv/manga/work"
        )
        .validate_layout()
        .is_ok());
    }

    #[test]
    fn test_publish_dir_overlap_rejection() {
        // publish_dir unset is always valid
        assert!(layout_cfg(
            "/srv/manga/incoming",
            "/srv/manga/output",
            "/srv/manga/unknown",
            "/srv/manga/work"
        )
        .validate_layout()
        .is_ok());

        // disjoint sibling publish dir is valid
        let mut cfg = layout_cfg(
            "/srv/manga/incoming",
            "/srv/manga/output",
            "/srv/manga/unknown",
            "/srv/manga/work",
        );
        cfg.publish_dir = Some(PathBuf::from("/srv/manga/published"));
        assert!(cfg.validate_layout().is_ok());

        // publish nested inside a watch dir
        cfg.publish_dir = Some(PathBuf::from("/srv/manga/incoming/published"));
        assert!(cfg.validate_layout().is_err());

        // watch dir nested inside publish dir
        cfg.publish_dir = Some(PathBuf::from("/srv/manga"));
        assert!(cfg.validate_layout().is_err());

        // publish nested inside output/work/unknown
        cfg.publish_dir = Some(PathBuf::from("/srv/manga/output/published"));
        assert!(cfg.validate_layout().is_err());
        cfg.publish_dir = Some(PathBuf::from("/srv/manga/work/published"));
        assert!(cfg.validate_layout().is_err());
        cfg.publish_dir = Some(PathBuf::from("/srv/manga/unknown/published"));
        assert!(cfg.validate_layout().is_err());
    }

    #[test]
    fn test_defaults_are_home_independent_and_schema_consistent() {
        let previous_home = std::env::var_os("HOME");
        std::env::set_var("HOME", "/tmp/mop-test-home-should-not-appear");
        let cfg = MangaConfig::default();
        if let Some(home) = previous_home {
            std::env::set_var("HOME", home);
        } else {
            std::env::remove_var("HOME");
        }

        assert_eq!(
            cfg.watch_dirs,
            vec![PathBuf::from("/var/lib/mop/manga/incoming")]
        );
        assert_eq!(cfg.output_dir, PathBuf::from("/var/lib/mop/manga/output"));
        assert_eq!(cfg.unknown_dir, PathBuf::from("/var/lib/mop/manga/unknown"));
        assert_eq!(cfg.work_dir, PathBuf::from("/var/lib/mop/manga/work"));
        assert_eq!(cfg.publish_dir, None);

        for path in [&cfg.output_dir, &cfg.unknown_dir, &cfg.work_dir] {
            assert!(
                !path
                    .to_string_lossy()
                    .contains("/tmp/mop-test-home-should-not-appear"),
                "default path must not depend on HOME: {}",
                path.display()
            );
        }
        assert!(cfg.validate_layout().is_ok());
    }

    #[test]
    fn test_schema_covers_all_config_fields_and_publish_dir_nullable() {
        let cfg = MangaConfig::default();
        let cfg_value = serde_json::to_value(&cfg).unwrap();
        let schema = MangaConfig::json_schema();
        let props = schema.get("properties").unwrap().as_object().unwrap();

        for key in cfg_value.as_object().unwrap().keys() {
            assert!(
                props.contains_key(key),
                "schema must describe every config field, missing: {key}"
            );
        }

        let publish = props.get("publish_dir").unwrap();
        assert_eq!(
            publish.get("type").unwrap(),
            &serde_json::json!(["string", "null"])
        );
        assert!(publish.get("default").unwrap().is_null());
        assert!(publish.get("title").is_some());
        assert!(publish.get("description").is_some());

        let watch = props.get("watch_dirs").unwrap();
        assert_eq!(watch["items"]["format"], "path");
        assert_eq!(watch["items"]["type"], "string");
        for key in ["output_dir", "unknown_dir", "work_dir"] {
            assert_eq!(props[key]["format"], "path");
            assert!(props[key].get("title").is_some(), "{key} missing title");
            assert!(
                props[key].get("description").is_some(),
                "{key} missing description"
            );
        }
        // numeric/boolean entries carry defaults for the form
        assert_eq!(props["workers"]["default"], 2);
        assert_eq!(props["split_volumes"]["default"], true);
    }

    #[test]
    fn test_deserialization_preserves_explicit_settings() {
        let input = serde_json::json!({
            "watch_dirs": ["/custom/incoming"],
            "output_dir": "/custom/out",
            "workers": 4,
            "publish_dir": "/custom/pub",
            "split_volumes": false,
            "manga_image_threshold": 9,
        });
        let cfg: MangaConfig = serde_json::from_value(input).unwrap();

        assert_eq!(cfg.watch_dirs, vec![PathBuf::from("/custom/incoming")]);
        assert_eq!(cfg.output_dir, PathBuf::from("/custom/out"));
        assert_eq!(cfg.publish_dir, Some(PathBuf::from("/custom/pub")));
        assert_eq!(cfg.workers, 4);
        assert!(!cfg.split_volumes);
        assert_eq!(cfg.manga_image_threshold, 9);

        // untouched fields fall back to system defaults
        assert_eq!(cfg.unknown_dir, PathBuf::from("/var/lib/mop/manga/unknown"));
        assert_eq!(cfg.work_dir, PathBuf::from("/var/lib/mop/manga/work"));
        assert!(cfg.scan_on_start);
        assert_eq!(cfg.max_input_size_gib, 20);
    }

    #[test]
    fn test_publish_dir_defaults_to_none_when_omitted() {
        let input = serde_json::json!({
            "watch_dirs": ["/w"],
            "output_dir": "/o",
            "unknown_dir": "/u",
            "work_dir": "/t"
        });
        let cfg: MangaConfig = serde_json::from_value(input).unwrap();
        assert_eq!(cfg.publish_dir, None);
    }
}
