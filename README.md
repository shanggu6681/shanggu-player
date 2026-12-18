# 上古播放器 · Shanggu Player

一个用 **Rust** 写的极简风格 Windows 视频播放器。无边框、圆角，画面之外只留一条随时可以收起的播放列表。

界面用 winit + Direct3D 11 自己绘制，播放内核是 libmpv，所以格式支持和 mpv 一致：几乎什么都能放。

![主界面](screenshots/main.png)

## 为什么是"极简"

打开就是播放，没有库、没有扫描、没有侧边导航。鼠标停一会儿，除了画面什么都不剩；单击画面暂停，按住画面直接拖窗口。

需要列表时再叫出来：播放列表是一条侧栏，三种视图，可以放在窗口右边，也可以整窗镜像到左边。

<img src="screenshots/panel-left.png" alt="单列预览视图，播放列表在左侧">

竖屏视频按原始比例开窗，不会为了填满窗口把画面拉变形：

<img src="screenshots/vertical.png" alt="竖屏视频" width="380">

## 功能

**播放**
- libmpv 解码，硬件解码 / 软件解码可切换，支持 HDR 提示与显卡选择
- 水平 / 垂直镜像、旋转、锐化、拉伸方式
- 单集循环、列表循环、自动连播；记住上次进度
- 竖屏视频按原始比例开窗，不会硬拉成横屏；底栏收起字幕与画质音效两组，其余按钮分两档：AI、音量、播放列表、全屏永远在，循环、设置、倍速按窗口宽度依次补上
- 每次启动或双击视频，窗口都从屏幕正中打开，而且一出来就是视频的尺寸，不会先闪一下别的形状再变形
- 播放列表展开时窗口高度固定：横屏视频往横向把窗口撑开，竖屏视频不缩窗、画面在中间，关掉列表后窗口才重新贴合视频比例
- 设置里可选再次双击视频时的行为：新开一个窗口同时播放，或者复用已开的窗口换片

**播放列表**
- 三种视图：文字列表、单列预览（缩略图行）、多列预览（卡片网格）
- 排序：默认 / 文件名 / 大小 / 修改时间，各自可正序倒序；选择"按列表顺序播放"时按当前顺序排队
- 条目右键：播放、打开文件所在位置、从列表中删除、删除文件
- 缩略图用 ffmpeg 抽帧并缓存到磁盘，设置里可一键清理
- 侧栏位置可左可右；放到左边时整个播放列表移到左侧、面板内部的按钮按镜像排列，播放器主体的窗口按钮与控制条保持原样不动，列表内容仍从左往右读

**我的播单**
- 「命名播单 → 组内视频」两层结构，可以建任意多个
- 播单行悬停出现四个按钮：组内排序、重命名、删除、添加（加视频或加文件夹）
- 播单内的显示格式跟随全局视图开关，组内顺序独立于右上角的排序
- 列表和播单都支持滚轮上下翻；网格视图里播单是一行卡片，条目再多也按行排下去，不会挤成方块

<img src="screenshots/playlists.png" alt="我的播单：播单行、组内条目、右下角新建播单" width="720">

**播放历史与无痕**
- 单栏"本地记录"，按今天 / 昨天 / 更早分组，带缩略图和已看进度，右下角可一键清空
- 无痕浏览：开启后既不写播放历史，也不把文件记进"此电脑"；开关状态会被记住，下次启动还是你上次选的样子

<img src="screenshots/history.png" alt="播放历史" width="720">

**AI 栏**
- 底栏「字幕」左边是 AI 按钮，打开后右侧出现一条和播放列表等宽的 AI 栏；播放列表在左边时两条栏分居两侧，画面留在中间
- 栏里的模块来自 **exe 外部**的一份纯文本清单，改完点栏头的 ↻ 就重新读取，不用重新编译；点栏底那行路径可以直接用记事本打开它
- ↻ 左边的 **+** 可以导入一份写好的模块文件：文本清单直接并进清单，选中一个 exe / bat 就自动生成一条把当前视频交给它的模块
- 在模块上 **点右键** 可以就地「在清单里编辑」或「删除这个模块」，不必再手动去文件里删
- 每个模块就是「程序 + 参数」，支持 `{input}` `{dir}` `{stem}` `{ext}` `{outdir}` 占位符；点一个模块时播放器会先停掉播放（释放文件占用），再把当前视频交给那个程序
- 自带一条 ffmpeg 抽音轨的示例模块，其余模块导入或手写都行

<img src="screenshots/ai-panel.png" alt="AI 栏：模块清单来自 exe 外部的文本文件">

<img src="screenshots/ai-menu.png" alt="模块右键菜单：在清单里编辑 / 删除这个模块">

<img src="screenshots/ai-panel-left.png" alt="播放列表在左，AI 栏在右">

**设置**

画面、视频、音频、缓存、高级、快捷键六个分页，全部是即时生效的。窗口可以和视频比例一致，也可以固定为上次关闭时的大小；高级里还能改播放列表左右、再次双击视频是替换还是新窗口。

<img src="screenshots/settings.png" alt="设置：视频设置" width="720">

## 构建

需要 Windows 10/11、Rust（版本见 `rust-toolchain.toml`）和 MSVC 工具链。

```powershell
cargo build --release
```

产物是 `target\release\shanggu-player.exe`。把 `libmpv-2.dll` 放到 exe 同目录即可运行（也可以装到 `PATH` 里）。libmpv 的编译参考 [mpv 官方说明](https://github.com/mpv-player/mpv/blob/master/DOCS/compile-windows.md)，`licenses/` 目录里带了 LGPL 与 NOTICE 文本。

生成缩略图需要 `ffmpeg`、`ffprobe` 在 `PATH` 中；没有也能正常播放，只是列表里不显示缩略图。

## 使用

```
shanggu-player [OPTIONS] [FILE]

--mute           静音启动
--start <SECS>   从第几秒开始
--pause          打开后暂停
--mpv-info       显示找到的 libmpv
--version / --help
```

| 快捷键 | 作用 |
| --- | --- |
| 空格 / K | 播放、暂停 |
| ← / → | 后退、前进 5 秒（按住 Shift 为 1 秒） |
| J / L | 后退、前进 10 秒 |
| ↑ / ↓ | 音量 |
| M | 静音 |
| F / 双击画面 | 全屏 |
| Esc | 退出全屏 |
| . / , | 逐帧 |
| Ctrl+O | 打开文件 |
| Ctrl+L | 播放列表开 / 合 |
| Ctrl+I | AI 栏开 / 合 |

设置、播单、播放历史、缩略图缓存、AI 模块清单都保存在 `%LOCALAPPDATA%\ShangguPlayer`。

## AI 模块清单

`%LOCALAPPDATA%\ShangguPlayer\ai\tools.txt`，一个模块一段：

```
[音频视频分离]
desc = 用 ffmpeg 把当前视频的音轨原样抽出来，存到视频同目录
exe  = C:\ffmpeg\bin\ffmpeg.exe
args = -y -i "{input}" -vn -acodec copy "{outdir}\{stem}.m4a"
```

`[名字]` 起一段，下面写 `exe`（要运行的程序）、`args`（参数）、`desc`（面板里那句说明）；`#` 开头是注释。占位符：

| 占位符 | 含义 |
| --- | --- |
| `{input}` | 当前视频的完整路径 |
| `{dir}` / `{outdir}` | 视频所在文件夹 |
| `{stem}` | 文件名，不带扩展名 |
| `{ext}` | 扩展名 |

改完回到播放器的 AI 栏点 ↻ 即可生效；只有填了 `exe` 且程序存在的条目才会显示。

不想手写也可以：AI 栏头部的 **+** 导入一份这样的 `.txt`（会被原样追加到清单末尾），或者直接导入一个 `.exe` / `.bat` / `.cmd` / `.ps1` / `.py`，播放器会为它建一条模块，参数预填 `{input}`。模块上的右键菜单提供「在清单里编辑」与「删除这个模块」。

## 目录

```
crates/nitrate-app      窗口、事件循环、mpv 控制、设置持久化、D3D11 呈现、AI 模块清单
crates/nitrate-ui       布局、绘制、命中测试、设置页数据模型（纯 CPU，不依赖窗口）
crates/nitrate-mpv      libmpv 的 FFI 与安全封装
crates/nitrate-update   GitHub Release 更新检查
screenshots             界面截图
```

## 关于更新

`crates/nitrate-update/src/lib.rs` 里的 `REPO`、`RELEASE_PAGE`、`API_URL`、`DOWNLOAD_PREFIX` 目前是占位值 `your-name/shanggu-player`。程序只信任这几个常量拼出来的地址，换成自己的 GitHub 账号即可。

## 许可与致谢

MIT，见 `LICENSE`。播放内核 libmpv 以 LGPL-2.1 分发，相关文本在 `licenses/`。

项目改造自 [nitrate](https://github.com/rennerdo30/nitrate)（MIT）：D3D11 呈现、libmpv 绑定和无边框窗口的底子来自上游，界面层与交互层在此基础上重写。

> 截图里的视频画面是测试素材，不是软件自带内容。
