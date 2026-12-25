# LitePulse

Windows x64 桌面性能悬浮窗。小条、详情和设置均由 Rust 和 GPUI 绘制，系统数据来自 Windows 本地接口。

## 下载

[下载最新版 LitePulse.exe（Windows x64）](https://github.com/ptsfdtz/LitePulse/releases/latest/download/LitePulse.exe) · [发布记录和 SHA-256 校验文件](https://github.com/ptsfdtz/LitePulse/releases)

首次发布正式版后，下载链接会自动指向最新正式版。LitePulse 目前需要手动更新。

### 更新已安装的版本

1. 查看发布记录，下载新版 `LitePulse.exe`。如果主版本号发生变化（例如从 2.x 升到 3.x），先阅读迁移说明。
2. 从系统托盘退出 LitePulse。跨主版本升级时，建议备份旧版程序和已有的配置文件 `%LOCALAPPDATA%\MixMeter\position.ini`。
3. 用下载的文件替换原来的 `LitePulse.exe`，重新启动并检查显示模式和窗口位置。配置文件独立保存，常规更新无需删除。

如需校验下载文件，在下载目录中运行 `Get-FileHash .\LitePulse.exe -Algorithm SHA256`，将结果与同一版本的 `LitePulse.exe.sha256` 中的哈希值对比。若不一致，请勿运行该文件。

## 编译和运行

安装 Rust stable 的 MSVC 工具链、Visual Studio 2022 Build Tools 的 C++ 桌面开发组件和 Windows SDK。在包含 `Cargo.toml` 的项目根目录打开 PowerShell，执行以下命令。

```powershell
cargo build --release --locked
.\target\release\litepulse.exe
```

首次编译需要下载 Cargo.lock 中的依赖。已缓存全部依赖时可以加 `--offline`。程序只运行一个实例。调试新版前，请先从托盘退出旧实例，否则启动命令只会唤起已有窗口。

可运行 `cargo run --release --locked -- --check` 查看临时测试窗口。它使用当前显示设置，自动展开详情，不写入配置，约 21 秒后退出。

## 操作

- 拖动小条改变位置。右键小条或托盘图标打开设置。
- 设置中可选择超小、精简和完整模式，并调节不透明度。动画始终开启。
- 开启“悬停展开详情”后，鼠标停留在小条上可查看硬件、网速、磁盘和进程占用。
- 点击 CPU 或内存列标题切换排序。文字颜色和向下箭头标记排序依据。
- 点击托盘图标显示小条并解除鼠标穿透。

个人设置保存在 `%LOCALAPPDATA%\MixMeter\position.ini`，工程不包含个人配置。

## 代码位置

| 路径 | 用途 |
| --- | --- |
| `src/main.rs` | 应用入口、采样和动画调度 |
| `src/design.rs` | 三种小条、详情和设置布局 |
| `src/desktop.rs` | 窗口置顶、拖动、托盘和配置 |
| `src/stats.rs` | 硬件信息和实时占用采样 |
| `app.rc`、`app.manifest`、`meter.ico`、`build.rs` | Windows 图标、公共控件、DPI 和构建资源 |
| `gpui-lite/` | 本地 GPUI 0.2.2，包含按需重绘、字体图集、双缓冲和连续圆角改动 |

GPUI 的 Apache 2.0 许可证见 [gpui-lite/LICENSE-APACHE](gpui-lite/LICENSE-APACHE)。

## 版本号与大版本判定

LitePulse 采用 `主版本号.次版本号.修订号`。**只要更新破坏了对现有用户的兼容性，就发布大版本。** 判断时先看旧版用户能否在原有系统上直接替换程序、沿用配置并继续使用原有核心功能。

| 更新类型 | 版本示例 | 判断依据与示例 |
| --- | --- | --- |
| 大版本 | `2.3.4 → 3.0.0` | 存在不兼容变更，例如旧配置必须手动转换、停止支持原本兼容的 Windows 版本，或移除已有的核心显示模式 |
| 次版本 | `2.3.4 → 2.4.0` | 向后兼容地增加功能，例如新增温度监控、磁盘分页或可选显示模式 |
| 修订版 | `2.3.4 → 2.3.5` | 兼容性修复或优化，例如修正网速读数、解决崩溃或降低空闲时的 CPU 占用 |

一次发布包含多种改动时，按影响最大的一级递增，右侧各位归零。即使重写了整个采样模块，只要用户仍能正常升级并沿用原有功能，重写本身也不构成大版本。配置格式变化但能自动、完整地迁移旧设置时，同样无需仅为此升级主版本号。

## 自动构建与发布

推送到 `master`、向 `master` 提交 PR 或手动运行 [GitHub Actions](https://github.com/ptsfdtz/LitePulse/actions/workflows/ci.yml) 时，工作流会在 Windows x64 上运行测试并构建 Release 版本。可在运行记录的 Artifacts 中下载构建产物。

### 维护者发布步骤

1. 按上表确定版本号。发布大版本时，在文档中列出不兼容变更、受影响的用户、迁移步骤和回退方法，并在发布说明中注明。
2. 修改根目录 `Cargo.toml` 中的 `[package].version`（例如 `2.4.0`），运行 `cargo check` 同步 `Cargo.lock`。检查差异后，将这两个文件随本次改动一起提交到 `master`。
3. 确认目标提交的 CI 通过。在该提交上创建并推送同版本标签。以下以发布 `2.4.0` 为例。

```powershell
git tag v2.4.0
git push origin v2.4.0
```

标签推送后，工作流会重新测试和构建。发布成功后，在 [Releases](https://github.com/ptsfdtz/LitePulse/releases) 核对自动生成的发布说明、`LitePulse.exe` 和 `LitePulse.exe.sha256`。

- 正式版标签（如 `v2.4.0` 或 `2.4.0`）会更新 Latest 和固定下载链接。工作流不会比较版本大小，补发旧版本也会改变 Latest。
- 预发布标签（如 `v3.0.0-rc.1`）适合先验证大版本迁移，不会改变正式版下载链接。验证通过后，按正式版流程发布 `v3.0.0`。
