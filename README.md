# hview

hview 是一款用 Rust 和 GTK4 编写的 Linux 本地图片、动图与视频查看器。支持混合翻阅、A/B 对比、视频原帧复制和 ComfyUI 生成参数查看。可独立使用，也可只读复用 [hfile](https://github.com/Huanfiy/hfile) 的缩略图。默认复用窗口，退出后不驻留，不建立媒体索引或浏览历史。

## 使用

```bash
hview                      # 拖入文件，或 Ctrl+O
hview ~/Pictures           # 当前目录，不递归
hview a.jpg                # 立即打开目标，后台扫描同目录媒体
hview a.jpg b.mp4          # 按传入顺序，只浏览这些文件
hview --new-window a.jpg   # 独立窗口 / 进程
```

安装脚本只注册「打开方式」，不会修改系统默认关联。浏览目录时按文件名自然排序，跳过隐藏文件、符号链接和子目录；多选时按传入顺序，不继承文件管理器的排序和过滤。当前文件被重写时自动刷新，不实时增删整个目录列表。

## 操作

按 `F1` 或 `?`（`Shift+/`），也可在右键或右上角 `…` 菜单选择「快捷键帮助」。窄窗口自动切为单列，可滚动。按 `Esc`、再次按帮助键或点击浮层外部关闭帮助。

| 操作 | 用途 |
| --- | --- |
| 移到窗口顶部或底部中央 | 分别显示顶部卡片或工具栏，移开即隐藏；打开胶卷时工具栏位于胶卷上方 |
| 靠近左右边缘 | 显示上一项、下一项导航 |
| 右键、右上角 `…` | 调整不透明度（25%–100%）；默认仅背景和浮层，勾选「画面同步透明」则包含图片、视频 |
| 滚轮、左键拖动、中键 | 指针定点缩放、平移、适应窗口 |
| `←` `→`、PgUp/PgDn、鼠标侧键 | 混合翻阅图片、动图和视频，首尾循环 |
| `Tab` | 打开 / 隐藏胶卷，滚轮翻页或点选 |
| `0` `1` `-` `+` | 适屏（不放大小图）、实际像素、缩小、放大 |
| `L` | 跨文件保持缩放和偏移；边缘按画布裁切 |
| `R` `H` `B` | 旋转、水平翻转、切换透明背景；不写回源图 |
| `I` `T` | 文件信息和 ComfyUI 参数、切换深浅主题 |
| `A` | 固定当前静态图为 A，自动选择下一张为 B；再次按下结束对比 |
| `V` | 依次切换并排、滑杆（拖动竖线）、闪切。滚轮、拖动、旋转和翻转同步 |
| 按住 `D` | 临时只看 A，松开恢复。闪切模式松开时只看 B |
| `Space` | 图片下一张 / 视频暂停与继续 |
| 右键 → 新视频自动静音 | 默认开启；关闭后，新打开或翻到的视频按当前音量播放，不改变正在播放的视频 |
| `M`、`Shift+←/→` | 切换当前视频静音、视频前后跳 5 秒；悬停进度条可看抽帧 |
| 双击、`F`、`F11` | 切换全屏 |
| `Ctrl+O` `Ctrl+E` | 打开文件、用默认文件管理器打开所在目录 |
| `Ctrl+C` | 复制原图像素（动图取首帧）；SVG 按原始尺寸复制为 PNG，也可点击右上角「复制为 PNG」；视频按原始分辨率复制当前帧，不含界面、缩放和旋转 |
| `Ctrl+Alt+C` `Ctrl+Shift+C` | 复制文件、复制路径 |
| `Delete` | **直接移入回收站**并显示下一项；回收失败不会永久删除 |
| `Esc`、`Q`、`Ctrl+W` | Esc 依次关闭信息、退出对比、退出全屏，再关窗口；后两者直接关闭 |

对比时标题显示 A 和 B 的文件名，方向键更换 B 并跳过 A 与视频；直接打开视频会退出对比。比较中的文件操作针对 B。若只打开了一张图，可先按 `A`，再拖入另一张图。

`I` 展开时才读取 PNG / APNG 图像数据前的 `prompt` 和 `workflow` 文本块。不执行工作流，不将生成参数写入缓存。
- `A` 对比时打开 `I`，面板上方仅列差异，A 为暖色、B 为绿色。正负提示词按逗号和换行分词，保留重复次数；仅顺序或排版不同则对照全文。下方展示 B 的完整参数。
- 「复制配方」复制已解析的正负提示词、模型、采样参数、图像尺寸及有效 LoRA，不包含候选词或工作流 JSON。支持标准 `LoraLoader` 和 `LoraLoaderModelOnly`，只列采样链上接入且非零的模型 / CLIP 权重。

- 优先解析 `prompt` 执行图，由 `workflow` 的节点、连线和控件值补全缺失项；已知值（包括空负向提示词）不会被覆盖。支持常规 `SaveImage`、`KSampler` / `KSamplerAdvanced` 及上游模型和文本节点。
- 优先展示 Seed 和提示词。支持从 `SeedNode` 读取实际种子，沿 `PreviewAny`、`ComfySwitchNode` 的选中分支和 `StringFormat` 简单占位符还原动态文本，包括 Anima 逐行选词、派生种子和 `HuanAnimaCamera` v1 的 tags 输出。仅离线识别已知节点组合，不执行文件中的正则或数学表达式；无法完整还原时不展示半成品。
- 正负方向不明确时，将可能的文本去重后列为「候选提示词」（最多 12 条），不保证参与了生成。提示词可单独复制，显示截断不影响复制全文。
- 面板区分「未找到 ComfyUI 生成信息」和「已找到生成信息，暂不支持解析此工作流」。有原始记录时，展开底部「原始元数据」可分别复制嵌入的 JSON。

## 运行与开发

已在 Ubuntu 24.04 / GNOME X11 上测试。构建需要支持当前锁定依赖的 Rust 工具链（建议使用稳定版）、Cargo、`pkg-config`、GTK 4.14+ 和 X11 开发库。运行需要 GdkPixbuf 图像加载器、GTK 的 GStreamer 模块、GStreamer 解码插件以及 FFmpeg / ffprobe。实际图片格式和视频编码支持取决于安装的加载器及插件。

优先安装 `libgtk-4-dev`、`libx11-dev` 等开发包。缺 GTK 的 `.pc` 时 `build.sh` 可临时探测 Ubuntu 已安装运行库，不安装软件、不改系统源。在源码目录运行：

```bash
cargo fmt --check
./build.sh test
./build.sh             # Release，默认 target/release/hview
./install.sh           # 用户级安装，不需要 sudo
```

安装路径：`~/.local/bin/hview`、`~/.local/share/applications/hview.desktop`、`~/.local/share/icons/hicolor/scalable/apps/hview.svg`。卸载时移除上述三个文件即可。

- `~/.hview/config.toml`：退出时保存窗口尺寸、主题、透明图背景、不透明度 `opacity`、画面同步 `whole`、新视频自动静音 `auto_mute` 和 `cache_mib`。默认 256 MiB 是静态图预取缓存预算，不是进程 RSS 上限。大图 1:1 会解码完整原图，按视口上传；JPEG 适屏使用缩小解码。普通窗口四角统一为 14 px，最大化及全屏不裁圆。
- 新进程打开单张图片时，主实例在 GTK 初始化期间并行解码首图；转发给已有窗口的进程不重复解码。GTK 4.14 + X11 默认使用 GL 渲染器，可通过 `GSK_RENDERER` 显式指定其他渲染器。
- `~/.hview/cache/`：驱动缓存与 GStreamer 注册表。设置 `HVIEW_HOME` 可隔离检查；用 `--new-window` 避免复用别的进程。图片和视频封面可只读复用 `${HFILE_HOME:-~/.hfile}/cache/thumb/` 下的 320 像素基础缩略图和最大 3840 像素的分档缩略图。缓存缺失时独立工作，不向媒体目录、hfile 缓存或系统缩略图目录写入。
- `HVIEW_TRACE=1 hview --new-window FILE`：在标准错误记录打开项后的计时。`placeholder`/`cover`/`decoded`/`startup-decoded`/`cache-hit` 代表画布收到内容。`startup-decoded` 的计时从窗口开始展示该项算起，不含之前已并行执行的解码时间；`detail` 从开始精解计，`video-frame` 是后端帧更新，`video-progress` 是播放时间戳开始推进。均非屏幕显示延迟。
- 代码入口：`src/main.rs` 单实例及启动，`src/canvas.rs` 变换和大图局部显示，`src/media.rs` 解码、封面及 HTH1，`src/viewer.rs` 导航和调度，`src/viewer/` 交互与播放，`src/ui.rs`、`assets/style.css` 控件和主题，`src/metadata.rs`、`src/metadata/` 生成参数解析。

## 许可证

[MIT](LICENSE) © 2026 Huanfiy
