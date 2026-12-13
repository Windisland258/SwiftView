<p align="center"><img src="assets/icon.png" width="96" alt="SwiftView"></p>

<h1 align="center">SwiftView</h1>

<p align="center"><b>极速、无边框的 Windows 看图与视频浏览器</b><br>
单个 exe，免安装；大图秒开，缩略图、视频、对比、精选一站完成。</p>

<p align="center"><b>简体中文</b> · <a href="README.ja.md">日本語</a> · <a href="README.en.md">English</a></p>

![浏览](docs/screenshots/browser.png)

| 对比模式 | 看图 + 信息抽屉 | 4 套主题 |
|---|---|---|
| ![对比](docs/screenshots/compare.png) | ![看图](docs/screenshots/viewer.png) | ![主题](docs/screenshots/themes.png) |

## 特点
- **快**：Rust + wgpu（DX12）。后台解码 + 前后预读、超大图分块渲染（30000 px / 100 MB+ 也不卡），机械硬盘上的大图先出内嵌预览。
- **看图**：按住左键 1:1 放大、滚轮缩放、ICC 色彩管理、动图、HEIC / AVIF（系统解码器）、EXIF 信息抽屉。
- **浏览**：文件夹树、收藏、虚拟化缩略图网格（万张不卡，redb 缓存）、排序记忆、搜索。
- **整理**：1~9 一键归类（移动 / 复制）、删除到回收站、全部可 Ctrl+Z 撤销；多选批量操作。
- **精选与对比**：P 标记精选，过滤栏只看精选；2~4 张并排对比，缩放 / 平移 / 1:1 全同步。
- **视频**：Media Foundation 显卡硬解，PotPlayer 式按键，逐帧、长按 3 倍速、截图（带时间轴）、打点导出 Premiere CSV、ffmpeg 无损快剪、缩略图悬停扫帧。
- **互通**：缩略图直接拖进 Premiere / PS / 微信；多选 Ctrl+C 复制文件。
- **外观**：普通 / 暗黑护眼 / 专业剪辑 / 自定义（可用图片作背景）4 套主题，颜色都能改；全部快捷键可自定义。
- **历史记录**：主页显示最近打开的文件夹和文件，视频从上次看到的位置继续播放。默认开启，可在 设置 → 常规 关闭（关闭即清空，不再记录）。
- **三种语言**：界面支持 中文 / 日本語 / English，设置 → 常规 → 界面语言 里随时切换；第一次启动跟随 Windows 显示语言。

## 下载与使用
1. 到 [Releases](../../releases) 下载 `SwiftView-v1.0.0-win64.zip`，解压后直接运行其中的 exe（Windows 10 / 11 x64）。
2. 想双击图片就用它打开：设置 → 常规 → 系统 →「登记到“打开方式”和默认应用」，然后在弹出的系统设置里把 SwiftView 设为默认。
3. 导出视频片段需要 [ffmpeg](https://ffmpeg.org/download.html)：放在 exe 旁边、PATH 里，或任意盘的 `FFmpeg` 文件夹都能自动找到。

## 使用说明

### 三个界面
- **浏览**（无参数启动 / 打开文件夹 / 看图时按 Enter 或 Esc / 适应窗口时双击图片）：左侧快速访问、收藏、文件夹树；顶部路径、搜索、排序、缩略图大小；中间缩略图网格。
- **看图**：双击缩略图或选中后按 Enter。
- **对比**：浏览页多选 2~4 张图后按 C。

#### 浏览模式按键
| 操作 | 按键 |
|---|---|
| 移动选择 | 方向键 / PgUp PgDn / Home End |
| 打开 | Enter / 双击 |
| 上一级 / 后退 | Backspace / Alt+← |
| 搜索 | Ctrl+F（Esc 清空） |
| 缩略图大小 | Ctrl+滚轮 / 顶栏滑块 |
| 删除、归类、重命名、复制图片、撤销 | 同看图模式（多选时对整组生效，Ctrl+Z 整组撤销） |
| 多选 | Ctrl+单击 / Shift+单击 / Shift+方向键 / Ctrl+A，Esc 取消 |
| 精选 / 取消精选 | P（看图、对比里也能用） |
| 对比所选 2~4 张 | C |
| 复制文件（多选时） | Ctrl+C，可在资源管理器、微信里粘贴 |
| 拖到其他软件 | 按住缩略图拖出去（Premiere、PS、浏览器上传框、聊天软件） |
| 过滤 | 顶部：全部 / 图片 / 视频 / 精选；看图翻页也跟着过滤 |

#### 对比模式
所有格子同步：同一个像素倍率、同一个相对中心点，分辨率不同的图也对准同一处。
滚轮缩放、拖动平移、按住看 1:1、0 / R 复位；1~4 或 ←→ 选格子；P 精选；Delete / X 删除到回收站；Backspace 只移出对比；Enter 单独看（Esc 回到对比）；Esc / C 退出。

#### 看图模式按键
| 操作 | 按键 / 鼠标 |
|---|---|
| 上一张 / 下一张 | ← → / A D / PgUp PgDn（长按可连切） |
| 第一张 / 最后一张 | Home / End |
| 长按放大到 1:1 | 在图上按住左键，拖动看细节，松开弹回 |
| 缩放 | 滚轮（以指针为中心）/ = - |
| 适应窗口 | 0 / R / 双击（已放大时） |
| 1:1 | Alt+1 |
| 平移 | 放大后左键拖动 |
| 移动窗口 | 拖空白处 / Alt+左键拖 |
| 缩放窗口 | 拖窗口边缘 |
| 回到浏览 | Enter / Esc / 适应窗口状态下双击 |
| 旋转 90°（只改显示，不改文件，换图后复原） | Ctrl+R 顺时针 / Ctrl+L 逆时针 |
| 快捷键一览（只列当前界面能用的键） | F1 |
| 右键菜单 | 复制图片、复制路径、在资源管理器中显示、重命名、移动/复制到、删除 |
| 复制图片 | Ctrl+C |
| 重命名 | F2（可 Ctrl+Z 撤销） |
| 设置 | Ctrl+, |
| 全屏（鼠标静止 2 秒后光标与 HUD 自动隐去） | F / F11 |
| HUD 开关 / 调试信息 | Tab / F12 |
| Metadata 抽屉 | I（最大化/全屏时鼠标移到最右边缘也会呼出） |
| 删除到回收站（无确认） | Delete / X |
| 移动到归类目录 1~9 | 1~9（未设置时会弹出选目录） |
| 复制到归类目录 | Shift+1~9 |
| 重新设置归类目录 | Ctrl+1~9 |
| 撤销删除 / 移动 / 复制 / 重命名 | Ctrl+Z |
| 色彩管理开关 | Ctrl+Shift+C |
| 滚轮切图（滚轮模式设为切图时缩放用 Ctrl+滚轮） | 配置项 wheel_zoom |
| 退出 | 浏览页 / 主页按两次 Esc（第一次会提示，防止误关）；设置里可改成看图时 Esc 直接退出 |

外观：设置 → 外观 有 4 套主题（普通 / 暗黑护眼 / 专业剪辑 / 自定义），每套的强调色、背景、面板、看图背景、文字颜色都能改；自定义主题可以选一张图片作浏览页背景，并调遮罩浓度。

所有快捷键都能在 设置 → 快捷键 里改（单击录新键，右键删除，冲突标红），改动写在配置文件 `[keys]` 里。

#### 视频（mp4 / mov / mkv / webm / avi / wmv / m4v / mts / m2ts / 3gp）
用 Windows 自带的 Media Foundation 显卡硬解播放，有声音；能播哪些编码取决于系统解码器（HEVC/AV1 需在微软商店装对应扩展）。操作参照 PotPlayer：

| 操作 | 按键 / 鼠标 |
|---|---|
| 播放 / 暂停 | 空格 / 单击画面 / 控制条按钮 |
| 快退 / 快进 5 秒 | ← →（Ctrl 30 秒，Shift 1 秒） |
| 音量 ±5% | ↑ ↓ / 滚轮 |
| 静音 | M |
| 加速 / 减速 / 原速 | C / X / Z |
| 逐帧前进 / 后退 | F 或 . / , |
| 按住 → 临时 3 倍速（短按 = 前进 5 秒） | → |
| 倍速档位 0.5 / 1 / 1.5 / 2 / 3× | Shift+. / Shift+, |
| 缩放 / 1:1 原始分辨率 / 适应窗口 | Ctrl+滚轮 或 = - / Alt+1 / 0 |
| 入点 / 出点 / 清除 | Shift+I / Shift+O / Ctrl+Shift+X |
| 导出片段（ffmpeg 无损，存到 _clips） | Ctrl+Shift+E |
| 循环播放 | L |
| 全屏 | 双击画面 / F11 |
| 上一个 / 下一个文件 | PgUp PgDn |
| 复制当前画面 | Ctrl+C |
| 截图（带时间轴叠加层） | S |
| 纯净截图 | Shift+S / Ctrl+E |
| 打点 / 删除附近的点 | B / Shift+B |
| 上一个 / 下一个标记 | [ / ] |
| 导出标记 CSV（Premiere 列格式，存在视频旁边） | Ctrl+Shift+B |
| 预览某个时间点 | 鼠标悬停在进度条上；浏览页悬停在视频缩略图上左右移动 |
| 视频编码、帧率、码率、HDR、音频参数 | I（Metadata 抽屉） |
| 播完后、截图位置与格式、清空标记 | 设置 → 视频 |
| 回到浏览 | Enter / Esc |

## 已知限制
- 只支持 Windows 10 / 11（x64）。
- 视频能播哪些编码取决于系统解码器；HEVC / AV1 需要在微软商店安装对应扩展。
- 无损快剪（`-c copy`）只能从关键帧切，实际起点可能比入点早 1~2 秒。
- 对比模式的按键目前是固定的，还不能在设置里修改。

## 构建
```
cargo build --release            # Windows 本机（MSVC 或 GNU 工具链）
# Linux 交叉编译：rustup target add x86_64-pc-windows-gnu && apt install gcc-mingw-w64-x86-64
cargo build --release --target x86_64-pc-windows-gnu
```
架构说明见 [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)。

性能基准：
```
SWIFTVIEW_BENCH_FILE="a.jpg;b.png" SWIFTVIEW_BENCH_DIR=D:\pics cargo test --release bench -- --ignored --nocapture
```

## 配置与数据
- 设置面板（Ctrl+, 或顶栏齿轮）能改所有选项；也可直接编辑 `%APPDATA%\SwiftView\config.toml`。exe 旁边放一个 `SwiftView.toml` 即为便携模式。
- 缩略图缓存：`%LOCALAPPDATA%\SwiftView\thumbs.redb`（位置和上限可改，可一键清空）。
- 历史记录：配置目录下 `history.json`（关闭历史记录时自动删除）。
- 视频标记、精选：配置目录下 `marks.json`；文件夹排序记忆：`folder-sort.json`。都可以在设置 → 缓存里清空。
- 运行日志：exe 旁边的 `SwiftView.log`（不可写时在 `%TEMP%`，每次启动覆盖），出问题时把它发给开发者即可。

## 许可
[MIT](LICENSE)
