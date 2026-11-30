<div align="center">

<img src="docs/images/icon.png" alt="TextCraft" width="128" height="128">

# TextCraft

**专为 Windows 与 ArtCraft 生态打造的纯 Rust 高性能纯文本与代码编辑器。**

<p><a href="README.md">English</a> · <strong>简体中文</strong></p>

毫秒级打开超大日志与历史编码文件，内置多光标、居中可拖动「查找 / 替换 / 标记 / 对比 / 多文件」浮窗与统一通知中心，并通过同一套无头引擎向 CLI 与 MCP Agent 暴露完整能力。零 Electron、零 WebView、全工作区禁止 `unsafe`。

[![written in Rust](https://img.shields.io/badge/纯%20Rust-2B458F?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![runs on Windows](https://img.shields.io/badge/运行平台-Windows-2B458F?style=flat-square)](https://github.com/tzhaos/textcraft/releases)
[![license MIT / Apache-2.0](https://img.shields.io/badge/开源协议-MIT%20%2F%20Apache--2.0-2B458F?style=flat-square)](LICENSE-MIT)
[![agents MCP · CLI](https://img.shields.io/badge/Agent-MCP%20%C2%B7%20CLI-2B458F?style=flat-square)](#面向-agent-与自动化cli-与-mcp)

<p>
  <a href="#界面一览">界面一览</a> ·
  <a href="#为什么选择-textcraft">为什么选择 TextCraft</a> ·
  <a href="#核心能力">核心能力</a> ·
  <a href="#实测性能">实测性能</a> ·
  <a href="#快速开始">快速开始</a> ·
  <a href="#面向-agent-与自动化cli-与-mcp">CLI 与 MCP</a> ·
  <a href="#项目架构">项目架构</a> ·
  <a href="#下载安装">下载安装</a> ·
  <a href="#开源协议">开源协议</a>
</p>

<img src="docs/images/zh/hero.png" alt="TextCraft 主界面（ArtCraft Pro 深色主题与深靛蓝强调色）" width="100%">

</div>

---

## 界面一览

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-search-notifications.png" alt="居中可拖动搜索浮窗与实时下载进度通知" width="100%">
      <br>
      <strong>居中可拖动搜索浮窗 &amp; 实时进度通知。</strong> 5 标签非模态浮窗（查找、替换、标记、对比、多文件）配合右下角轻量 Toast 队列，实时展示更新下载进度（<code>MB / MB · %</code>）与取消按钮。
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-compare-center.png" alt="快速对比标签页与状态栏通知中心抽屉" width="100%">
      <br>
      <strong>一键文件对比 &amp; 通知中心。</strong> 在浮窗内直接与磁盘原稿、任意已打开标签页、分屏两侧或本地任意文件发起 Diff；点击状态栏右下角铃铛即可随时回看通知历史与就绪更新。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-diff.png" alt="内置并排差异对比视图" width="100%">
      <br>
      <strong>内置并排差异对比。</strong> 字符级行内变更高亮、双侧同步滚动与 <code>F7</code> / <code>Shift+F7</code> 差异块快速跳转，开箱即用无需额外插件。
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-split.png" alt="灵活的多方向分屏工作区" width="100%">
      <br>
      <strong>灵活的多方向分屏。</strong> 支持向左、向右、向下自由拆分与拖放分屏手势、双栏同步滚动，每个分屏拥有独立标签栏。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-settings.png" alt="外观设置、深靛蓝强调色与显示流畅度" width="100%">
      <br>
      <strong>ArtCraft 套件主题 &amp; 自适应 DPI/高刷。</strong> 默认深靛蓝强调色，支持跨屏每显示器 DPI 物理像素对齐、60–240+ Hz 刷新率自适应、交互式快捷键录制与原生简体中文界面。
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-preview-outline.png" alt="Antigravity 风格 Markdown 分屏预览、Alerts 提示框、语法高亮代码卡与文档大纲" width="100%">
      <br>
      <strong>Antigravity 风格 Markdown &amp; 文档大纲（按需加载）。</strong> 打开 <code>.txt</code> 零额外开销，打开 <code>.md</code> 按需激活：真粗体/斜体、5 种语义 Alerts 卡片、<code>syntect</code> 代码高亮与一键复制、比例对齐表格、本地 PNG 配图、可勾选复选框与单文件大纲。
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-markdown-live.png" alt="Typora 风格单视图 Markdown 所见即所得与可自定义矢量工具栏" width="100%">
      <br>
      <strong>Typora 风格所见即所得 &amp; 可自定义矢量工具栏。</strong> 27 个纯 Rust 像素对齐矢量图标，支持 <code>源码</code> / <code>分屏</code> / <code>实时</code> 一键切换，并可在 <code>设置 -&gt; 工具栏</code> 精细调节悬浮/停靠位置、三档尺寸、配色方案与六组功能开关。
    </td>
    <td width="50%" valign="top">
      <img src="docs/images/zh/tour-workspace.png" alt="工作区模式按需加载文件夹树与状态栏模式切换器" width="100%">
      <br>
      <strong>极简 / 标准 / 工作区三层按需架构。</strong> 状态栏左下角随时切换：<code>极简模式</code> 专注单窗编辑，<code>标准模式</code> 提供分屏与大纲（零文件树内存），<code>工作区模式</code> 按需挂载单层懒加载文件夹树，切出即刻释放内存。
    </td>
  </tr>
</table>

---

## 为什么选择 TextCraft

- **上手即熟悉。** 多标签、多方向分屏、多光标、书签、代码折叠以及居中可拖动的「查找 / 替换 / 标记 / 对比 / 多文件」浮窗——Notepad++ 与 VS Code 用户最看重的高频能力开箱即用。
- **真正读懂你的文件。** 自动识别并无损读写 17 种现实世界编码（`UTF-8`、`UTF-8 BOM`、`UTF-16LE/BE`、`GB18030`、`Big5`、`Shift_JIS`、`EUC-KR`、`Windows-1252` 等），带二进制嗅探与崩溃安全原子写盘（`craft-atomic`）。
- **极致性能。** 纯 Rust `ropey` 绳索缓冲区、大文件保护模式（>16 MiB 可配置）、零拷贝流式检索（`1,161 MiB/s`）、惰性标签页加载（50 文件打开提速 `46.4×`）与单实例 IPC。
- **为 Windows 深度打磨。** 直接构建于 `eframe` + `wgpu` + `craft-ui` 之上，具备跨屏 DPI 物理像素锐化、60–240+ Hz 自适应流畅度、零管理员权限右键菜单与原生 `.msi` / 绿色版 `.zip` 分发。
- **面向 Agent 与自动化。** 全部文档操作运行在无头 `textcraft-engine` 上，同步暴露给 `textcraft-cli` 与路径沙箱化的 JSON-RPC 2.0 MCP 服务（14 个工具）。
- **本地隐私与内存安全。** 纯本地运行、零遥测上报；全工作区启用 `#![forbid(unsafe_code)]`，生产路径零 `unwrap`/`expect`/`panic`。
- **开放透明。** 采用 `MIT OR Apache-2.0` 双协议开源，构建于开放的 [ArtCraft](https://github.com/storytold) `craft-libs` 设计体系。

---

## 核心能力

| 模块 | 能力清单 |
| --- | --- |
| **编辑与导航** | Rope 文本缓冲、多光标原子编辑（`Alt+Click`、`Ctrl+Alt+Up/Down`、`Alt+J`、`Ctrl+Shift+L`、`Alt+Enter` 全部匹配转多光标）、列/块选择（`Alt+Shift`）、多行智能缩进、成对括号自动补全与成对退格、同词高亮、滚动条总览标记、书签（`Ctrl+F2`/`F2`）、代码折叠、相对语义宏录制与回放（`Ctrl+Shift+R` / `Ctrl+Shift+M`）。 |
| **查找、标记与对比** | 居中可拖动 5 标签搜索浮窗（`查找`、`替换`、`标记`、`对比`、`多文件`）——普通 / 扩展(`\n`) / 正则三模式、查找与替换历史记录、选区内查找、环绕查找、保留大小写替换、跨全部打开标签页替换、书签标记/提取到新标签页/复制匹配行/仅保留或删除匹配行、支持 `.gitignore` 与通配符过滤的多线程并行多文件检索，以及一键磁盘/标签页/分屏/本地文件对比。 |
| **日志与结构化工具** | 实时日志追踪（`Tail -f`）、无损 **实时行筛选**（`Ctrl+Alt+F`，支持正则与反向筛选）、`.log` 级别语法高亮、**CSV / TSV 彩虹列着色**、**按需 MarkCraft Markdown 引擎**（`源码` / `分屏` / `实时所见即所得` + 可自定义 27 图标矢量工具栏）、**单文件文档大纲**（`Ctrl+Shift+O`）、**极简 / 标准 / 工作区三层按需工作台**（工作区懒加载文件夹树）、`Ctrl+P` 模糊快切与 `Ctrl+Tab` MRU 切页；纯 Rust JSON / XML / TOML 格式化与压缩、Base64 / URL / `\uXXXX` 编解码、CJK 列对齐、数值/字典排序、合并行（`Ctrl+J`）、批量行编号、去重与反转。 |
| **显示与通知系统** | 跨屏每显示器 DPI 与原生刷新率（`60–240+ Hz`）实时感知、物理像素网格对齐、帧率无关平滑滚动；统一右下角悬浮 Toast 队列（带实时进度条与悬停暂停）、状态栏通知中心铃铛抽屉，以及基于 `craft-update` 的非阻塞自更新（实时 `MB / MB · %` 下载进度、取消、断点续传、SHA-256 校验与一键重启更新）。 |
| **导出与系统集成** | 纯 Rust 原生 PDF 1.7 导出（`craft-pdf`，拉丁 + 中文）、ArtCraft 套件主题实时同步（`craft-theme-store`）、交互式 `设置 -> 快捷键` 自定义与冲突检测、完整中英文界面，以及零管理员权限的 Windows 资源管理器右键菜单。 |

---

## 实测性能

Windows x64 Release 模式实测（`cargo xtask bench`）：

| 基准测试项 | 实测结果 |
| --- | --- |
| 32 MiB 流式分块读盘（`256 KiB` → `RopeBuilder`） | **21.48 ms**（`1,489.5 MiB/s`） |
| 32 MiB 流式原子写盘（`craft-atomic` 零全量 `String`） | **23.18 ms**（`1,380.7 MiB/s`） |
| 32 MiB 脏草稿防崩快照（UI 主线程移交耗时） | **6.6 µs**（`O(1)` Arc `Rope` → 后台独立 `.draft`） |
| 10,000 次随机行跳转 | **7.02 ms**（`0.70 µs/行`） |
| 零拷贝流式全文检索（32 MiB 全扫 / 10k 上限） | **27.60 ms**（`1,159.3 MiB/s`）/ **0.97 ms** |
| 4 MiB 单行压缩 JSON 视口切片 | **0.91 µs/帧** |
| 50 个文件多标签打开（惰性 vs 全量） | **0.31 ms** vs `16.11 ms`（**快 51.3 倍**） |

---

## 快速开始

需要 Windows 环境与 Rust `1.95+`（Edition 2024）：

```powershell
# 启动原生桌面客户端
cargo run -p textcraft

# 运行无头命令行工具与 MCP 服务
cargo run -p textcraft-cli -- --help

# 运行全套质量门禁（安全审计 + 格式检查 + Clippy 零警告 + 全工作区测试）
cargo xtask ci

# 运行 Release 大文件性能基准与双语无头界面截图质检
cargo xtask bench
cargo xtask screenshot
```

---

## 面向 Agent 与自动化（CLI 与 MCP）

TextCraft 将纯 Rust 无头引擎与界面完全解耦，脚本与 AI Agent 通过同一套引擎完成编辑、检索、格式转换、差异对比与 PDF 导出：

```powershell
# 文件统计、检索、并行多文件 grep、统一 diff、编码与换行符转换
textcraft-cli stats notes.txt
textcraft-cli find "ERROR" app.log
textcraft-cli grep "TODO" ./src
textcraft-cli diff old.rs new.rs
textcraft-cli convert legacy.txt utf-8 lf clean.txt

# 纯 Rust 文本变换与原生 PDF 导出
textcraft-cli transform json-pretty data.json formatted.json
textcraft-cli transform xml-pretty config.xml
textcraft-cli transform base64-encode secret.txt
textcraft-cli export-pdf main.rs main.pdf

# Windows 资源管理器 HKCU 右键菜单（无需管理员权限）
textcraft-cli register-shell
textcraft-cli shell-status
textcraft-cli unregister-shell

# 路径沙箱化的 stdio MCP 服务器（14 个工具）
textcraft-cli mcp --automation-read-root ./docs --automation-write-root ./out
```

---

## 项目架构

- `crates/buffer` — Rope 文本缓冲、换行符模型、撤销树、代码折叠与多光标编辑原语
- `crates/encoding` — 编码自动探测、17 种编码互转、二进制嗅探与原子安全写盘
- `crates/search` — 线性时间正则/字面/流式检索、并行目录检索与并排 Diff 引擎
- `crates/syntax` — 纯 Rust 语法高亮（`syntect` + `.log` 严重级别词法器），严格映射 `craft-theme` 语义令牌
- `crates/engine` — 无头多标签文档引擎、命令分发、语义宏、格式化工具、`craft-pdf` 导出与会话恢复
- `crates/mcp` — 路径受限 JSON-RPC 2.0 MCP 服务（`craft-mcp-server`）
- `crates/ui-egui` — 原生 `craft-ui` 工作台、自适应 DPI/Hz 渲染管线、居中搜索浮窗、统一通知中心、`craft-update` 更新与无头截图质检（`capture_ui`）
- `apps/textcraft` — Windows 原生桌面 GUI 应用
- `apps/textcraft-cli` — 无头命令行与 MCP 服务器可执行文件
- `xtask` — 格式化、Clippy、审计、测试、截图、性能基准、SVG→ICO 图标生成与版本号管理自动化

---

## 下载安装

预编译的 **Windows (x64)** 安装包与便携版均发布于 **[GitHub Releases](https://github.com/tzhaos/textcraft/releases)**，附带 `SHA256SUMS.txt` 校验并支持内置非阻塞自动更新：

- **Windows x64 安装版**：`textcraft-<version>-windows-x64.msi`
- **Windows x64 绿色便携版**：`textcraft-<version>-windows-x64-portable.zip`
- **完整性校验**：`SHA256SUMS.txt`

---

## 开源协议

采用 **`MIT OR Apache-2.0`** 双协议开源，详见 [LICENSE-MIT](LICENSE-MIT)、[LICENSE-APACHE](LICENSE-APACHE)、[CHANGELOG.md](CHANGELOG.md)、[ROADMAP.md](ROADMAP.md) 与 [ATTRIBUTION.md](ATTRIBUTION.md)。
