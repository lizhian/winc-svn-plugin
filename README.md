# winc-svn-plugin

在 Winc 里浏览 SVN 改动和日志、比对文件、暂存、提交、更新及处理冲突。工具栏和快捷键仅在打开含 `.svn` 的工作副本根目录时启用。

## 安装

1. 准备 Winc 0.3.798 或更高版本、Subversion 命令行客户端和 Python 3.9 或更高版本。独立暂存和日志窗口需要 Tk 8.6 及以上，并排差异和三栏合并还需要 `winc` 命令。
2. 在 Winc 的「设置 → 插件 → 浏览」中刷新列表，搜索 `lizhian.svn` 并安装。也可从 [GitHub Releases](https://github.com/lizhian/winc-svn-plugin/releases/latest) 下载插件 ZIP，或通过「从 Git 地址安装」填写 `https://github.com/lizhian/winc-svn-plugin.git`。核对权限并启用 SVN。
3. 打开工作副本根目录。首次检出可在命令面板搜索「SVN：检出仓库」。私有仓库可先运行「SVN：连接仓库并验证身份」。

### 独立暂存窗口（1.1.0）

运行 `python3 -m tkinter`（Windows 用 `python -m tkinter`）可检查 Tk。未安装 Tk 时，可在「设置 → 插件 → SVN」关闭「使用独立暂存和日志窗口」，继续使用 Winc 对话框。

1. 按 `⌘0`（Windows、Linux 用 `Alt+0`）或点工具栏「暂存管理」。单击文件查看差异，双击打开文件。点击复选框或按空格暂存，点击分组复选框批量操作。
2. 按 `⌘K`（`Ctrl+K`）聚焦同一窗口中的提交说明。可预览已暂存差异，按 `⌘Enter`（`Ctrl+Enter`）核对具体路径后确认。**提交会将文件当前已保存的内容直接写入 SVN 仓库。** 请先保存编辑。
3. 要改为提交单个文件、其他 SVN 变更列表或全部改动，按 `⇧⌘K`（`Ctrl+Shift+K`）打开原生提交对话框。

### 图形日志窗口（1.1.1）

- 按 `⌘9`（Windows、Linux 用 `Alt+9`）或单击时钟图标，浏览项目提交。右键文件可查看单个文件的历史。
- 选中一行查看完整说明、改动路径和复制来源。双击版本查看项目差异，双击路径查看单个文件的差异。
- 输入关键词即时筛选已加载记录，回车搜索更早的提交。输入 `r123` 后按回车可按版本号查找。拖动分隔条调整各栏大小。

在「设置 → 插件 → SVN → 脚本提示语言」可选择跟随系统、English 或简体中文。该设置控制两个窗口的界面和脚本报错。SVN 客户端保留自己的输出语言。

[中文操作说明及全部快捷键](plugins/winc-svn-plugin/README.zh-CN.md) · [English](plugins/winc-svn-plugin/README.md) · [Winc 插件手册](https://winc.si/zh-cn/manual/plugins/) · [Git 操作参考](https://winc.si/zh-cn/manual/git/)

## 检查和打包

开发时可在「添加插件 → 加载开发插件」中选择 [插件目录](plugins/winc-svn-plugin/)。集成测试使用 `svnadmin` 和 `svn` 创建临时本地仓库，无需远程账户或第三方 Python 包。

在仓库根目录执行以下检查。Windows 使用 `python` 代替 `python3`，打包检查会从 `bin/winc.cmd` 定位到安装目录里的 `winc.exe`。

```sh
python3 -B tests/check_package.py
python3 -B -m unittest discover -s tests -v
```

[三平台测试](https://github.com/lizhian/winc-svn-plugin/actions/workflows/test.yml) 在 Windows Server 2025、Ubuntu 24.04 和 macOS 15 上用 Winc 0.3.798 检查清单、打包并逐文件核对内容。运行 `python3 -B tests/window_checks.py -v` 可在真实 Tk 窗口和临时 SVN 仓库中测试鼠标、键盘、暂存、提交、日志搜索、分页、差异及窗口复用。无显示器的 Linux 可用 `xvfb-run -a`。调用 Winc 编辑器的测试核对参数和文件内容。

生成可分发的 ZIP 时运行以下命令。Windows 请直接调用安装目录中的 `winc.exe`。

```sh
winc plugin pack plugins/winc-svn-plugin -o winc-svn-plugin-1.1.1.zip
```

[清单](plugins/winc-svn-plugin/plugin.json) 使用 Winc v1 声明式接口。[暂存窗口](plugins/winc-svn-plugin/svn_panel.py) 和原生对话框共用 [SVN 操作](plugins/winc-svn-plugin/svn_ui.py) 及 `winc-staged` 变更列表。Winc 暂未开放内置 Git 侧栏，相关建议见 [Winc #2230](https://github.com/DEEIX-AI/Winc/issues/2230)。
