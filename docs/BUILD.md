# 构建上古播放器

## 环境

- Windows 10 / 11 x64
- Rust：工具链版本固定在 `rust-toolchain.toml`，`rustup` 会自动安装
- **libmpv 在运行时加载**，构建阶段不需要 mpv 的头文件或导入库

## 构建与运行

```sh
cargo build --release
```

产物是 `target\release\shanggu-player.exe`。把 `libmpv-2.dll` 放到 exe 同目录即可运行；放进 `PATH` 也可以。`licenses/` 目录里带了 LGPL 与 NOTICE 文本。

## 无窗口自检

不需要手动点，适合改完马上验证：

```sh
shanggu-player.exe --mute --smoke 8 视频文件      # 离屏播 8 秒，打印适配器、硬解、首帧耗时、丢帧
shanggu-player.exe --mute --snapshot 截图.png 文件  # 保存合成后的一帧（画面 + 控件）
```

诊断日志写在 `%LOCALAPPDATA%\ShangguPlayer\diag.log`，只记录超过阈值的慢事件（打开、seek、重绘、存盘），排查卡顿时附上它即可。

## 关于安装包

安装包（NSIS）由本地打包脚本生成，脚本与产品名、图标、许可协议绑定，不包含在本目录中。这个目录只负责源码与构建。
