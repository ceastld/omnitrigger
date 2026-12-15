# OmniTrigger 开发约定

## 范围

- 独立的 Rust 输入触发引擎，首个平台为 Windows，界面使用 GPUI。
- 录制、注册、冲突检查与运行时匹配共用 `TriggerSpec`，避免各自维护不同解释。
- README 只写已实现的状态和真实可用命令，不将规划写成已有功能。

## 架构边界

- 核心为纯 Rust 确定性状态机，接收标准化事件、时间和上下文并产生决策，不读隐含全局状态，可重放验证；平台输入采集、注入及界面分别适配。
- Hook 同步路径只做有界状态更新与匹配；动作、磁盘、网络和 Agent 调用移交外层执行。
- API 返回结构化错误和冲突信息，不静默更改用户录制的组合或绑定。
- 记录输入来源与自身注入标记，明确键盘重复、滚轮累积、前缀消费、回退和取消语义；被消费的按下与释放必须正确收尾。
- 不将补发描述为无损恢复，不声称平台未提供的设备区分或系统级输入能力。

## 工作方式

- 界面以简洁为准：一个任务优先一个主操作。安装自动完成下载、校验、注册和启动，路径、清单、扩展 ID、离线导入等排障能力只留在开发接口中。
- 搜索时跳过云盘同步目录及云端占位文件。
- 状态机改动用输入事件序列与预期决策测试，优先覆盖前缀回退、释放、重复、注入和恢复边界。
- 本机开发后确保 dev 或 release 至少一个在运行；切换版本先启动并核验新版本，再退出旧版本。不安装保活任务或看门狗。
- 用户说明、文档和提交说明用中文，提交格式 `type(scope): 中文说明`。
- 项目采用 MIT；引入第三方代码、素材或依赖时核对授权并更新 `THIRD_PARTY_NOTICES.md`。
- 公开说明聚焦本项目，不添加无关产品的关联、对比或内部协作记录。

## 验证与提交

- 完整验证交给 CI：每次推送运行 `scripts/check.ps1`（格式、全量测试、`clippy -D warnings`、应用构建、示例配置）、Linux 核心测试，文档与站点改动另跑站点构建。
- 本地只做快速检查：`cargo fmt --all` 和改动相关的定向测试。CI 做不到的仍在本机验证：真实 Hook 用 `target\debug\omnitrigger.exe --smoke-test`，界面改动启动程序核验。
- 本地检查通过后直接提交并推送当前分支，无需询问；只提交本次任务的改动，与任务前未提交改动混在同一文件时先确认。推送后用 `gh run watch` 等待 CI，失败则修复后再推送，CI 通过才算完成。
- 日常 Windows 预览版的版本标签、发布和本机覆盖安装已获授权，按 `docs/RELEASING.md` 执行。仓库可见性和许可证变更仍须用户另行授权。

## 发布与本机安装

- 每次完成面向用户的功能或修复，默认随本次改动发布并安装 Windows 预览版，无需再次询问。小改动也发布，通常递增补丁版本号（如 `0.3.4` → `0.3.5`）。用户指定版本或明确暂不发布时按其要求执行。
- Release 只由 GitHub Actions 编译发布，本机不编译 release、不手工打包。更新 `Cargo.toml` 工作区版本、根目录和 `tools/js-engine-probe` 的 `Cargo.lock` 本项目包版本，编写 `docs/releases/v<版本>.md`，一并推送到 `main`。CI 通过后由 `Auto Release` 自动打标签并启动 `Windows Release`，用 `gh run watch` 跟进三个工作流，确认预发布版公开。不要重复推送标签。暂缓和恢复见 `docs/RELEASING.md`。
- 本机日常版本只用发布好的安装包覆盖安装：`gh release download v<版本> -p '*-setup.exe' -D .tmp\release`，再用 `(Start-Process <安装包> -ArgumentList '/VERYSILENT','/SUPPRESSMSGBOXES','/NORESTART','/STARTINTRAY=1' -PassThru).WaitForExit()` 静默安装；不要用 `Start-Process -Wait`，它会一直等安装器拉起的托盘进程。安装器负责关闭旧的日常实例并在托盘重新启动，保留日常和测试配置。
- 安装后用 `& "$env:LOCALAPPDATA\Programs\OmniTrigger\omnitrigger.exe" --build-version` 或托盘提示核对版本和构建提交，确认日常实例在运行再结束任务。
