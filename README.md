# winc-svn-plugin

在 Winc 里浏览 SVN 改动和日志、比对文件、暂存、提交、更新及处理冲突。工具栏和快捷键仅在打开含 `.svn` 的工作副本根目录时启用。

## 安装

1. 准备 Winc 0.3.798 或更高版本、Subversion 命令行客户端和 Python 3.9 或更高版本。并排差异和三栏合并还需要 `winc` 命令。
2. 下载 [1.0.0 安装包](https://github.com/lizhian/winc-svn-plugin/releases/download/v1.0.0/winc-svn-plugin-1.0.0.zip)，在 Winc 的「设置 → 插件 → 添加插件 → 选择 ZIP 压缩包」中安装。也可以选择「从 Git 地址安装」，填入 `https://github.com/lizhian/winc-svn-plugin.git`。核对权限并启用 SVN。
3. 打开工作副本根目录。首次检出可在命令面板搜索「SVN：检出仓库」。私有仓库可先运行「SVN：连接仓库并验证身份」。

按 `⌘0` 展开改动窗口，按空格选择文件并暂存。按 `⌘K` 选择范围、填写说明、预览并确认提交。Windows 和 Linux 分别用 `Alt+0` 和 `Ctrl+K`。**提交会直接写入 SVN 仓库。**

[中文操作说明及全部快捷键](plugins/winc-svn-plugin/README.zh-CN.md) · [English](plugins/winc-svn-plugin/README.md) · [Winc 插件手册](https://winc.si/zh-cn/manual/plugins/) · [Git 操作参考](https://winc.si/zh-cn/manual/git/)

## 检查和打包

开发时可在「添加插件 → 加载开发插件」中选择 [插件目录](plugins/winc-svn-plugin/)。在仓库根目录执行下列命令。集成测试使用 `svnadmin` 和 `svn` 创建临时本地仓库，按清单展开参数，无需远程账户或第三方 Python 包。

```sh
winc plugin check .
python3 -B -m unittest discover -s tests -v
mkdir -p dist
winc plugin pack plugins/winc-svn-plugin -o dist/winc-svn-plugin-1.0.0.zip
```

[清单](plugins/winc-svn-plugin/plugin.json) 使用 Winc v1 声明式接口。简单命令直接执行 `svn`。[辅助脚本](plugins/winc-svn-plugin/svn_ui.py) 按需处理动态列表、提交范围、冲突版本、编辑器文本和临时文件。每次调用结束即退出。
