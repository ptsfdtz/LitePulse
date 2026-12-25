# LitePulse

Windows x64 桌面性能悬浮窗。小条、详情和设置均由 Rust 和 GPUI 绘制，系统数据来自 Windows 本地接口。

## 下载

[下载最新版 LitePulse.exe（Windows x64）](https://github.com/ptsfdtz/LitePulse/releases/latest/download/LitePulse.exe) · [发布记录和 SHA-256 校验文件](https://github.com/ptsfdtz/LitePulse/releases)

首次发布正式版后，下载链接会自动指向最新正式版。更新时先从托盘退出旧版，再替换可执行文件。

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

## 自动构建与发布

推送到 `master`、向 `master` 提交 PR 或手动运行 [GitHub Actions](https://github.com/ptsfdtz/LitePulse/actions/workflows/ci.yml) 时，工作流会在 Windows x64 上运行测试并构建 Release 版本。可在运行记录的 Artifacts 中下载构建产物。

在包含工作流的提交上创建并推送版本标签即可发布。例如，发布 2.0.0 时执行以下命令。

```powershell
git tag v2.0.0
git push origin v2.0.0
```

构建成功后，GitHub 会生成发布说明并附上 `LitePulse.exe` 和 `LitePulse.exe.sha256`。正式版标签（如 `v2.0.0` 或 `2.0.0`）会更新 Latest。预发布标签（如 `v2.1.0-rc.1`）不会改变正式版下载链接。
