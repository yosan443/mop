use std::path::PathBuf;

pub use mop_plugin_common::paths::normalize;
use serde::{Deserialize, Serialize};

const DEFAULT_WATCH_DIR: &str = "/var/lib/mop/video/incoming";
const DEFAULT_VIDEO_DIR: &str = "/var/lib/mop/video/output";
const DEFAULT_WORK_DIR: &str = "/var/lib/mop/video/work";

fn default_watch_dir() -> PathBuf {
    PathBuf::from(DEFAULT_WATCH_DIR)
}

fn default_video_dir() -> PathBuf {
    PathBuf::from(DEFAULT_VIDEO_DIR)
}

fn default_work_dir() -> PathBuf {
    PathBuf::from(DEFAULT_WORK_DIR)
}

/// Runtime configuration for mop-plugin-video.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoConfig {
    pub watch_dirs: Vec<PathBuf>,
    pub video_dir: PathBuf,
    pub work_dir: PathBuf,
    pub workers: usize,
    pub preset: String,
    pub crf: u32,
    pub delete_original: bool,
    pub overwrite: bool,
    pub scan_on_start: bool,
    pub manga_image_threshold: usize,
    pub remove_macos_metadata: bool,
}

impl Default for VideoConfig {
    fn default() -> Self {
        VideoConfig {
            watch_dirs: vec![default_watch_dir()],
            video_dir: default_video_dir(),
            work_dir: default_work_dir(),
            workers: 1,
            preset: "medium".to_string(),
            crf: 23,
            delete_original: false,
            overwrite: false,
            scan_on_start: true,
            manga_image_threshold: 5,
            remove_macos_metadata: true,
        }
    }
}

impl VideoConfig {
    pub fn validate_layout(&self) -> Result<(), String> {
        if self.watch_dirs.is_empty() {
            return Err("At least one watch_dir must be configured".to_string());
        }
        if self.workers == 0 {
            return Err("workers must be at least 1".to_string());
        }

        // Mutual non-overlap between watch_dirs and [video_dir, work_dir]
        for out in [&self.video_dir, &self.work_dir] {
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

        // Mutual non-overlap between video_dir and work_dir
        let vid_norm = normalize(&self.video_dir);
        let wrk_norm = normalize(&self.work_dir);
        if vid_norm.starts_with(&wrk_norm) || wrk_norm.starts_with(&vid_norm) {
            return Err(format!(
                "video_dir ({}) and work_dir ({}) must not overlap",
                vid_norm.display(),
                wrk_norm.display()
            ));
        }

        Ok(())
    }

    /// JSON Schema definition for config.schema RPC
    pub fn json_schema() -> serde_json::Value {
        serde_json::json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "title": "VideoConfig",
            "title_ja": "動画変換設定",
            "type": "object",
            "properties": {
                "watch_dirs": {
                    "type": "array",
                    "items": { "type": "string", "format": "path" },
                    "default": [DEFAULT_WATCH_DIR],
                    "title": "Watch directories",
                    "description": "Directories monitored for incoming video files and archives",
                    "title_ja": "監視ディレクトリ",
                    "description_ja": "動画ファイルとアーカイブの受信を監視するディレクトリ"
                },
                "video_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_VIDEO_DIR,
                    "title": "Video output directory",
                    "description": "Destination directory for transcoded HEVC MP4 videos",
                    "title_ja": "動画出力ディレクトリ",
                    "description_ja": "トランスコードした HEVC MP4 の保存先"
                },
                "work_dir": {
                    "type": "string",
                    "format": "path",
                    "default": DEFAULT_WORK_DIR,
                    "title": "Work directory",
                    "description": "Temporary extraction and processing directory",
                    "title_ja": "作業ディレクトリ",
                    "description_ja": "一時展開と処理を行うディレクトリ"
                },
                "workers": {
                    "type": "integer",
                    "minimum": 1,
                    "default": 1,
                    "title": "Workers",
                    "description": "Number of concurrent transcode workers",
                    "title_ja": "並列数",
                    "description_ja": "同時トランスコードワーカー数"
                },
                "preset": {
                    "type": "string",
                    "default": "medium",
                    "title": "x265 preset",
                    "description": "x265 encoding preset (e.g. ultrafast, fast, medium, slow)",
                    "title_ja": "x265 プリセット",
                    "description_ja": "x265 エンコードプリセット（ultrafast, fast, medium, slow など）"
                },
                "crf": {
                    "type": "integer",
                    "minimum": 0,
                    "maximum": 51,
                    "default": 23,
                    "title": "CRF",
                    "description": "Constant Rate Factor (0-51, lower means higher quality)",
                    "title_ja": "CRF",
                    "description_ja": "Constant Rate Factor（0-51、小さいほど高画質）"
                },
                "delete_original": {
                    "type": "boolean",
                    "default": false,
                    "title": "Delete original",
                    "description": "Delete source video after successful transcode",
                    "title_ja": "元ファイルを削除",
                    "description_ja": "トランスコード成功後に元の動画を削除する"
                },
                "overwrite": {
                    "type": "boolean",
                    "default": false,
                    "title": "Overwrite",
                    "description": "Overwrite destination video if it already exists",
                    "title_ja": "上書き",
                    "description_ja": "既存の出力動画があれば上書きする"
                },
                "scan_on_start": {
                    "type": "boolean",
                    "default": true,
                    "title": "Scan on start",
                    "description": "Scan watch_dirs on startup for existing videos",
                    "title_ja": "起動時にスキャン",
                    "description_ja": "起動時に watch_dirs を走査して既存の動画を処理する"
                },
                "manga_image_threshold": {
                    "type": "integer",
                    "default": 5,
                    "title": "Manga image threshold",
                    "description": "Minimum image count to classify an archive as manga",
                    "title_ja": "漫画判定の画像数しきい値",
                    "description_ja": "アーカイブを漫画と判定する最小画像数"
                },
                "remove_macos_metadata": {
                    "type": "boolean",
                    "default": true,
                    "title": "Remove macOS metadata",
                    "description": "Ignore macOS metadata files when classifying archives",
                    "title_ja": "macOS メタデータを除外",
                    "description_ja": "アーカイブ判別時に macOS メタデータファイルを無視する"
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout_cfg(watch: &str, video: &str, work: &str) -> VideoConfig {
        VideoConfig {
            watch_dirs: vec![PathBuf::from(watch)],
            video_dir: PathBuf::from(video),
            work_dir: PathBuf::from(work),
            ..VideoConfig::default()
        }
    }

    #[test]
    fn test_validate_layout_overlap_rejection() {
        // video_dir nested inside watch is rejected
        assert!(layout_cfg("/srv/videos", "/srv/videos/mp4", "/srv/work")
            .validate_layout()
            .is_err());
        // watch nested inside video_dir is rejected
        assert!(
            layout_cfg("/srv/videos/incoming", "/srv/videos", "/srv/work")
                .validate_layout()
                .is_err()
        );
        // disjoint siblings are valid
        assert!(layout_cfg(
            "/srv/videos/incoming",
            "/srv/videos/transcoded",
            "/srv/videos/work"
        )
        .validate_layout()
        .is_ok());
    }

    #[test]
    fn test_config_defaults_and_schema() {
        let cfg = VideoConfig::default();
        assert_eq!(cfg.manga_image_threshold, 5);
        assert!(cfg.remove_macos_metadata);

        let schema = VideoConfig::json_schema();
        let properties = schema.get("properties").unwrap();
        assert!(properties.get("manga_image_threshold").is_some());
        assert!(properties.get("remove_macos_metadata").is_some());
    }

    #[test]
    fn test_defaults_are_home_independent_and_schema_consistent() {
        let previous_home = std::env::var_os("HOME");
        std::env::set_var("HOME", "/tmp/mop-test-home-should-not-appear");
        let cfg = VideoConfig::default();
        if let Some(home) = previous_home {
            std::env::set_var("HOME", home);
        } else {
            std::env::remove_var("HOME");
        }

        assert_eq!(
            cfg.watch_dirs,
            vec![PathBuf::from("/var/lib/mop/video/incoming")]
        );
        assert_eq!(cfg.video_dir, PathBuf::from("/var/lib/mop/video/output"));
        assert_eq!(cfg.work_dir, PathBuf::from("/var/lib/mop/video/work"));

        for path in [&cfg.video_dir, &cfg.work_dir] {
            assert!(
                !path
                    .to_string_lossy()
                    .contains("/tmp/mop-test-home-should-not-appear"),
                "default path must not depend on HOME: {}",
                path.display()
            );
        }
        assert!(cfg.validate_layout().is_ok());

        let cfg_value = serde_json::to_value(&cfg).unwrap();
        let schema = VideoConfig::json_schema();
        let props = schema.get("properties").unwrap().as_object().unwrap();
        for key in cfg_value.as_object().unwrap().keys() {
            assert!(
                props.contains_key(key),
                "schema must describe every config field, missing: {key}"
            );
        }
        assert_eq!(props["watch_dirs"]["items"]["format"], "path");
        assert_eq!(props["video_dir"]["format"], "path");
        assert_eq!(props["work_dir"]["format"], "path");
        assert!(props["preset"].get("title").is_some());
        assert!(props["crf"].get("description").is_some());
    }

    #[test]
    fn test_deserialization_preserves_explicit_settings() {
        let input = serde_json::json!({
            "watch_dirs": ["/custom/videos"],
            "video_dir": "/custom/out",
            "preset": "slow",
            "crf": 18,
            "delete_original": true,
            "workers": 3,
        });
        let cfg: VideoConfig = serde_json::from_value(input).unwrap();

        assert_eq!(cfg.watch_dirs, vec![PathBuf::from("/custom/videos")]);
        assert_eq!(cfg.video_dir, PathBuf::from("/custom/out"));
        assert_eq!(cfg.preset, "slow");
        assert_eq!(cfg.crf, 18);
        assert!(cfg.delete_original);
        assert_eq!(cfg.workers, 3);

        // untouched fields fall back to system defaults
        assert_eq!(cfg.work_dir, PathBuf::from("/var/lib/mop/video/work"));
        assert!(cfg.scan_on_start);
        assert_eq!(cfg.manga_image_threshold, 5);
        assert!(!cfg.overwrite);
    }
}
