# LitePulse

LitePulse 是用 Rust 和 GPUI 编写的桌面性能悬浮窗，支持 Windows、Linux 和 macOS。小条、仪表盘和进程列表共用本机采样数据，约每秒刷新一次。

## 下载与运行

LitePulse 每次启动时自动读取系统首选语言。中文环境显示简体中文，其他语言或无法识别时显示英文。更改系统语言后，完全退出并重新启动 LitePulse 即可生效。

从 [最新正式版](https://github.com/ptsfdtz/LitePulse/releases/latest) 选择对应的系统和架构。从 2.3.0 起，Windows x64 同时提供[安装包](https://github.com/ptsfdtz/LitePulse/releases/latest/download/LitePulse-Setup-x64.exe)和[便携版](https://github.com/ptsfdtz/LitePulse/releases/latest/download/LitePulse.exe)。两个版本使用同一个程序，可以在文件的「属性 → 详细信息」中核对版本号。

| 系统 | 发布文件 | 配置文件 |
| --- | --- | --- |
| Windows x64 | `LitePulse-Setup-x64.exe` 或 `LitePulse.exe` | `%LOCALAPPDATA%\MixMeter\position.ini` |
| Linux x64 | `LitePulse-linux-x64.tar.gz` | `$XDG_CONFIG_HOME/litepulse/position.ini`，默认 `~/.config/litepulse/position.ini` |
| macOS Apple Silicon | `LitePulse-macos-arm64.tar.gz` | `~/Library/Application Support/LitePulse/position.ini` |
| macOS Intel | `LitePulse-macos-x64.tar.gz` | 同上 |

每个文件附带同名的 `.sha256` 校验文件。Windows 可用 `Get-FileHash .\LitePulse-Setup-x64.exe -Algorithm SHA256` 对比摘要，便携版将文件名换成 `LitePulse.exe`。Linux 和 macOS 可用 `shasum -a 256 -c 文件名.tar.gz.sha256` 校验，再用 `tar -xzf 文件名.tar.gz` 解压，运行 `./litepulse`。校验失败请勿运行。macOS 压缩包中的程序未经 Apple 公证，若系统阻止运行，可在本机从源码构建。

### Windows 安装与升级

安装包只为当前用户安装，默认目录为 `%LOCALAPPDATA%\Programs\LitePulse`。安装时会创建开始菜单快捷方式，可选桌面快捷方式。安装过程不需要管理员权限。完成时保留默认勾选的“启动 LitePulse 并查看传感器”，核对并确认采集器的 Windows 管理员提示后，即可查看本机提供的读数。无需另装监控软件。之后可从托盘菜单选择 **查看传感器**，或在概览中点击 **传感器**。

升级前先右键单击托盘图标，选择 **退出 LitePulse**，然后运行新版安装包，沿用原来的安装目录。安装程序会阻止用低版本覆盖高版本。可通过 Windows 的 **设置 → 应用 → 已安装的应用** 卸载。卸载保留个人配置，只清理指向本次安装的 LitePulse 自启动项。

便携版、Linux 和 macOS 用户请先退出程序，再替换程序文件。便携版转为安装版后可以继续使用原来的布局和传感器配置。如果之前为其他路径的便携版开启了自启动，请在安装版的设置中重新开启。跨主版本升级前建议先阅读迁移说明。

### 新版本提醒

LitePulse 默认在后台检查 GitHub 最新正式版，启动时检查是否到期，检查成功后间隔 24 小时，失败后间隔 1 小时重试。只提醒比当前版本更高的正式版。打开 **设置 → 功能开关 → 自动检查更新** 可关闭自动检查，关闭后仍可点击设置底部的 **检查更新**。Windows 也可以从托盘菜单检查。

自动检查发现新版时，概览顶部和设置底部会显示入口，Windows 还会为同一版本发送一次静音托盘通知。手动检查的结果显示在设置底部，即使关闭自动检查也能点击 **查看新版**。点击新版入口会在浏览器中打开对应的 GitHub 发布页，由你选择下载和安装时间。程序不会自动下载或运行安装包。

检查时只通过 HTTPS 请求本项目的公开发布信息，客户端标识包含 LitePulse 版本号。不会上传硬件读数、进程列表或个人设置。检查开关、上次检查时间和提醒记录保存在 `position.ini` 同目录的 `updates.json`。

### Windows x64 硬件传感器

直接双击 `LitePulse.exe` 或执行 `cargo run` 即可。Windows x64 默认启动内置传感器采集，请核对并确认 Windows 管理员提示。无需命令行参数，也无需另装监控软件。若托盘里已有 LitePulse，再次启动会唤起原窗口。开启无感模式后，请从任务栏托盘图标打开面板。更新程序前请先退出原实例。

- 主窗口保持原有权限。内置组件每秒读取 CPU 温度、封装功耗、主板温度和风扇转速。如果取消了 Windows 授权，可在概览或传感器页顶部点击 **硬件采集未授权 · 重新授权**，核对并确认管理员提示。其他监控继续运行，不必退出程序。下次启动仍会请求授权。
- 传感器页还会列出硬件提供的分项功耗、时钟、电压、电流和控制百分比。Intel CPU 的 VID 表示请求电压。风扇控制百分比不能换算成实时转速。“未检测到转速反馈”表示目前没有可用的 RPM 通道，只有通道明确返回零时才显示 0 RPM。部分迷你机和核显没有独立的风扇转速或温度读数。
- 在支持的 Intel 显卡上，LitePulse 可通过驱动的 IGCL 接口读取 GPU 电压。常规读数缺少温度或风扇转速时，还会尝试从驱动的独立传感器补充。
- 采集器优先使用已有的 PawnIO 驱动。没有 PawnIO 时，授权后会尝试临时加载内置 HAWK 驱动。系统策略不允许或硬件未提供读数时，概览中相应项目会显示「—」或「暂无转速」。采集器会在系统 Program Files 下创建独立临时目录，退出时清理。HAWK 由采集库在最后一个使用者关闭时尝试卸载和清理。
- 风扇优先使用手动选择和传感器提供的明确名称。对于华硕 TUF GAMING B550M-PLUS (WI-FI) 搭配 Nuvoton NCT6798D，仅有编号时按[芯片通道顺序](https://cgit.freebsd.org/src/commit/?id=9c650fb537d53ec396fc8537b2de403553ae3d02)将 `Fan #2` 用作 CPU 风扇、`Fan #1` 用作机箱风扇。实际接线可能不同。停转或未接线都可能报告 0 RPM。
- 检测到至少一个可配置的通道后，打开 **设置 → 传感器配置**。按来源、通道编号和实时值确认用途，可绑定 CPU 风扇、GPU 风扇、机箱风扇或主板温度。仅在确认测点位置后绑定温度。再次点击取消单项绑定，「恢复自动」清除全部绑定。绑定只影响显示，保存在 `%LOCALAPPDATA%\MixMeter\fans.ini`，选定的通道失联时该项留空。
- 已经运行 [ESP32 Hardware Monitor](https://github.com/ptsfdtz/esp32-Hardware-Monitor) 的电脑还可以复用其 CPU 温度。仅在其他来源都缺失时读取本机 `%ProgramData%\ESP32HardwareMonitor\temperature.txt` 中 35 秒以内的有效读数，LitePulse 不启动该助手。

**独立系统风扇和主板温度优先。** 没有独立读数时，界面会明确标注以下两种计算值。

- 「双扇均速」（AVG）仅适用于同一控制器在一次采样中上报两路明确的 CPU、GPU 风扇转速。有效的 0 RPM 参与算术平均。缺任一路、通道不明确或手动改绑风扇时停用。
- 「近区最高温」（MAX）取同一来源 CPU Near 与 DGPU Near 两个测点中的较高值，反映芯片附近的局部温度。

### Windows 游戏帧率和帧时间

悬浮窗显示时，LitePulse 默认采集前台应用帧率。将持续渲染的游戏保持在前台，等待约 2–3 秒。可在概览查看 FPS，也可以在悬浮条添加「游戏帧率」「帧时间」。在「传感器」页的「前台应用 · 帧率与帧时间」一行可以查看帧率来源或缺失原因。无需另装 RTSS。

LitePulse 通过 Windows ETW 读取 DXGI 和 Direct3D 9 Present 事件。它同时跟踪前台进程及其匹配的 Chromium、Electron 或 WebView2 GPU 子进程，按进程和交换链分别计数，显示最活跃的一条交换链最近一秒的成功提交帧率及平均帧间隔。传感器页会显示实际来源和 PID。应用的多个窗口共享 GPU 子进程时，读数可能来自同一应用的其他窗口。

LitePulse 不注入游戏、录屏或保存跟踪文件。已运行 RTSS 且有前台应用的新鲜读数时优先沿用该数据。隐藏悬浮窗或退出程序后，内置跟踪会停止。

Windows x64 上，若主窗口缺少 [ETW 会话控制权限](https://learn.microsoft.com/windows/win32/api/evntrace/nf-evntrace-starttracew)，LitePulse 会请求已获授权的独立采集器跟踪前台进程。主窗口保持普通权限，采集器自行选择前台进程，通过本地单向管道返回测量结果。取消采集器授权后仍可使用 RTSS 和主窗口本身能访问的数据。

静态桌面、后台游戏、由其他进程渲染的窗口及未产生上述事件的 Vulkan / OpenGL 游戏可能显示「—」。显示器的 Hz 单独显示。

## 编译和运行

使用最新的 Rust stable 工具链，在项目根目录运行以下命令。首次构建需要下载依赖，之后可以加 `--offline`。

### Windows

安装 MSVC 工具链、Visual Studio 2022 Build Tools 的 C++ 桌面开发组件和 Windows SDK。

Windows x64 原生构建使用 Windows PowerShell 和 .NET Framework 4.7.2 或更高版本自带的 C# 编译器。首次构建从 NuGet 下载 [固定版本的依赖](windows-sensors/packages.lock)，校验包与 DLL 的 SHA-256 后将组件嵌入 EXE。无需额外安装 .NET SDK。默认缓存位于 `%LOCALAPPDATA%\LitePulse\build\nuget`，可用 `LITEPULSE_SENSOR_CACHE` 覆盖。完全离线重建时请提前缓存所需依赖，同时设置 `$env:CARGO_NET_OFFLINE = "true"`。

```powershell
cargo build --release --locked
.\target\release\litepulse.exe
```

在 Windows x64 上完成 Release 构建后，运行 `.\packaging\windows\package.ps1` 即可在 `dist\` 生成安装包、便携版和两个 SHA-256 校验文件。脚本从 NuGet 下载固定版本的 [Inno Setup](https://jrsoftware.org/isinfo.php) 编译工具，校验 SHA-256 并缓存工具包到 `target\packaging`。无需全局安装编译器。安装包使用程序的版本资源，打包前会核对 `Cargo.toml`。

### Linux

使用 X11 或 Wayland 图形会话，需安装支持 Vulkan 的图形驱动和中文字体。下面以 Ubuntu 24.04 为例。

```sh
sudo apt-get update
sudo apt-get install build-essential pkg-config libfontconfig1-dev libfreetype-dev \
  libvulkan-dev libwayland-dev libx11-xcb-dev libxcb1-dev libxkbcommon-dev \
  libxkbcommon-x11-dev fonts-noto-cjk
cargo build --release --locked
./target/release/litepulse
```

### macOS

需要支持 Metal 的 Mac。先安装 Xcode Command Line Tools（`xcode-select --install`）。GPUI 使用系统的 Metal 运行时编译着色器。

```sh
cargo build --release --locked
./target/release/litepulse
```

### 测试

- `cargo test --locked` 运行当前平台的单元测试。
- `cargo test --locked stats::tests::live_sample -- --ignored --nocapture` 连续采样并输出本机读数，适合检查驱动、显卡选择和传感器权限。
- `cargo run --release --locked -- --check` 打开临时测试窗口，自动展示概览和传感器列表，约 21 秒后退出，不检查更新或写入个人设置。
- `cargo test --locked updates::release::tests::live_release -- --ignored --exact --nocapture` 单独验证到 GitHub Releases 的连接和正式版信息解析。常规单元测试使用本地数据。
- Windows x64 已有 PawnIO 时，可在 PowerShell 运行 `.\target\release\litepulse.exe --check-pawnio | Out-String`，授权后只检测内置采集器，输出三次读数后退出。此命令不会使用其他监控程序的数据。
- Windows x64 可在退出旧实例后运行 `Start-Process .\LitePulse.exe -ArgumentList '--sensors','--sensor-report' -RedirectStandardError .\sensors.log`。悬浮窗照常运行，日志记录每次内置采集的前三组通道、风扇通道数及中断状态。`NeedsAuthorization` 表示授权未完成，`cpu_temp: None` 表示这一组没有可识别的 CPU 温度。常规启动不写该日志。
- 内置组件使用 LibreHardwareMonitorLib 0.9.7-pre809 和 BlackSharp.Driver 1.0.1。查看[第三方许可和源码](windows-sensors/NOTICES.txt)，或在 PowerShell 运行 `.\LitePulse.exe --sensor-notices | Out-String`。

## 操作

- 默认情况下，手动启动时短暂显示性能概览。左键单击悬浮条打开详情，右键单击直接进入「设置」页。按住左键拖动可调整悬浮条位置。开启“悬停展开详情”后也可以悬停查看。
- Windows 下将悬浮条拖近屏幕边缘会自动吸附。贴左侧或右侧后，继续向边缘拖动，模块会按原顺序逐步换行，最窄可排成一列。高度不足时会保留足够的列数，确保所有指标都能显示。往回拖可逐步展开，松手会记住位置和列数。贴顶部或底部时保留横排。整个过程保持设置的字号和间距。
- Windows 下可在设置的 **功能开关 → 开机自启动** 中开启或关闭当前用户的登录启动项，默认关闭。自动启动时只显示悬浮条，Windows x64 内置传感器采集仍会请求管理员授权。移动程序后，请在新位置重新开启自启动。
- 点击概览右上角的齿轮，在“排版”中添加或移除指标，逐项选择数字、圆环、分段或曲线。切换样式时，旁边的模块会平滑移动。
- 在 **设置 → 悬浮条外观** 调整胶囊排列、不透明度、字母大小和模块间距。字母大小可调 12–20 px，默认 15 px。模块间距可调 4–24 px，默认 6 px。两项都按屏幕缩放比例显示，宽度不足时自动换行。
- 各模块使用固定列宽，标签和数值栏整体居中。标签位置固定，读数向右对齐。位数变化、单位切换或暂时没有读数时，标签、图形和分隔线都不会左右移动。磁盘读取和写入用 **R** 和 **W** 标识。
- **文字配色** 默认选「自动」。关闭底板时，Windows 会在悬浮条停稳后，按模块调整文字和图形的明暗。它只在本机读取每行上下留白中的两条单像素线，不保存画面。开启底板或手动选择「浅色字」「深色字」即可停止取色。Linux 和 macOS 在无底板时跟随系统明暗外观。
- **显示底板** 为整条悬浮条加上圆角外框。「自动」和「浅色字」搭配深色底板，「深色字」搭配浅色底板。底板左右各留 10 px，上下各留 4 px，随屏幕缩放，模块间距保持不变。关闭后外框、底色和额外留白一起消失。
- 底板按所选不透明度显示。为方便在浅色窗口或复杂壁纸上看清读数，文字、圆环、分段和曲线保留至少 85% 的不透明度，在底板较淡或关闭时加上细描边。
- 在“已选模块”列表中用滚轮上下浏览。按住模块名称或右侧的六点手柄拖动排序，靠近列表上沿或下沿时会自动滚动。松开鼠标即可保存顺序，拖到列表外松开可取消。
- 修改即时应用并自动保存。升级时沿用上次选中的布局作为手动布局，首次保存前会将旧版的多套配置备份到同目录的 `position.legacy.ini`。
- 在概览中点击“传感器”或“进程”，使用滚轮上下浏览，刷新时保留滚动位置。传感器列表显示设备、通道名称和当前值。逻辑处理器明细等扩展数据只在打开列表时采集。
- 在磁盘区域翻页查看各盘符或挂载点。在进程列表点击 CPU 或内存列标题切换排序，列表自动回到顶部。进程 CPU 百分比以全部逻辑处理器为基准。
- Windows 下，默认**左键单击托盘图标**可隐藏或恢复悬浮条，保留原位置。悬浮条显示时，将鼠标停在托盘图标上可查看 CPU、内存和 GPU 占用率。
- **右键单击托盘图标**可打开快捷菜单，查看概览或传感器、打开设置、检查更新或退出 LitePulse。带勾的选项表示已开启。即使悬浮条已隐藏，也能从菜单切换模式。Linux 和 macOS 请从“设置”页退出。
- X11 下的置顶和移动效果取决于窗口管理器。Wayland 下的位置与层级由合成器决定，无法保证绝对坐标恢复、顶部居中或始终置顶。

### 无感模式（Windows）

右键单击任务栏托盘图标，勾选 **无感模式**，也可以在 **设置 → 功能开关** 中开启。悬浮条继续显示并刷新读数，悬停不展开面板，点击、右键、拖动和滚轮操作都交给下方的桌面或应用。

- **左键单击托盘图标**打开概览。**右键单击托盘图标**可打开设置、隐藏或显示悬浮条，或取消勾选 **无感模式**。
- 开启时会收起当前面板。重启后仍然生效，再次运行程序不会弹出面板。只有从托盘主动打开的面板可以操作，悬浮条仍然穿透。
- 旧版已启用点击穿透的用户，升级后会自动开启无感模式。关闭无感模式后，悬浮条恢复交互，“悬停展开详情”恢复原值。

## 智能模式

右键单击悬浮条，在 **设置 → 功能开关** 开启 **智能模式**。默认关闭。点击旁边的 **场景配置**，可以查看当前场景，选择任意一套布局预览和编辑。每个场景分别保存模块、排序、显示样式和胶囊排列。编辑期间固定显示所选布局，离开后恢复自动切换。关闭智能模式会恢复原有手动布局，保留已经编辑过的场景。

| 场景 | 默认显示的指标 |
| --- | --- |
| 日常办公 | CPU、内存、下载和上传速度 |
| 游戏 | Windows 帧率和帧时间、GPU、显存、GPU 和 CPU 温度。其他平台以 CPU 占用替代帧率和帧时间 |
| 开发 | CPU、内存、CPU 温度、磁盘读取（R）和写入（W） |
| 创作 | CPU、GPU、内存、显存、GPU 功耗和温度 |
| 下载 | 下载、上传速度、磁盘写入（W）和读取（R） |
| 空闲 | CPU 和内存 |

识别在本机进行，结合可用的前台程序信息、全屏状态、帧率、负载、网络速率和空闲时间。每秒左右判断一次，短暂切窗或一次流量突增不会立即切换。退出游戏通常需要连续约 6 秒的其他场景信号。低负载且约 3 分钟无输入时可进入空闲。识别不确定时沿用日常办公。切换过程中保留悬浮条，模块在各自的行内过渡。

如果识别有误，在目标应用处于前台时打开 **场景配置 → 应用规则**，核对程序名后指定场景。规则按可执行文件名匹配，优先于自动判断。选回 **自动识别**，或进入 **管理规则** 取消已有规则。自定义布局和应用规则随设置保存到 `position.ini`。场景识别不使用窗口标题或屏幕内容，也不保存活动记录。

Windows 使用前台窗口和现有帧率采样。X11 依赖窗口管理器提供的活动窗口和进程信息，macOS 使用前台应用和系统空闲时间。原生 Wayland 下无法通用地获取前台应用和全局空闲时间，仅使用可用的系统指标，应用规则和部分场景识别受限。

## 选择显卡

默认在 Windows 使用 DXGI 首个硬件适配器，Linux 优先选择标记为 `boot_vga` 的设备，macOS 优先选择低功耗 Metal 设备。多显卡机器可在启动前设置环境变量 `LITEPULSE_GPU`，选择一块要监控的显卡。修改后需先退出旧实例。

```powershell
$env:LITEPULSE_GPU = "NVIDIA"
.\target\release\litepulse.exe
```

```sh
LITEPULSE_GPU=1 ./target/release/litepulse
LITEPULSE_GPU=Radeon ./target/release/litepulse
```

整数序号从 0 开始。Windows 按 DXGI 硬件适配器顺序，Linux 按 DRM 的 `cardN` 排序并追加只提供 NVIDIA 驱动接口的设备，macOS 按 Metal 枚举顺序。也可以使用不区分大小写的名称片段，匹配多块时取第一块，未匹配时回到默认设备。选择仅影响监控目标，不改变应用使用的渲染设备。

## 硬件和读数

| 平台 | CPU 与内存 | GPU 与传感器 |
| --- | --- | --- |
| Windows | 系统时间、处理器组拓扑、物理内存和 SMBIOS。优先读取实际频率，再按逻辑处理器取平均值 | Intel、AMD、NVIDIA 等 WDDM 显卡使用 DXGI、PDH 和 D3DKMT，按适配器采样。AMD 占用率优先使用 ADL，其他显卡优先使用 WDDM 最忙引擎占用率。通过 Intel IGCL、AMD ADL 或 NVIDIA NVML 补充驱动可用的数据 |
| Linux | 通过 sysinfo 采集 CPU、内存和进程，按可用核心频率取平均。尝试读取 Intel coretemp、AMD k10temp / zenpower、ARM 热区和可读的 RAPL 计数器 | NVIDIA 使用 NVML，AMD 优先使用 amdgpu 的 sysfs 计数器，Intel i915 / xe 等驱动可通过 DRM fdinfo 估算最忙引擎。只统计有权限读取的客户端，因此可能偏低 |
| macOS | 支持 Intel 和 Apple Silicon。系统提供的 CPU 参考频率可能为标称值或最高档位。温度取自可用的 SMC 或 HID 传感器。通过 AppleSMC 读取实际风扇转速，多风扇取最高值 | 通过 Metal 和 IOKit 匹配 Apple、Intel、AMD 等设备，读取驱动公开的指标。统一内存只显示可用的 GPU 用量，不将全部系统内存当作固定显存容量 |

- 磁盘读写按物理设备汇总。Linux 通过 `/proc/diskstats` 和 `/sys/block` 排除分区和重复的虚拟设备，macOS 读取 IOBlockStorageDriver。容量按本地磁盘或挂载点展示。
- Windows 通过系统存储温度属性或 NVMe SMART 健康日志读取磁盘温度，每 20 秒刷新一次。Linux 通过 hwmon 获取能够关联到物理控制器的 NVMe 卷温度。温度显示在对应的磁盘名称旁。
- 下载和上传按网络接口计算增量。Linux 读取有对应设备的接口，macOS 读取 `en*` 和 `pdp_ip*`，避免重复计入回环和 VPN 流量。新接入的设备需两次采样后才有速率。
- “—” 表示设备、驱动、权限或当前采样不足以提供可靠数据。集显通常没有独立风扇。风扇停转并有反馈时显示 `0 RPM`，控制百分比不会换算成转速。CPU 封装功耗可能包含集显功耗，不能直接相加。
- Windows 的“传感器”列表包括各逻辑处理器的实时频率和占用率，以及可用的 RAPL 功耗计数器。Linux 还会读取 hwmon 的温度、转速、电压和电流等通道，macOS 会列出系统提供的温度传感器。
- Windows 上的 AMD 显卡优先显示 ADL 报告的图形核心占用率（GFX），包括有效的 0%。视频编解码引擎繁忙时，该值可能低于任务管理器的最忙引擎占用率。驱动未提供有效读数时回退到同一显卡的最忙引擎。
- Windows 上的 AMD 显卡通过 ADL 读取功耗，优先使用整卡功耗，缺失时使用 GPU 芯片功耗。后者不代表完整显卡的用电量。同一张卡的多个显示控制器按物理适配器 ID 识别。
- Windows 还支持读取已运行的 HWiNFO、Core Temp、LibreHardwareMonitor 和 OpenHardwareMonitor，以及提供 IPMI 或 Dell DCIM 数值传感器的 WMI 服务。HWiNFO 需在“设置 → 常规/用户界面”中启用 **Shared Memory Support**，保持传感器运行。免费版可能需要定期重新勾选。WMI 硬件列表约每 30 秒重新检测一次。
- CPU 温度优先使用封装或芯片温度，缺失时尝试核心和主板的 CPU 测温通道。Intel 核显可通过 CPU 下的 GT Cores 获取图形单元温度。固件未标明归属的热区、风扇目标值和控制百分比不会用作 CPU 温度或实际转速。
- Windows 前台应用的帧率和帧时间可通过内置 DirectX 跟踪或已有的 RTSS 读取，详见上方「Windows 游戏帧率和帧时间」。
- NVIDIA 监控按需动态加载驱动的 NVML 库。其他显卡无需安装 NVIDIA 软件。Linux 设备名称可借助系统的 `pci.ids` 识别。

### 实现参考

- [sysinfo](https://github.com/GuillaumeGomez/sysinfo) 和 [Linux DRM 使用率统计文档](https://docs.kernel.org/gpu/drm-usage-stats.html)
- [Intel Graphics Control Library](https://github.com/intel/drivers.gpu.control-library)、[AMD Display Library](https://github.com/GPUOpen-LibrariesAndSDKs/display-library) 与 [Core Temp 共享内存](https://www.alcpu.com/CoreTemp/developers.html)
- [NVIDIA NVML](https://docs.nvidia.com/deploy/nvml-api/) 和 [nvtop](https://github.com/Syllo/nvtop) 的多厂商显卡指标
- [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) 的传感器命名与 [Fastfetch](https://github.com/fastfetch-cli/fastfetch) 的 macOS 设备检测

## 代码位置

| 路径 | 用途 |
| --- | --- |
| `src/main.rs`、`src/modules.rs`、`src/design/` | 应用入口、监控模块和界面交互 |
| `src/design/dashboard.rs`、`src/design/dashboard/` | 仪表盘导航、概览卡片、传感器和进程列表 |
| `src/design/settings.rs`、`src/design/settings/` | 设置导航、排版、常规设置、场景和传感器配置 |
| `src/desktop.rs`、`src/desktop/` | 共用布局和配置，各系统的窗口控制 |
| `src/updates.rs`、`src/updates/release.rs` | 检查间隔、提醒记录、GitHub 正式版查询与版本比较 |
| `packaging/windows/` | Windows 安装包和便携版构建、校验与安装测试 |
| `src/smart.rs`、`src/smart/` | 本机场景识别、场景布局和应用规则 |
| `src/i18n.rs` | 界面语言选择和硬件名称翻译 |
| `src/stats.rs` | 后台采样、历史曲线、速率计算和显卡选择 |
| `src/stats/windows.rs`、`gpu.rs`、`pdh.rs`、`performance.rs` | Windows 性能计数器、处理器、磁盘和显卡 |
| `src/stats/hwinfo.rs`、`sensors.rs`、`coretemp.rs` | Windows 可选传感器 |
| `src/stats/frames.rs`、`present.rs`、`frame_relay.rs` | Windows 前台应用帧率、帧时间、授权采集器与 RTSS 兼容 |
| `windows-sensors/`、`src/stats/probe.rs`、`src/stats/probe/frame.rs` | Windows 内置采集器、授权与传感器数据解析 |
| `src/stats/fans.rs`、`src/stats/esp32.rs` | 风扇与主板温度绑定、ESP32 温度兼容 |
| `src/stats/igcl.rs`、`adl.rs`、`storage.rs` | Windows 显卡驱动和磁盘温度 |
| `src/stats/unix.rs`、`linux.rs`、`linux/`、`macos.rs` | Linux 和 macOS 采样 |
| `src/stats/nvidia.rs` | Windows 和 Linux 共用的 NVML 读数 |
| `app.rc`、`app.manifest`、`meter.ico`、`build.rs` | Windows 构建资源 |
| `gpui-lite/` | 本地 GPUI 0.2.2，许可证见 [Apache 2.0](gpui-lite/LICENSE-APACHE) |

## 版本号与大版本判定

LitePulse 采用 `主版本号.次版本号.修订号`。**只要更新破坏了对现有用户的兼容性，就发布大版本。** 判断时先看旧版用户能否在原有系统上直接替换程序、沿用配置并继续使用原有核心功能。

| 更新类型 | 版本示例 | 判断依据与示例 |
| --- | --- | --- |
| 大版本 | `2.3.4 → 3.0.0` | 存在不兼容变更，例如旧配置必须手动转换、停止支持原本兼容的 Windows 版本，或移除已有的核心显示模式 |
| 次版本 | `2.3.4 → 2.4.0` | 向后兼容地增加功能，例如新增温度监控、磁盘分页或可选显示模式 |
| 修订版 | `2.3.4 → 2.3.5` | 兼容性修复或优化，例如修正网速读数、解决崩溃或降低空闲时的 CPU 占用 |

一次发布包含多种改动时，按影响最大的一级递增，右侧各位归零。即使重写了整个采样模块，只要用户仍能正常升级并沿用原有功能，重写本身也不构成大版本。配置格式变化但能自动、完整地迁移旧设置时，同样无需仅为此升级主版本号。

## 自动构建与发布

[GitHub Actions](https://github.com/ptsfdtz/LitePulse/actions/workflows/ci.yml) 在 Windows x64、Linux x64、macOS Apple Silicon 和 macOS Intel 上分别运行原生测试并构建程序。维护者可通过 **Run workflow** 手动验证指定分支，只生成构建产物，保留现有的 Latest 版本。普通分支推送和 PR 不会触发工作流。

推送新的正式版或预发布版标签时，工作流会核对标签和 `Cargo.toml` 中的版本号。Windows 任务会在干净的运行器中测试安装、重装和卸载，核对版本、快捷方式与程序哈希。所有平台构建成功且校验通过后，工作流自动发布到 GitHub Releases。

### 维护者发布步骤

1. 按上表确定版本号。发布大版本时，在文档中列出不兼容变更、受影响的用户、迁移步骤和回退方法，并在发布说明中注明。
2. 修改根目录 `Cargo.toml` 中的 `[package].version`（例如 `2.4.0`），运行 `cargo check` 同步 `Cargo.lock`。检查差异后，将这两个文件随本次改动一起提交到 `master`。
3. 将发布说明写入 `docs/releases/v版本号.md` 并提交，例如 [v2.1.0](docs/releases/v2.1.0.md)。缺少对应文件时由 GitHub 自动生成说明。
4. 在要发布的提交上创建并推送与 `Cargo.toml` 版本号一致的标签。以下以发布 `2.4.0` 为例。

```powershell
git tag v2.4.0
git push origin v2.4.0
```

发布成功后，在 [Releases](https://github.com/ptsfdtz/LitePulse/releases) 核对发布说明、四个平台的程序或压缩包以及各自的 SHA-256 校验文件。

- 正式版标签（如 `v2.4.0` 或 `2.4.0`）会更新 Latest 和固定下载链接。工作流不会比较版本大小，补发旧版本也会改变 Latest。
- 预发布标签（如 `v3.0.0-rc.1`）适合先验证大版本迁移，不会改变正式版下载链接。验证通过后，按正式版流程发布 `v3.0.0`。
