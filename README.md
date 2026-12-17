<p align="center">
  <img src="crates/omnitrigger-app/assets/omnitrigger.svg" width="72" height="72" alt="">
</p>

<h1 align="center">OmniTrigger</h1>

<p align="center">
  Windows 键鼠快捷操作工具<br>
  把组合键、鼠标手势和屏幕边缘滚动绑定到常用动作，还能为不同应用单独设置。
</p>

<p align="center">
  <strong><a href="https://github.com/ceastld/omnitrigger/releases">下载 Windows x64 预览版</a></strong> ·
  <a href="https://ceastld.github.io/omnitrigger/#try">在线体验</a> ·
  <a href="docs/GETTING_STARTED.md">快速开始</a> ·
  <a href="https://ceastld.github.io/omnitrigger/docs/">搜索文档</a>
</p>

<p align="center">
  <a href="https://github.com/ceastld/omnitrigger/releases"><img src="https://img.shields.io/github/v/release/ceastld/omnitrigger?include_prereleases&amp;label=Windows%20x64&amp;color=2cb986" alt="Windows x64 预览版"></a>
  <a href="https://github.com/ceastld/omnitrigger/actions/workflows/ci.yml"><img src="https://github.com/ceastld/omnitrigger/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-52eeb0" alt="MIT 许可证"></a>
</p>

同一个鼠标右键，可以有三种用法。**短按**打开原来的右键菜单，**长按**查看当前应用的动作，配好轮盘后还可以**快速拖动**，朝某个方向松手就执行。

| [长按打开触发面板](docs/TRIGGER_PANEL.md) | [快拖选择轮盘动作](docs/RADIAL_WHEELS.md) |
| :---: | :---: |
| <img src="site/public/screenshots/panel.webp" width="470" alt="触发面板中的动作卡片，可用数字键选择"> | <img src="site/public/screenshots/wheel.webp" width="210" alt="编辑轮盘，向上复制、向右粘贴、向下全选、向左撤销"> |

## 安装后先试一次

1. 在 [Releases](https://github.com/ceastld/omnitrigger/releases) 下载以 `-setup.exe` 结尾的安装包。安装后从开始菜单打开 **OmniTrigger**。
2. 使用新配置时，按住 `CapsLock` 再按 `W`。屏幕右下角会弹出提示，[触发器列表](site/public/screenshots/triggers.webp)里的命中次数也会增加。
3. 按 `CapsLock + Space` 或原地按住右键约 300 毫秒，打开触发面板。按 `Esc` 收起。

建议使用 Windows 11 x64。预览版尚未签名，便携版、运行库和 SHA-256 校验见[安装说明](docs/INSTALLATION.md#下载与核验)。关闭主窗口后仍在托盘监听，右键点击托盘图标可暂停或退出。

## 配成自己顺手的操作

在「触发器」里点**录制组合**，按下组合再全部松开，选择动作并保存。遇到冲突时，OmniTrigger 会指出已有绑定，方便你重新选择。

| 想做的事 | 怎么设置 |
| --- | --- |
| 打字时手不离开字母区 | 按住 `CapsLock`，用 `I`、`J`、`K`、`L` 分别控制上、左、下、右。[键盘导航示例](examples/capslock-navigation.json) |
| 滚动调音量，平时照常翻页 | 给滚轮加上[屏幕顶部边缘](docs/POINTER_REGIONS.md)条件，上滚和下滚分别绑定音量增减。 |
| 在不同应用里看到不同动作 | 在目标窗口呼出面板，点「新建场景」，再把触发器分配给[这个场景](docs/TRIGGER_PANEL.md#按应用显示动作)。 |
| 找到并运行不常用的动作 | 在主窗口按 `Ctrl+K` 打开[快速搜索](docs/quick-search/README.md)，输入动作名，选中带播放图标的结果按回车。 |

还可以[组合多个步骤](docs/LOCAL_ACTIONS.md)、[运行程序或脚本](docs/COMMAND_ACTIONS.md)，或从[文档目录](docs/README.md)查找更多用法。

## 监听与隐私

输入在本机匹配，触发记录和输入诊断只保留在内存中。配置默认保存在本机，开启[账号同步](docs/ACCOUNT_WORKSPACE.md)后才同步支持的设置和基础触发器。应用会联网检查更新。[配置与隐私](docs/CONFIGURATION.md#隐私)

部分组合会暂存第一个按键，未命中时再补发，输入时序可能改变。向更高权限的窗口补发可能失败。[输入限制](docs/INPUT_SEMANTICS.md) · [排查漏触发](docs/TROUBLESHOOTING.md)

## 参与开发

OmniTrigger 使用 Rust 和 GPUI。录制、冲突检查和运行时匹配共用 `TriggerSpec`。纯 Rust 核心根据输入事件、时间和上下文作出决策，动作在 Windows Hook 之外执行。

在 Windows 上按[构建指南](docs/BUILDING.md)准备工具链，在仓库根目录运行 `.\start.ps1` 打开测试配置。核心可在其他平台单独验证，运行 `cargo test -p omnitrigger-core --locked` 即可。

[工程架构](docs/ARCHITECTURE.md) · [贡献指南](CONTRIBUTING.md) · [反馈问题](https://github.com/ceastld/omnitrigger/issues) · [安全报告](SECURITY.md) · [MIT 许可证](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)
