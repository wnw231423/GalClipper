# CLI 使用说明 (`galc`)

## 1. 基本命令总览

```text
galc games
galc config [show|path|init [--force]] [--config <路径>]
galc index <脚本目录> [-a|--adapter <适配器ID>]
galc search [<角色名>] <关键词或正则> [选项...]
```

## 2. 查看游戏适配器与选项

```powershell
galc games
```

会列出所有已注册的游戏适配器、状态（`[就绪]` / `[TODO]`）、支持语言，以及该游戏自主注册的专属运行时选项（key、类型、可选值、默认值与说明）。

## 3. 搜索与播放选项

- **全角色与多角色检索**：
  - 省略 `<角色名>` 或传入 `""` / `*` 可在全部角色台词中搜索：`galc search "早上好"`
  - 支持多人同时发声条目（如 `美羽・梓`）：搜任意单个角色名即可命中。
- **单语正则表达式搜索（不跨语言）**：
  - 加 `-E` / `--regex` 在指定 `-l <语言>`（默认 `ja`）内按正则检索；可通过 `--no-regex` 临时覆盖配置中的 `regex = true`。
- **传递游戏专属运行时选项**：
  - 通用参数 `--game-opt <key=value>`（可多次传入），例如：
    ```powershell
    galc search 美羽 早上好 -l zh-CN --game-opt play_language=zh-CN --game-opt bilingual=true --game-opt sub_language=ja
    ```
  - 常用快捷参数（映射至对应游戏选项）：
    - `--play-lang auto|ja|en|zh-CN|zh-TW`
    - `--bilingual` / `--no-bilingual`
    - `--sub-lang ja|en|zh-CN|zh-TW`
- **窗口显示与自动化转场**：
  - `--auto`：启动即自动连续播放
  - `--size 1080p|720p|1920x1080|fullscreen` / `--fullscreen`
  - `-t|--transition crossfade|fade|wipe|none`、`--transition-ms <毫秒>`
  - `-s|--select 1,3-5`（非交互选中）、`--no-play`（仅列结果）

## 4. 录屏切片导出

```powershell
galc search 美羽 早上好 -l zh-CN -s 1,2 -r .\clips --fps 60 --post-wait 800
```

会在目标目录导出 `001.mp4`、`002.mp4`… 以及时间轴清单 `manifest.json`。FFmpeg 优先使用随程序内置的 `deps/ffmpeg/ffmpeg.exe`（可用 `galc config show` 查看当前实际解析路径与来源）。

## 5. 配置文件与迁移

配置文件默认位于 `%LOCALAPPDATA%\GalClipper\config.toml`（可用 `GALC_CONFIG` 或 `--config` 覆盖）：
- `galc config path`：打印配置文件路径
- `galc config init [--force]`：生成默认配置
- `galc config show`：查看合并后的配置、[games.<id>] 选项及 FFmpeg 实际解析路径

> 旧版本 `[playback]` 中的 `language` / `bilingual` / `sub_language` 在解析时会自动迁移至 `[games.dracuriot]`，不会影响原有配置兼容性。
