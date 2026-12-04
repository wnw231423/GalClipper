# 软件自带独立依赖目录 (`deps/`)

GalClipper 在录制与切片导出时默认使用软件自带的独立静态版 `ffmpeg.exe`，无需在目标机器系统 `PATH` 中预先安装 FFmpeg。

## 目录结构

```text
deps/
├── README.md
└── ffmpeg/
    └── ffmpeg.exe    # 独立的静态编译 FFmpeg（git 忽略，由 tools/bundle_release.py 自动同步或随发布包分发）
```

## 查找优先级（当 `recording.ffmpeg_path = "auto"` 或为历史默认值 `"ffmpeg"` 时）

1. 环境变量 `GALC_FFMPEG`（若显式设置）
2. 可执行程序同级目录：`deps/ffmpeg/ffmpeg.exe` 或同级 `ffmpeg.exe`（便携发布包默认走此路径）
3. 当前工作目录：`./deps/ffmpeg/ffmpeg.exe`（本地开发 `cargo run` / `cargo test` 默认走此路径）
4. 用户应用托管目录：`%LOCALAPPDATA%\GalClipper\deps\ffmpeg\ffmpeg.exe`（全局 `cargo install` 安装的二进制优先走此路径）
5. 系统 `PATH` 中的 `ffmpeg`（最后兜底）

## 同步与打包命令

```powershell
# 从本机已有静态 ffmpeg.exe 同步一份独立副本到 deps/ 与 %LOCALAPPDATA%\GalClipper\deps\
python tools/bundle_release.py --sync-deps

# 构建发布版可执行文件并组装完整的免依赖便携包至 dist/GalClipper-win64/
python tools/bundle_release.py --package
```
