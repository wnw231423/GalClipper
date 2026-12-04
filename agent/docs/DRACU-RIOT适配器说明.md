# DRACU-RIOT! 适配器说明

## 1. 核心特性与文件路径

- 源码目录：[src/games/dracuriot/](../../src/games/dracuriot/)
  - [mod.rs](../../src/games/dracuriot/mod.rs)：`DracuRiotAdapter` 实现、`capabilities()`（声明 `ja / en / zh-CN / zh-TW`）与 `runtime_options()`。
  - [options.rs](../../src/games/dracuriot/options.rs)：注册 `play_language`、`bilingual`、`sub_language` 三个运行时选项，以及 `PlaybackLanguage` / `SubtitleConfig` / `resolve_subtitle`。
  - [index.rs](../../src/games/dracuriot/index.rs)：扫描解密脚本（含多语言 `.psb.scn` / `.tjs` 与 `.ks`），处理同句多角合说并写入 `dialogue.tsv`。
  - [play.rs](../../src/games/dracuriot/play.rs)：在临时运行目录准备孤立存档（优先从 Steam Cloud 与 `%APPDATA%\YuzuSoft\dracuriot` 只读复制初始存档）、编码 UTF-16LE 控制文件、生成动态 KAG `playlist.ks`、解析标准输出同步事件。
  - [runtime/play.tjs](../../src/games/dracuriot/runtime/play.tjs)：注入 Kirikiri Z 的轻量运行时脚本，负责窗体尺寸控制、双语字幕切换、转场效果与录制心跳对齐。

## 2. 索引准备脚本（C# + Python）

当需要从游戏原始 `data.xp3` / `datah.xp3` 重新构建离线 `dialogue.tsv` 时，使用 [tools/dracuriot/prepare_index.py](../../tools/dracuriot/prepare_index.py)：

```powershell
python tools/dracuriot/prepare_index.py
```

其内部流程为：
1. 若需要读取 XP3 封包且尚未编译提取器，则自动调用 Windows 自带 .NET Framework 4 `csc.exe` 编译 [tools/dracuriot/Xp3SceneExtractor.cs](../../tools/dracuriot/Xp3SceneExtractor.cs)（引用 GARbro 的 `GameRes.dll` / `ArcFormats.dll`，完全替代旧版 PowerShell 脚本）。
2. 提取所需的场景 `.ks` 与 `.scn` 文件到临时目录，调用 `cargo run --bin galc -- index` 生成统一索引 `%LOCALAPPDATA%\GalClipper\1340140\dialogue.tsv`。

## 3. 实机与探针测试（位于 `agent/tests/`）

- 实时音频捕获集成测试：[agent/tests/live_dracuriot.rs](../tests/live_dracuriot.rs)（默认标记 `#[ignore]`，需真实安装 DRACU-RIOT! 与 WASAPI 回环设备）：
  ```powershell
  cargo test --test live_dracuriot -- --ignored
  ```
- Kirikiri 入口行为探测示例：[agent/tests/probe_entry/](../tests/probe_entry/main.rs)：
  ```powershell
  cargo run --example probe-entry
  ```
