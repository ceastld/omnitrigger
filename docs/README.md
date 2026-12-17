# OmniTrigger 文档

第一次使用？从[快速开始](GETTING_STARTED.md)安装 Windows 预览版，试用自带组合，再录制第一个快捷键。也可以先在[网页演示](https://ceastld.github.io/omnitrigger/#try)里试试键盘前缀和右键拖动。

[下载预览版](https://github.com/ceastld/omnitrigger/releases) · [功能指南](FEATURES.md) · [常见问题](TROUBLESHOOTING.md#常见问题) · [项目首页](../README.md)

## 设置键盘和鼠标

| 想做什么 | 从这里开始 |
| --- | --- |
| 把常用组合换成更顺手的按键 | [录制组合](GETTING_STARTED.md#录制自己的组合) · [发送按键与快捷键](KEYBOARD_ACTIONS.md) |
| 让右键长按和快拖执行不同操作 | [触发预设](TRIGGER_PRESETS.md) · [鼠标手势](TRIGGER_PRESETS.md#鼠标手势) |
| 鼠标停在屏幕边缘时滚动调节音量或亮度 | [鼠标区域与系统调节](POINTER_REGIONS.md) |
| 按应用显示动作，或朝不同方向拖动选择 | [浮动触发面板](TRIGGER_PANEL.md) · [自定义轮盘](RADIAL_WHEELS.md) |
| 限定组合在何处生效 | [应用集合与场景](CONFIGURATION.md#应用集合与场景) · [指针所在窗口](CONFIGURATION.md#指针窗口范围) |
| 了解单按回放、冲突、重复与取消 | [输入语义与边界](INPUT_SEMANTICS.md) |

## 查找和执行动作

- 在主窗口按 `Ctrl+K` 打开[快速搜索](quick-search/README.md)。除了[查找触发器、运行动作](quick-search/bindings.md)，还可以[切换窗口](quick-search/windows.md)、[预览文件](quick-search/files.md)或[批量换算](quick-search/batch.md)。
- 用[本地步骤](LOCAL_ACTIONS.md)组合按键、文字、剪贴板和等待，或[运行程序与脚本](COMMAND_ACTIONS.md)。
- 查看[扩展与浏览器连接](EXTENSIONS.md)，按需启用截图、剪贴板和浏览器操作。

## 安装、数据与排查

| 问题 | 参考 |
| --- | --- |
| 如何核验安装包、设置开机启动或升级？ | [安装、托盘与更新](INSTALLATION.md) |
| 为什么没有触发？如何恢复监听？ | [输入诊断与常见问题](TROUBLESHOOTING.md) |
| 配置存在哪里？怎样单独试用一份配置？ | [配置文件与隐私](CONFIGURATION.md) · [测试配置档](PROFILES.md#测试配置档) · [命令行参数](COMMAND_LINE.md) |
| 哪些项目能跨设备同步？ | [账号登录、同步范围与自建服务](ACCOUNT_WORKSPACE.md) |

## 动作开发

| 任务 | 参考 |
| --- | --- |
| 创建第一个脚本 | [JavaScript 工程与 SDK](SCRIPT_PROJECTS.md) · [动作包与运行时](ACTION_PACKAGES.md) · [示例动作](../examples/actions/) |
| 操作窗口、指针或浏览器 | [窗口与指针接口](WINDOW_ACTION_API.md) · [Chrome API 与连接器](BROWSER_EXTENSION.md) |
| 管理多次调用 | [停止其他调用](ACTIONS_SCOPE.md) · [读写动作状态](ACTION_STATE.md) · [版本提示](ACTION_VERSION_HINT.md) |
| 接入并验证动作 | [插件动作与快速绑定](PLUGIN_SYSTEM.md) · [桌面脚本验收](DESKTOP_SCRIPT_SMOKE.md) · [离线迁移评估](ACTION_MIGRATION.md) |

## 项目开发与发布

- [从源码构建](BUILDING.md) · [配置示例](../examples/) · [贡献指南](../CONTRIBUTING.md)
- [工程架构](ARCHITECTURE.md) · [动作执行架构](EXECUTION_ARCHITECTURE.md) · [配置档与数据目录](PROFILES.md)
- [产品理念与规划](PRODUCT.md) · [独立宿主升级与恢复](LEGACY_UPGRADE.md) · [发布流程](RELEASING.md) · [历次发布说明](https://github.com/ceastld/omnitrigger/releases)
- [安全报告](../SECURITY.md) · [MIT 许可证](../LICENSE) · [第三方声明](../THIRD_PARTY_NOTICES.md)
