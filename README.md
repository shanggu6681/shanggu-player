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
- 竖屏视频按原始比例开窗，不会硬拉成横屏

**播放列表**
- 三种视图：文字列表、单列预览（缩略图行）、多列预览（卡片网格）
- 排序：默认 / 文件名 / 大小 / 修改时间，各自可正序倒序；选择"按列表顺序播放"时按当前顺序排队
- 条目右键：播放、打开文件所在位置、从列表中删除、删除文件
- 缩略图用 ffmpeg 抽帧并缓存到磁盘，设置里可一键清理
- 侧栏位置可左可右；放到左边时，窗口按钮、控制条、侧栏头部全部镜像对称，只有列表内容仍从左往右读

**我的播单**
- 「命名播单 → 组内视频」两层结构，可以建任意多个
- 播单行悬停出现四个按钮：组内排序、重命名、删除、添加（加视频或加文件夹）
- 播单内的显示格式跟随全局视图开关，组内顺序独立于右上角的排序

<img src="screenshots/playlists.png" alt="我的播单：播单行、组内条目、右下角新建播单" width="720">

**播放历史与无痕**
- 单栏"本地记录"，按今天 / 昨天 / 更早分组，带缩略图和已看进度，右下角可一键清空
- 无痕浏览：开启后既不写播放历史，也不把文件记进"此电脑"，关掉即恢复

<img src="screenshots/history.png" alt="播放历史" width="720">

**设置**

画面、视频、音频、缓存、高级、快捷键六个分页，全部是即时生效的。窗口可以和视频比例一致，也可以固定为上次关闭时的大小。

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

设置、播单、播放历史、缩略图缓存都保存在 `%LOCALAPPDATA%\ShangguPlayer`。

## 目录

```
crates/nitrate-app      窗口、事件循环、mpv 控制、设置持久化、D3D11 呈现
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
