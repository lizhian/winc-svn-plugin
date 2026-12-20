# winc-svn-plugin

在 Winc 里浏览 SVN 改动和日志、比对文件、暂存、提交、更新及处理冲突。工具栏和快捷键仅在打开含 `.svn` 的工作副本根目录时启用。

## 安装

1. 准备 Winc 0.3.798 或更高版本、Subversion 命令行客户端和 Python 3.9 或更高版本。并排差异和三栏合并还需要 `winc` 命令。
2. 使用本分支的 1.2.3 时，从[构建记录](https://github.com/lizhian/winc-svn-plugin/actions/workflows/test.yml)下载对应系统的构建产物，解开外层压缩包。macOS 通用包支持 Apple 芯片及 Intel，Windows 和 Linux 包支持 x64。也可以按下文自行构建。
3. 关闭旧版 SVN 窗口，在「设置 → 插件 → 添加插件」选择内层 `winc-svn-plugin-1.2.3-*.zip`，核对权限并启用。安装包内含 Rust + [CPUI](https://github.com/DEEIX-AI/cpui) 图形程序，用户无需安装 Rust、Tk 或第三方 Python 包。Python 负责调用 SVN 和 Winc。
4. 打开工作副本根目录。首次检出可在命令面板搜索「SVN：检出仓库」。私有仓库可先运行「SVN：连接仓库并验证身份」。

插件市场中的 `lizhian.svn` 和 [GitHub Releases](https://github.com/lizhian/winc-svn-plugin/releases/latest) 提供已发布版本，功能以对应版本说明为准。

### 仓库信息窗口

在本地工作副本中单击底部「SVN」分支图标，即可在独立 CPUI 窗口查看完整的 `svn info` 输出。链接中的中文路径会直接显示。选中复制和「复制全部」使用显示的文字，「复制仓库地址」保留原始 URL 编码。再次点击会唤回并刷新同一个窗口。

### 独立暂存窗口

在「设置 → 插件 → SVN」可选择窗口深浅主题。关闭「使用独立暂存和日志窗口」后，快捷键将打开 Winc 原生对话框。

1. 按 `⌘0`（Windows、Linux 用 `Alt+0`）或点工具栏「暂存管理」。单击文件查看差异，双击打开文件。点击复选框或按空格暂存，点击分组复选框批量操作。
2. 按 `⌘K`（`Ctrl+K`）聚焦同一窗口中的提交说明。可预览已暂存差异，按 `⌘Enter`（`Ctrl+Enter`）核对具体路径后确认。**提交会将文件当前已保存的内容直接写入 SVN 仓库。** 请先保存编辑。
3. 要改为提交单个文件、其他 SVN 变更列表或全部改动，按 `⇧⌘K`（`Ctrl+Shift+K`）打开原生提交对话框。

### 图形日志窗口

- 按 `⌘9`（Windows、Linux 用 `Alt+9`）或单击时钟图标，浏览项目提交。右键文件可查看单个文件的历史。
- 选中一行查看完整说明、改动路径和复制来源。双击版本查看项目差异，双击路径查看单个文件的差异。
- 输入关键词即时筛选已加载记录，回车搜索更早的提交。输入 `r123` 后按回车可按版本号查找。拖动分隔条调整各栏大小。

在「设置 → 插件 → SVN → 脚本提示语言」可选择跟随系统、English 或简体中文。该设置控制独立窗口的界面和脚本报错。SVN 客户端保留自己的输出语言。

[中文操作说明及全部快捷键](plugins/winc-svn-plugin/README.zh-CN.md) · [English](plugins/winc-svn-plugin/README.md) · [Winc 插件手册](https://winc.si/zh-cn/manual/plugins/) · [Git 操作参考](https://winc.si/zh-cn/manual/git/)

## 检查和打包

开发和打包需要 Rust 稳定版、Cargo、Winc CLI、Python、`svn` 和 `svnadmin`。在仓库根目录运行以下命令，Windows 使用 `python` 代替 `python3`。

```sh
python3 -B scripts/package.py
```

[打包脚本](scripts/package.py) 编译图形程序，将清单中的启动路径和权限限定到安装包内的程序，按目标系统保留对应快捷键，再用 Winc 校验、打包并逐文件核对。输出位于 `dist/`。macOS 上先用 `rustup target add aarch64-apple-darwin x86_64-apple-darwin` 安装两个编译目标，再加 `--universal` 可生成通用包。macOS 程序采用本机临时签名，未经过 Apple 公证。

要直接加载[源码插件目录](plugins/winc-svn-plugin/)，请先运行 `cargo install --locked --path native` 并确保 Winc 的 PATH 能找到 `winc-svn-ui`。分发给其他用户时请使用上述打包脚本。

```sh
cargo test --release --locked --manifest-path native/Cargo.toml
python3 -B -m unittest discover -s tests -v
python3 -B tests/check_package.py
python3 -B tests/window_checks.py -v
```

[三平台测试](https://github.com/lizhian/winc-svn-plugin/actions/workflows/test.yml) 覆盖 Windows Server 2025、Ubuntu 24.04 和 macOS 15。Rust 测试驱动 CPUI 控件，Python 测试在临时本地 SVN 仓库中验证实际操作。打包检查在 macOS 上验证通用包，需要两个编译目标。窗口测试会启动安装包中的程序，无显示器的 Linux 可用 `xvfb-run -a`。

[清单](plugins/winc-svn-plugin/plugin.json) 使用 Winc v1 声明式接口。[CPUI 窗口](native/src/main.rs) 通过本地标准输入输出连接 [Python 后端](plugins/winc-svn-plugin/svn_panel.py)，与 Winc 原生对话框共用 [SVN 操作](plugins/winc-svn-plugin/svn_ui.py) 和 `winc-staged` 变更列表。Winc 暂未开放内置 Git 侧栏，相关建议见 [Winc #2230](https://github.com/DEEIX-AI/Winc/issues/2230)。
