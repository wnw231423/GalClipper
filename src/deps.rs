use std::env;
use std::path::{Path, PathBuf};

/// Origin from which the FFmpeg executable path was resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfmpegSource {
    Explicit,
    EnvVar,
    BundledExeDir,
    BundledWorkspace,
    AppLocalDeps,
    SystemPath,
}

impl FfmpegSource {
    /// Returns a human-readable Chinese description of the resolved source.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Explicit => "自定义路径",
            Self::EnvVar => "环境变量 GALC_FFMPEG",
            Self::BundledExeDir => "程序内置依赖 (deps/ffmpeg)",
            Self::BundledWorkspace => "项目内置依赖 (deps/ffmpeg)",
            Self::AppLocalDeps => "应用托管依赖 (%LOCALAPPDATA%/GalClipper/deps)",
            Self::SystemPath => "系统 PATH",
        }
    }
}

/// Resolved FFmpeg executable path and where it was located.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedFfmpeg {
    pub path: PathBuf,
    pub source: FfmpegSource,
}

/// Returns whether a configured `recording.ffmpeg_path` delegates discovery to built-in resolution.
pub fn is_auto_ffmpeg(configured: &str) -> bool {
    let trimmed = configured.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("auto")
        || trimmed.eq_ignore_ascii_case("ffmpeg")
        || trimmed.eq_ignore_ascii_case("ffmpeg.exe")
}

/// Resolves FFmpeg across explicit config, `GALC_FFMPEG`, bundled exe/workspace `deps/`,
/// `%LOCALAPPDATA%\GalClipper\deps\`, and finally system PATH.
pub fn resolve_ffmpeg_with_roots(
    configured: &str,
    env_override: Option<&Path>,
    exe_dir: Option<&Path>,
    cwd: Option<&Path>,
    local_appdata: Option<&Path>,
) -> ResolvedFfmpeg {
    if !is_auto_ffmpeg(configured) {
        return ResolvedFfmpeg {
            path: PathBuf::from(configured.trim()),
            source: FfmpegSource::Explicit,
        };
    }

    if let Some(env_path) = env_override.filter(|p| !p.as_os_str().is_empty()) {
        return ResolvedFfmpeg {
            path: env_path.to_path_buf(),
            source: FfmpegSource::EnvVar,
        };
    }

    if let Some(dir) = exe_dir {
        let bundled = dir.join("deps").join("ffmpeg").join("ffmpeg.exe");
        if bundled.is_file() {
            return ResolvedFfmpeg {
                path: bundled,
                source: FfmpegSource::BundledExeDir,
            };
        }
        let sibling = dir.join("ffmpeg.exe");
        if sibling.is_file() {
            return ResolvedFfmpeg {
                path: sibling,
                source: FfmpegSource::BundledExeDir,
            };
        }
    }

    if let Some(dir) = cwd {
        let workspace_dep = dir.join("deps").join("ffmpeg").join("ffmpeg.exe");
        if workspace_dep.is_file() {
            return ResolvedFfmpeg {
                path: workspace_dep,
                source: FfmpegSource::BundledWorkspace,
            };
        }
    }

    if let Some(dir) = local_appdata {
        let app_dep = dir
            .join("GalClipper")
            .join("deps")
            .join("ffmpeg")
            .join("ffmpeg.exe");
        if app_dep.is_file() {
            return ResolvedFfmpeg {
                path: app_dep,
                source: FfmpegSource::AppLocalDeps,
            };
        }
    }

    ResolvedFfmpeg {
        path: PathBuf::from("ffmpeg"),
        source: FfmpegSource::SystemPath,
    }
}

/// Resolves the FFmpeg executable using the current process environment and standard directories.
pub fn resolve_ffmpeg(configured: &str) -> ResolvedFfmpeg {
    let env_override = env::var_os("GALC_FFMPEG")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let exe_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cwd = env::current_dir().ok();
    let local_appdata = env::var_os("LOCALAPPDATA")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    resolve_ffmpeg_with_roots(
        configured,
        env_override.as_deref(),
        exe_dir.as_deref(),
        cwd.as_deref(),
        local_appdata.as_deref(),
    )
}
