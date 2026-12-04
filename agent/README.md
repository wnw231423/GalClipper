# GalClipper Agent 工作区说明

本目录用于存放 AI Agent 维护的设计文档、诊断工具、硬件/实机测试以及临时生成物（参见 [AGENT.md](./AGENT.md)）。

## 目录结构

```text
agent/
├── AGENT.md                        # Agent 约束规范（必读）
├── README.md                       # 本索引说明
├── docs/                           # 架构与使用文档
│   ├── 架构设计.md                  # 通用核心与游戏专属适配器分层设计
│   ├── CLI使用说明.md               # galc 命令行参数、配置、录制与示例
│   ├── GUI使用说明.md               # galc-gui 界面操作与多游戏视图说明
│   └── DRACU-RIOT适配器说明.md      # DRACU-RIOT!（Kirikiri Z）实现与脚本工具说明
└── tests/                          # 非项目通用的诊断/实机测试与探针
    ├── live_dracuriot.rs           # 需本地实机与声卡的 WASAPI 音频捕获集成测试 (#[ignore])
    └── probe_entry/                # Kirikiri 入口探测辅助示例（cargo example: probe-entry）
        ├── main.rs
        ├── entry.tjs
        └── common-entry.ks
```

> 说明：离线可重复运行的单元测试与集成测试位于项目根目录 [tests/](../tests/) 下：`tests/search.rs`、`tests/playback.rs`、`tests/gui.rs`。
