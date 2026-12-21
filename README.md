# winc-svn-plugin

在 Winc 里浏览 SVN 改动和日志、比对文件、暂存、提交、更新及处理冲突。工具栏和快捷键仅在打开含 `.svn` 的工作副本根目录时启用。

## 安装

1. 准备 Winc 0.3.798 或更高版本和 Subversion 命令行客户端。在 Winc 终端运行 `svn --version --quiet` 检查。打开文件、并排差异和三栏合并还需要 `winc` 命令。
2. 从 [GitHub Releases](https://github.com/lizhian/winc-svn-plugin/releases) 下载对应平台的插件 ZIP。开发版可从[三平台构建记录](https://github.com/lizhian/winc-svn-plugin/actions/workflows/test.yml)下载并解开外层压缩包，取出 `winc-svn-plugin-1.3.2-*.zip`。macOS 13 及以上通用包支持 Apple 芯片及 Intel，Windows 和 Linux 包支持 x64。
3. 关闭旧版 SVN 窗口，在「设置 → 插件 → 添加插件」选择插件 ZIP，核对权限并启用。包内包含用 Rust 和 [CPUI](https://github.com/DEEIX-AI/cpui) 构建的 `winc-svn-ui`，无需安装其他运行时。
4. 打开工作副本根目录。首次检出可在命令面板搜索「SVN：检出仓库」。私有仓库可先运行「SVN：连接仓库并验证身份」。

**从 Winc 官方列表或 Git 安装**　搜索 `lizhian.svn`。将同版本平台 ZIP 中的 `bin` 解压到固定位置，把该目录加入 PATH 并重启 Winc。升级时请先关闭旧窗口，再同步替换为 1.3.2 的 `winc-svn-ui`。Windows 上的窗口启动修复包含在这个程序中。直接安装 ZIP 的用户可跳过这一步。

### 仓库信息窗口

在本地工作副本中单击底部「SVN」分支图标，即可在独立 CPUI 窗口查看完整的 `svn info` 输出。链接中的中文路径会直接显示。选中复制和「复制全部」使用显示的文字，「复制仓库地址」保留原始 URL 编码。再次点击会唤回并刷新同一个窗口。

### 独立暂存窗口

再次点击暂存或日志按钮会唤回对应窗口，保留提交草稿。窗口独立运行，启动完成后 Winc 的后台命令即退出。在「设置 → 插件 → SVN」可选择窗口深浅主题。关闭「使用独立暂存和日志窗口」后，快捷键将打开 Winc 原生对话框。

1. 按 `⌘0`（Windows、Linux 用 `Alt+0`）或点工具栏「暂存管理」。单击文件查看差异，双击打开文件。点击复选框或按空格暂存，点击分组复选框批量操作。
2. 按 `⌘K`（`Ctrl+K`）聚焦同一窗口中的提交说明。可预览已暂存差异，按 `⌘Enter`（`Ctrl+Enter`）核对具体路径后确认。**提交会将文件当前已保存的内容直接写入 SVN 仓库。** 请先保存编辑。
3. 要改为提交单个文件、其他 SVN 变更列表或全部改动，按 `⇧⌘K`（`Ctrl+Shift+K`）打开原生提交对话框。

### 图形日志窗口

- 按 `⌘9`（Windows、Linux 用 `Alt+9`）或单击时钟图标，浏览项目提交。右键文件可查看单个文件的历史。
- 选中一行查看完整说明、改动路径和复制来源。双击版本查看项目差异，双击路径查看单个文件的差异。
- 输入关键词即时筛选已加载记录，回车搜索更早的提交。输入 `r123` 后按回车可按版本号查找。拖动分隔条调整各栏大小。

在「设置 → 插件 → SVN → 插件提示语言」可选择跟随系统、English 或简体中文。该设置控制独立窗口的界面和插件报错。SVN 客户端保留自己的输出语言。

[中文操作说明及全部快捷键](plugins/winc-svn-plugin/README.zh-CN.md) · [English](plugins/winc-svn-plugin/README.md) · [Winc 插件手册](https://winc.si/zh-cn/manual/plugins/) · [Git 操作参考](https://winc.si/zh-cn/manual/git/)

## 检查和打包

开发和打包需要 Rust 稳定版、Cargo、Winc CLI、`svn` 和 `svnadmin`。在仓库根目录运行以下命令。

```sh
cargo run --release --locked --manifest-path native/Cargo.toml --example package
```

[打包程序](native/examples/package.rs) 编译原生程序，将清单中的启动路径和权限限定到安装包内的程序，按目标系统保留对应快捷键，再用 Winc 校验、打包并逐文件核对。输出位于 `dist/`。macOS 上先用 `rustup target add aarch64-apple-darwin x86_64-apple-darwin` 安装两个编译目标，在上述命令末尾加 `-- --universal` 可生成通用包。macOS 程序采用本机临时签名，未经过 Apple 公证。

要直接加载[源码插件目录](plugins/winc-svn-plugin/)，请先运行 `cargo install --locked --path native` 并确保 Winc 的 PATH 能找到 `winc-svn-ui`。分发给其他用户时请使用上述打包程序。

```sh
cargo test --release --locked --manifest-path native/Cargo.toml -- --include-ignored
```

[三平台测试](https://github.com/lizhian/winc-svn-plugin/actions/workflows/test.yml) 覆盖 Windows Server 2025、Ubuntu 24.04 和 macOS 15。测试驱动 CPUI 控件并在临时 SVN 仓库中验证实际操作。上述测试命令包含真实窗口测试，请先打包。无显示器的 Linux 可在命令前加 `xvfb-run -a`，仅运行无界面测试时可去掉 `-- --include-ignored`。

Windows 打包后还可运行 `pwsh -File native/tests/windows-pipes.ps1`。它逐一执行六个窗口命令，检查启动器退出后 200 毫秒内标准输出和错误管道是否都已关闭，并确认独立窗口仍然打开。

[清单](plugins/winc-svn-plugin/plugin.json) 使用 Winc v1 声明式接口。简单操作直接调用 `svn`。[CPUI 窗口](native/src/main.rs) 在后台线程执行 [SVN 操作](native/src/svn/mod.rs)，与 Winc 原生对话框共用同一套实现和 `winc-staged` 变更列表。Winc 暂未开放内置 Git 侧栏，相关建议见 [Winc #2230](https://github.com/DEEIX-AI/Winc/issues/2230)。

## License

[MITNC-1.0](LICENSE)
