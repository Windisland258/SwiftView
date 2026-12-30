# SwiftView 架构设计

## 1. 目录结构

```
swiftview/
├─ Cargo.toml                  单 crate，release: LTO + strip，产物为单个绿色 exe
├─ assets/                     图标与 Windows 资源（build.rs 嵌入 exe）
├─ docs/                       架构说明、截图
└─ src/
   ├─ main.rs           入口：解析参数 → 立即投递首图解码 → 并行建窗口
   ├─ app.rs            事件循环与状态机：浏览 / 看图 / 对比三个界面、输入、渲染调度、文件操作
   ├─ probe.rs          只读文件头拿图片尺寸
   ├─ winpos.rs         窗口大小与位置：贴合图片、保证在屏幕内
   ├─ view.rs           视图数学：适应窗口、锚点缩放、平移约束、长按 1:1 映射
   ├─ browser/          内置资源管理器：目录树、收藏、虚拟化缩略图网格、多选、过滤栏、矢量图标
   ├─ compare.rs        对比模式：2~4 格布局、同步缩放 / 平移 / 长按 1:1
   ├─ thumbs.rs         缩略图流水线（可见区域 → 预取 → 整个文件夹后台预热进磁盘缓存；WIC 缩放解码 → JPEG → redb）
   ├─ store.rs          redb 缩略图库（后台打开，读写不互斥）、文件夹排序记忆
   ├─ scan/             目录枚举（FindFirstFileExW）与自然排序
   ├─ decode/           解码：zune-jpeg / png / image / WIC 兜底 / 动图 / 内嵌预览 / EXIF 转正 / 降采样
   ├─ loader/           解码线程池 + Generation 取消 + 字节预算 LRU
   ├─ color.rs          ICC 色彩管理（qcms，显示器 ICC 跟随窗口所在屏幕）
   ├─ gpu/              wgpu：设备 / 交换链、分块纹理 + GPU Mipmap + 显存 LRU
   ├─ video.rs          Media Foundation 播放（帧服务器模式，D3D11 读回）、进度条预览读取器
   ├─ videobar.rs       视频控制条、标记点、入出点、倍速角标
   ├─ shot.rs           视频截图（ab_glyph 画时间轴叠加层）、标记 CSV 导出
   ├─ clip.rs           查找 ffmpeg、无损快剪
   ├─ marks.rs          视频标记与精选（marks.json，后台写盘）
   ├─ history.rs        历史记录：最近文件夹/文件、视频续播位置（history.json，可关闭）
   ├─ meta/             EXIF、ICC 名称、AI 生成参数、视频 / 音频流参数
   ├─ drawer.rs         Metadata 抽屉
   ├─ hud.rs            角落 HUD、Toast、加载条、错误卡片
   ├─ menu.rs           右键菜单（单个 / 多选）与重命名对话框
   ├─ ops.rs            回收站 / 移动 / 复制（后台线程）与统一撤销栈（支持整组撤销）
   ├─ keymap.rs         快捷键表（可自定义，存 config [keys]）
   ├─ help.rs           F1 快捷键一览（只列当前界面可用的键）
   ├─ i18n.rs           界面语言：源码写中文，tr() / tf!() 查 i18n/strings.tsv（中 / 日 / 英），实时切换
   ├─ drive.rs          识别机械硬盘 / 网络盘（IOCTL 查寻道惩罚），慢盘上缩略图先走系统缓存、降低并发读
   ├─ settings.rs       设置面板
   ├─ theme.rs          4 套主题、调色板派生、自定义颜色与背景图
   ├─ shell.rs          OLE 拖出到其他软件、复制文件到剪贴板
   ├─ assoc.rs          登记到“打开方式”和默认应用（HKCU）
   ├─ config.rs         TOML 配置（支持便携模式）
   ├─ crash.rs          日志与崩溃弹窗
   ├─ fonts.rs          运行时加载系统中日文字体（日文界面优先游ゴシック，再用微软雅黑兜底），不打包进 exe
   └─ util.rs           唤醒器、格式化
```

## 2. 关键 Crate

| 用途 | Crate | 说明 |
|---|---|---|
| 窗口 | winit 0.30（经 egui-winit 重导出） | 无边框、自绘边缘缩放 |
| GPU | wgpu 30（经 egui-wgpu 重导出） | Windows 先试 DX12，失败回退 Vulkan/GL |
| UI | egui 0.38 + egui-wgpu | 浏览页、抽屉、设置、HUD、对比叠加层 |
| JPEG | zune-jpeg 0.5 | 纯 Rust SIMD，最大 65535px |
| PNG | png 0.18 | fdeflate 后端，16bit / 调色板统一转 8bit |
| 其他格式 | image 0.25（gif/webp/bmp/tiff/ico）+ WIC 兜底（HEIC/AVIF 等） | |
| 并发 | parking_lot、crossbeam-channel、rayon | |
| Win32 | windows 0.61 | FindFirstFileExW、WIC、ICM、Shell、Media Foundation、OLE、注册表 |
| 其他 | qcms、redb、toml/serde、trash、ab_glyph、rfd、arboard | |

全部为纯 Rust，或只依赖 Windows 系统 DLL，**不需要 NASM / vcpkg / LLVM**。

## 3. 线程与内存模型

```
                ┌──────────────── 主线程（UI） ────────────────┐
 argv ──► main ─┤ winit 事件 → app 状态机 → wgpu 提交 → present │
                └──▲────────────▲──────────────────┬──────────┘
                   │ Wake（合并） │ Wake             │ focus(cur, neighbors) / gen+1
   ┌───────────────┴──┐  ┌───────┴──────────┐  ┌────▼──────────────────────────┐
   │ dir-scan 线程     │  │ font-load 线程    │  │ 解码线程池（2~4 个 worker）     │
   │ FindFirstFileExW │  │ 读微软雅黑        │  │ 优先队列：cur=0, +1,-1,+2,+3,-2,+4│
   │ + 排序 → channel │  └──────────────────┘  │ 出队前丢弃 gen≠当前 的任务       │
   └──────────────────┘                        │ zune-jpeg/png → EXIF 转正       │
                                               │ → (>4096) rayon 生成预览层      │
                                               └────┬──────────────────────────┘
                                                    ▼
                         ┌──────── CPU LRU 缓存（字节预算，默认 4 GB）────────┐
                         │ Arc<DecodedImage{full RGBA8, preview?}>           │
                         │ 只淘汰预加载窗口以外、最久未用的条目                 │
                         └───────────────────┬───────────────────────────────┘
                                             ▼ 主线程上传
                         ┌──────── GPU（每次只保留当前图）────────────────────┐
                         │ ≤4096：整图纹理 + GPU Mipmap 链                    │
                         │ >4096：预览层(≤4096)+Mip 常驻；放大超过预览精度时    │
                         │        按需上传可见的 2048² 原图分块（每帧≤2块，     │
                         │        从视口中心向外），显存分块 LRU 上限 40 块     │
                         └────────────────────────────────────────────────────┘
```

* **冷启动**：GPU 设备和渲染管线在后台线程准备（`gpu::spawn_early`），和读图、建窗口同时进行；首图在建窗口前就投递给解码线程。界面线程不碰图片所在的盘（机械硬盘休眠时一次属性查询要等好几秒）。
* **窗口大小**（`winpos.rs`）：双击图片时由 `probe.rs` 只读文件头拿尺寸，按图片比例开窗口（不超过工作区 88%，居中于鼠标所在屏幕）；等不到就先开默认大小，知道尺寸后贴合一次。这种窗口不写进 `config.window`，回到浏览页时换回浏览的大小。恢复旧位置时一律推回工作区内。
* **先出预览**：≥4 MB 的当前图读盘时，先用系统缩略图缓存 / 文件内嵌的 MPF 大预览顶上。
* **慢盘**：当前图读完才枚举文件夹；预加载一次只读一个文件，并给当前图让路。
* **取消**：每次切图 generation+1 并清空队列；翻走的图读到一半就停（每 1 MB 检查一次）；已经在解码的，完成后若不在预加载窗口内就丢弃。
* **画质**：缩小走面积平均预览层 + 三线性 Mipmap；≥200% 用最近邻，1:1 时原点对齐到整像素，保证像素级锐利。

## 界面语言（i18n）

- 代码里的界面文字一律写中文，显示前经过 `crate::i18n::tr("…")`；带参数的用 `crate::tf!("已选 {0} 项", n)`，占位符带编号，译文可以调整顺序，也支持 `{0:.1}` 这样的格式。
- 译文表 `src/i18n/strings.tsv`：每行 `中文<TAB>日本語<TAB>English`，换行写 `\n`。编译时 `include_str!` 进 exe，首次查询时建表。查不到的条目原样显示中文，不会出错。
- 同一个中文词在不同位置意思不同时写成 `词§场景`（如 `精选§动作`），中文界面只显示 `§` 前面的部分。
- 语言存配置 `lang`（zh / ja / en，空 = 跟随 Windows 显示语言）；设置里切换后立即生效，字体在后台重新加载。
- 日志、崩溃信息、注释保持中文，不进译文表。新增界面文字后跑 `cargo test`：`i18n` 的测试会检查每条译文的占位符个数一致。
