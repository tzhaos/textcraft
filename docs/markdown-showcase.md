---
title: TextCraft Markdown 全语法视觉评测文档
author: TextCraft Design Lab
version: 1.5.1
tags: Markdown, GFM, HTML, Math, Typography
---

<!-- 本注释用于测试 HTML Comment 在预览中被干净隐藏，但在源码与 Live WYSIWYG 行号映射中保持精确对齐 -->

<div align="center">
<img src="images/icon.png" alt="TextCraft Logo" width="84" height="84" />
<h1>TextCraft Markdown 全语法视觉评测</h1>
<p>用于在 <strong>GitHub</strong> · <strong>Antigravity</strong> · <strong>Minimal Prose</strong> 风格与深浅主题下全面检查排版、对比度与组件一致性。</p>
</div>

[![Rust Pure](https://img.shields.io/badge/Rust-Pure_Native-2B458F)](https://www.rust-lang.org) [![Markdown GFM](https://img.shields.io/badge/Markdown-GFM_%2B_HTML-0F766E)](https://github.github.com/gfm/) [![License MIT/Apache-2.0](https://img.shields.io/badge/License-MIT_%2F_Apache--2.0-2D7A56)](https://opensource.org/licenses/MIT)

---

## 1. 标题层级与大纲结构 (H1 – H6)

# 一级标题 H1 — Typography & Hierarchy
## 二级标题 H2 — 带 `行内代码` 与 **加粗强调**
### 三级标题 H3 — 中英文混排 Spacing Check 2026
#### 四级标题 H4 — Subtle Section Lead
##### 五级标题 H5 — Compact Sub-heading
###### 六级标题 H6 — Metadata & Footnote Heading

---

## 2. 行内样式、HTML 标签与实体组合

普通段落支持 **粗体文本**、*斜体文本*、***粗斜体组合***、~~删除线内容~~、以及 `` `const CACHE_SIZE: usize = 64;` `` 等行内代码片段。在高频中文与英文技术文档混排时，字重、基线与行距应当保持舒适的阅读节奏。

常用交互与 HTML 行内增强：
按下 <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>V</kbd> 切换分屏预览，或按下 <kbd>Ctrl</kbd> + <kbd>P</kbd> 打开极速文件切换。支持 <u>下划线强调</u>、<mark>语义高亮标记</mark>、化学式 H<sub>2</sub>O 与指数公式 2<sup>10</sup> = 1024。<br/>这是通过 `<br/>` 强制换行的第二行，后接 HTML5 实体测试：破折号 &mdash;、短横 &ndash;、版权 &copy;、箭头 &larr; / &rarr;、乘号 1920 &times; 1080、勾选 &#x2713;、以及转义符号 &amp; &lt;div&gt; &quot;quoted&quot;。

链接测试：访问 [TextCraft 仓库](https://github.com/tzhaos/textcraft)、查看本地文档 [README.zh-CN.md](../README.zh-CN.md)，以及含**加粗**和`代码`的复合链接 [**文档指南** `docs`](../README.md)。

---

## 3. 五类语义提示框 (GitHub / Antigravity Alerts)

> [!NOTE]
> **信息提示**：TextCraft 默认采用 `Antigravity` 渲染风格，可在 `视图 → Markdown 风格` 中一键切换至 `GitHub` 或 `Minimal Prose`。

> [!TIP]
> **效率技巧**：在 Live WYSIWYG 模式下，按 <kbd>Ctrl</kbd> + <kbd>Enter</kbd> 可快速跳出当前代码块、数学公式或表格并创建新段落。

> [!IMPORTANT]
> **架构说明**：所有 Markdown 代码块高亮与段落排版均由 `MarkdownRenderCache` 缓存为 `Arc<Galley>`，并结合视口裁剪实现 O(可见块) 滚动。

> [!WARNING]
> **注意事项**：当文档超过 `384 KiB` 时，预览解析会自动截断保护以维持 120Hz/240Hz 交互流畅度，请使用源码模式处理超大日志文件。

> [!CAUTION]
> **破坏性操作警告**：清理或覆盖未保存草稿前，请确认会话自动备份状态，详见 [存储规范](../README.md)。

---

## 4. 引用块 (Markdown & HTML Blockquote)

> 好的排版应当像透明的水晶酒杯，让读者专注于文字本身，而非装饰的噪音。
> 第二行引用包含 `行内代码`、**重点词**、*斜体* 以及 [参考链接](https://commonmark.org)。

<blockquote>
<p>这是一段由 HTML <code>&lt;blockquote&gt;</code> 包裹的引用内容，用于验证 HTML 块与 Markdown 引用在各主题下的视觉一致性。</p>
</blockquote>

---

## 5. 列表与交互式任务清单

### 无序与多层嵌套列表

- 核心编辑引擎（`ropey` 零拷贝大文件缓冲）
  - 原子化多光标与列块编辑
  - 异步持久化与 `.bak` 损坏自动恢复
    - 崩溃安全原子写入（`craft-atomic`）
    - 会话草稿按需懒加载
- MarkCraft 实时排版引擎
  - CommonMark + GFM + Math + Alerts（`pulldown-cmark`）
  - 异步多格式本地图片解码（PNG / JPEG / WebP / GIF / SVG）

### 有序列表

1. 打开任意 `.md` 文件并切换至 **Split** 或 **Live** 模式。
2. 拖动中轴分割线调整源码/预览宽度，双击分割线重置为 `50 / 50`。
3. 在设置中切换不同主题（Light / Dark / High Contrast）并截图对比。

### GFM 交互式任务清单（点击复选框可直接回写源码）

- [x] **Phase 0**：清零 Cargo manifest 与 `clippy -D warnings` 警告
- [x] **Phase 1**：消除每帧 `SettingsSnapshot` / `MenuBar` 分配与主线程 PNG 阻塞
- [x] **Phase 2**：接入 `pulldown-cmark`、`html-escape`、`image`、`nucleo-matcher` 与 `MarkdownRenderCache`
- [ ] 在 GitHub / Antigravity / Minimal Prose 三种风格下完成深浅主题视觉巡检
- [ ] 根据截图微调边框对比度、间距与字号比例

### HTML 原生列表 (`<ul>` / `<ol>`)

<ul>
  <li>HTML 无序项 A：支持 <strong>加粗</strong> 与 <code>code</code></li>
  <li>HTML 无序项 B：支持 <kbd>Alt</kbd> + <kbd>Up</kbd> 快捷键标签</li>
</ul>

<ol>
  <li>HTML 有序项 1：验证编号对齐</li>
  <li>HTML 有序项 2：验证行间距与缩进</li>
</ol>

---

## 6. 表格对比 (GFM 对齐表格 + HTML Table)

### GFM 管道表格（左对齐 / 居中 / 右对齐）

| 功能模块 | 渲染风格支持 | 快捷键 | 目标帧耗时 |
| :--- | :---: | :---: | ---: |
| **Syntax Highlight** (`syntect`) | GitHub / AGY / Prose | `Ctrl+Shift+V` | `< 0.2 ms` |
| **Fuzzy Matcher** (`nucleo`) | Command Palette & Switcher | <kbd>Ctrl</kbd>+<kbd>P</kbd> | `< 0.1 ms` |
| **Async Image Decode** | PNG / JPG / WebP / GIF / SVG | — | `0.0 ms` (UI) |
| ~~Legacy Hand-Rolled Parser~~ | 已由 `pulldown-cmark` 替代 | — | `N/A` |

### HTML 表格 (`<table>`)

<table>
  <tr>
    <th>按键组合</th>
    <th>适用场景</th>
    <th>视觉效果说明</th>
  </tr>
  <tr>
    <td><kbd>Ctrl</kbd> + <kbd>Wheel</kbd></td>
    <td><u>全局字体缩放</u></td>
    <td>以 <mark>0.5 pt</mark> 步进平滑缩放（10–48 pt）</td>
  </tr>
  <tr>
    <td><kbd>Ctrl</kbd> + <kbd>Middle Click</kbd></td>
    <td><u>一键重置缩放</u></td>
    <td>瞬间恢复默认 <code>14.0 pt</code> (100%)</td>
  </tr>
</table>

---

## 7. 多语言语法高亮代码块

### Rust（带 Copy 按钮与 `MarkdownRenderCache` 缓存）

```rust
use std::sync::Arc;

/// Unified derived cache entry keyed by document revision and visual signature.
#[derive(Clone, Debug)]
pub struct CachedBlock {
    pub block_idx: usize,
    pub height_pt: f32,
    pub label: Arc<str>,
}

pub fn should_cull(y0: f32, known_h: f32, vis_top: f32, vis_bot: f32) -> bool {
    known_h > 0.0 && (y0 + known_h < vis_top || y0 > vis_bot)
}
```

### TOML 配置片段

```toml
[workspace.dependencies]
pulldown-cmark = { version = "0.13", default-features = false }
html-escape = "0.2"
image = { version = "0.25", default-features = false, features = ["png", "jpeg", "webp", "gif"] }
nucleo-matcher = "0.3"
```

### JSON 与 Shell 命令

```json
{
  "markdown_style": "GitHub",
  "md_split_ratio_permille": 500,
  "dock": {
    "left": ["Explorer", "Search"],
    "right": ["Outline", "Bookmarks"]
  }
}
```

```bash
cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings
```

### 波浪线围栏 (`~~~`) 无语言纯文本

~~~
Left Rail (36px) | Docked Panel | Source Editor <-> Markdown Preview | Right Rail (36px)
~~~

---

## 8. 数学公式（行内 & 块级）

行内数学表达式：设权重 $\alpha \in (0, 1)$ 且误差 $\epsilon \le 10^{-6}$，则平滑阻尼迭代满足 $\Delta x_k \to 0$ 且 $\sigma \approx \sqrt{\pi / 2}$。

块级公式展示：

$$
\sum_{i=1}^{n} \alpha_i x_i \le \infty, \qquad \int_{0}^{\infty} e^{-\lambda t} \cdot dt = \frac{1}{\lambda}, \qquad \forall \epsilon > 0 \Rightarrow \exists N
$$

---

## 9. 交互式折叠面板 (`<details>` / `<summary>`)

<details>
<summary>点击展开：查看默认折叠的排查清单（内嵌列表与代码）</summary>

在每个主题下截图时，建议重点检查以下细节：

- 折叠卡片的圆角、边框与背景对比度（暗色 / 亮色 / 高对比度）
- 内部嵌套段落 **加粗** 与 `行内代码` 颜色是否自然
- 展开后卡片高度更新是否顺滑无抖动

```python
def verify_contrast(ratio: float) -> str:
    return "PASS (AA)" if ratio >= 4.5 else "NEEDS TUNING"
```

</details>

<details open>
<summary>默认展开卡片：Visual Studio 四边停靠与浮动窗口说明</summary>

拖拽任意侧边栏图标或面板标题标签，可自由停靠至 **左 / 右 / 顶 / 底** 四边、**同侧拖拽排序**、点击图钉切换 **自动隐藏飞出（Auto-Hide）**，或拖至中央脱离为 **可调大小的浮动窗口**。

</details>

---

## 10. 图片渲染与对齐容器

### Markdown 标准独立图片

![TextCraft 主界面（自适应内容宽度缩放）](images/zh/hero.png)

### HTML 指定宽度图片与链接图片

<div align="center">
<img src="images/zh/tour-markdown-live.png" alt="MarkCraft Live WYSIWYG 实时排版视图" width="520" />
<p><em>图：通过 <code>&lt;div align="center"&gt;</code> 与 <code>width="520"</code> 控制的居中高清截图</em></p>
</div>

<a href="https://github.com/tzhaos/textcraft"><img src="images/icon.png" alt="点击跳转 TextCraft 仓库" width="64" height="64" /></a>

<center>
这是 <code>&lt;center&gt;</code> 标签包裹的居中说明文字，上方图标支持点击打开链接。
</center>

<p align="right"><em>右对齐署名（&lt;p align="right"&gt;）&mdash; TextCraft Typography Suite</em></p>

---

## 11. 分隔线与多空行编辑测试

下方依次为 `***` 与 `<hr/>` 分隔线，之后保留连续空行以便在 **Live WYSIWYG** 模式下测试可见/可点击空行插入：

***

<hr/>

第一段测试文本（下方保留 2 个额外空行）：



第二段测试文本 — 评测文档到此结束。
