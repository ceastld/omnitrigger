# 命令行参数

在 `omnitrigger.exe` 所在目录打开 PowerShell。使用安装器的用户可以先进入默认安装目录。

```powershell
Set-Location "$env:LOCALAPPDATA\Programs\OmniTrigger"
.\omnitrigger.exe --help
.\omnitrigger.exe --build-version
```

单独运行 `--version` 查看版本号，`--build-version` 还会显示构建时记录的提交。这些查询输出结果后退出，不会退出已启动的日常实例。窗口启动参数拼写有误时，程序向标准错误输出原因并以非零状态退出。

## 打开窗口

| 参数 | 作用 |
| --- | --- |
| `--tray` | 在托盘启动日常监听。 |
| `--settings` | 打开设置。 |
| `--test-workspace` | 打开独立的[测试配置档](PROFILES.md#测试配置档)，默认关闭全局监听。 |
| `--panel` | 启动后直接显示浮动触发面板。 |
| `--wheel-editor` | 打开轮盘管理页。 |
| `--wheel <轮盘标识>` | 显示指定轮盘并等待选择，例如 `--wheel orbit-edit`。 |

## 检查和试用独立配置

发布包不含示例。将[键盘导航示例](../examples/capslock-navigation.json)下载到一个空目录，保留文件名。下面假设保存在 `D:\OmniTrigger-demo`，使用时换成实际路径。

```powershell
.\omnitrigger.exe --config D:\OmniTrigger-demo\capslock-navigation.json --check-config
```

检查通过后，如果要实际监听并试用该配置，可运行下面的命令。编辑会保存到指定文件，请保留需要的原始副本。

```powershell
.\omnitrigger.exe --config D:\OmniTrigger-demo\capslock-navigation.json
```

| 参数 | 作用 |
| --- | --- |
| `--config <文件路径>` | 使用独立配置文件，后续编辑保存到该文件。插件启停设置随配置隔离，已安装的截图和剪贴板查看器程序可由多个配置复用。 |
| `--check-config` | 检查所选配置的格式、动作参数、组合冲突、同目录轮盘配置及轮盘引用，不安装 Hook，也不执行动作。 |

更多配置见 [examples](../examples/)。常用目录、备份和隐私说明见[配置文件与隐私](CONFIGURATION.md)。

## 动作与诊断

| 参数 | 作用 |
| --- | --- |
| `--check-action <调用文件>` | 只读检查动作包调用结构、包身份和契约版本，不执行 JS 或安装 Hook。 |
| `--run-action <调用文件>` | 真实执行动作包调用并返回结构化结果，不安装 Hook。调用文件形态见[动作包说明](ACTION_PACKAGES.md)。 |
| `--preview-system-hud brightness\|volume` | 预览本软件自有浮层外观约 30 秒，可带 `--percent 0–100`、`--point x,y`；`volume` 也仅为外观预览，不安装 Hook 或读取、写入硬件数值。 |
| `--smoke-test` | 安装并卸载真实 Hook 后退出，需要交互式 Windows 桌面。 |

需要开发脚本时可继续阅读[动作包调用](ACTION_PACKAGES.md#设置触发与命令行调用)。监听偶发失效时，先看[输入诊断](TROUBLESHOOTING.md#查看输入诊断)。
