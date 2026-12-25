# LitePulse

LitePulse 是用 Rust 和 GPUI 编写的桌面性能悬浮窗，支持 Windows、Linux 和 macOS。小条、仪表盘和进程列表共用本机采样数据，约每秒刷新一次。

## 下载与运行

从 [GitHub Releases](https://github.com/ptsfdtz/LitePulse/releases) 选择对应的系统和架构。旧版发布可能只提供 [Windows x64 程序](https://github.com/ptsfdtz/LitePulse/releases/latest/download/LitePulse.exe)。尚无对应压缩包时可从源码编译。

| 系统 | 发布文件 | 配置文件 |
| --- | --- | --- |
| Windows x64 | `LitePulse.exe` | `%LOCALAPPDATA%\MixMeter\position.ini` |
| Linux x64 | `LitePulse-linux-x64.tar.gz` | `$XDG_CONFIG_HOME/litepulse/position.ini`，默认 `~/.config/litepulse/position.ini` |
| macOS Apple Silicon | `LitePulse-macos-arm64.tar.gz` | `~/Library/Application Support/LitePulse/position.ini` |
| macOS Intel | `LitePulse-macos-x64.tar.gz` | 同上 |

每个文件附带同名的 `.sha256` 校验文件。Windows 可用 `Get-FileHash .\LitePulse.exe -Algorithm SHA256` 对比摘要。Linux 和 macOS 可用 `shasum -a 256 -c 文件名.tar.gz.sha256` 校验，再用 `tar -xzf 文件名.tar.gz` 解压，运行 `./litepulse`。校验失败请勿运行。macOS 压缩包中的程序未经 Apple 公证，若系统阻止运行，可在本机从源码构建。

LitePulse 目前需要手动更新。在设置中退出程序，保留配置文件，替换可执行文件并重新启动。跨主版本升级前，建议备份程序和配置并阅读迁移说明。

## 编译和运行

使用最新的 Rust stable 工具链，在项目根目录运行以下命令。首次构建需要下载依赖，之后可以加 `--offline`。

### Windows

安装 MSVC 工具链、Visual Studio 2022 Build Tools 的 C++ 桌面开发组件和 Windows SDK。

```powershell
cargo build --release --locked
.\target\release\litepulse.exe
```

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
- `cargo run --release --locked -- --check` 打开临时测试窗口，自动展示概览和传感器列表，约 21 秒后退出，不写入个人设置。

## 操作

- 启动时短暂显示性能概览。单击或右键点击小条可随时打开概览，拖动小条改变位置。开启“悬停展开详情”后也可以悬停查看。
- 点击概览右上角的齿轮打开设置。在“模块编排”中添加、移除和排序指标，逐项选择数字、圆环、分段或曲线。在“外观与行为”中调整胶囊排列和不透明度。
- 所有修改即时应用并自动保存到同一套布局。从旧版升级时沿用上次选中的布局，首次保存前会将原有的多套配置备份到同目录的 `position.legacy.ini`。
- 在概览中点击“传感器”，可按设备、传感器名称和当前值查看读数，使用底部箭头翻页。只有打开列表时才采集扩展数据。名称不明确的通道保留原始标签，方便区分主板上的风扇、泵和其他传感器。
- 在磁盘区域翻页查看各盘符或挂载点。在进程列表点击 CPU 或内存列标题切换排序。进程 CPU 百分比以全部逻辑处理器为基准。
- Windows 支持托盘、隐藏和鼠标穿透。点击托盘图标打开概览，左键点击还会解除小条的鼠标穿透。Linux 和 macOS 请从设置的“外观与行为”退出。
- X11 下的置顶和移动效果取决于窗口管理器。Wayland 下的位置与层级由合成器决定，无法保证绝对坐标恢复、顶部居中或始终置顶。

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
| Windows | 系统时间、处理器组拓扑、物理内存和 SMBIOS。优先读取实际频率，再按逻辑处理器取平均值 | Intel、AMD、NVIDIA 等 WDDM 显卡使用 DXGI、PDH 和 D3DKMT，按适配器汇总最忙引擎。优先使用 WDDM 读数，通过 Intel IGCL、AMD ADL 或 NVIDIA NVML 补充驱动可用的数据 |
| Linux | 通过 sysinfo 采集 CPU、内存和进程，按可用核心频率取平均。尝试读取 Intel coretemp、AMD k10temp / zenpower、ARM 热区和可读的 RAPL 计数器 | NVIDIA 使用 NVML，AMD 优先使用 amdgpu 的 sysfs 计数器，Intel i915 / xe 等驱动可通过 DRM fdinfo 估算最忙引擎。只统计有权限读取的客户端，因此可能偏低 |
| macOS | 支持 Intel 和 Apple Silicon。系统提供的 CPU 参考频率可能为标称值或最高档位。温度取自可用的 SMC 或 HID 传感器。通过 AppleSMC 读取实际风扇转速，多风扇取最高值 | 通过 Metal 和 IOKit 匹配 Apple、Intel、AMD 等设备，读取驱动公开的指标。统一内存只显示可用的 GPU 用量，不将全部系统内存当作固定显存容量 |

- 磁盘读写按物理设备汇总。Linux 通过 `/proc/diskstats` 和 `/sys/block` 排除分区和重复的虚拟设备，macOS 读取 IOBlockStorageDriver。容量按本地磁盘或挂载点展示。
- Windows 通过系统存储温度属性或 NVMe SMART 健康日志读取磁盘温度，每 20 秒刷新一次。Linux 通过 hwmon 获取能够关联到物理控制器的 NVMe 卷温度。温度显示在对应的磁盘名称旁。
- 下载和上传按网络接口计算增量。Linux 读取有对应设备的接口，macOS 读取 `en*` 和 `pdp_ip*`，避免重复计入回环和 VPN 流量。新接入的设备需两次采样后才有速率。
- “—” 表示设备、驱动、权限或当前采样不足以提供可靠数据。集显通常没有独立风扇。风扇停转并有反馈时显示 `0 RPM`，控制百分比不会换算成转速。CPU 封装功耗可能包含集显功耗，不能直接相加。
- Windows 的“传感器”列表包括各逻辑处理器的实时频率和占用率，以及可用的 RAPL 功耗计数器。Linux 还会读取 hwmon 的温度、转速、电压和电流等通道，macOS 会列出系统提供的温度传感器。
- Windows 支持读取正在运行的 HWiNFO、Core Temp、LibreHardwareMonitor 和 OpenHardwareMonitor，以及提供 IPMI 或 Dell DCIM 数值传感器的 WMI 服务。LitePulse 不会自动安装驱动。HWiNFO 需在“设置 → 常规/用户界面”中启用 **Shared Memory Support**，保持传感器运行。免费版可能需要定期重新勾选。WMI 硬件列表约每 30 秒重新检测一次。
- CPU 温度优先使用封装或芯片温度，缺失时尝试核心和主板的 CPU 测温通道。Intel 核显可通过 CPU 下的 GT Cores 获取图形单元温度。固件未标明归属的热区、风扇目标值和控制百分比不会用作 CPU 温度或实际转速。
- 游戏帧率和帧时间只在 Windows 上读取 RTSS 监控的前台应用。
- NVIDIA 监控按需动态加载驱动的 NVML 库。其他显卡无需安装 NVIDIA 软件。Linux 设备名称可借助系统的 `pci.ids` 识别。

### 实现参考

- [sysinfo](https://github.com/GuillaumeGomez/sysinfo) 和 [Linux DRM 使用率统计文档](https://docs.kernel.org/gpu/drm-usage-stats.html)
- [Intel Graphics Control Library](https://github.com/intel/drivers.gpu.control-library)、[AMD Display Library](https://github.com/GPUOpen-LibrariesAndSDKs/display-library) 与 [Core Temp 共享内存](https://www.alcpu.com/CoreTemp/developers.html)
- [NVIDIA NVML](https://docs.nvidia.com/deploy/nvml-api/) 和 [nvtop](https://github.com/Syllo/nvtop) 的多厂商显卡指标
- [LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) 的传感器命名与 [Fastfetch](https://github.com/fastfetch-cli/fastfetch) 的 macOS 设备检测

## 代码位置

| 路径 | 用途 |
| --- | --- |
| `src/main.rs`、`src/modules.rs`、`src/design/` | 应用入口、模块、仪表盘和交互 |
| `src/desktop.rs`、`src/desktop/` | 共用布局和配置，各系统的窗口控制 |
| `src/stats.rs` | 后台采样、历史曲线、速率计算和显卡选择 |
| `src/stats/windows.rs`、`gpu.rs`、`pdh.rs`、`performance.rs` | Windows 性能计数器、处理器、磁盘和显卡 |
| `src/stats/hwinfo.rs`、`sensors.rs`、`coretemp.rs`、`frames.rs` | Windows 可选传感器和 RTSS |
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

仅在推送新的正式版或预发布版标签时，[GitHub Actions](https://github.com/ptsfdtz/LitePulse/actions/workflows/ci.yml) 才会分别在 Windows x64、Linux x64、macOS Apple Silicon 和 macOS Intel 上运行原生测试并构建程序。所有平台构建成功且校验通过后，工作流自动发布到 GitHub Releases。普通分支推送和 PR 不会触发工作流。

### 维护者发布步骤

1. 按上表确定版本号。发布大版本时，在文档中列出不兼容变更、受影响的用户、迁移步骤和回退方法，并在发布说明中注明。
2. 修改根目录 `Cargo.toml` 中的 `[package].version`（例如 `2.4.0`），运行 `cargo check` 同步 `Cargo.lock`。检查差异后，将这两个文件随本次改动一起提交到 `master`。
3. 在要发布的提交上创建并推送与 `Cargo.toml` 版本号一致的标签。以下以发布 `2.4.0` 为例。

```powershell
git tag v2.4.0
git push origin v2.4.0
```

发布成功后，在 [Releases](https://github.com/ptsfdtz/LitePulse/releases) 核对自动生成的发布说明、四个平台的程序或压缩包以及各自的 SHA-256 校验文件。

- 正式版标签（如 `v2.4.0` 或 `2.4.0`）会更新 Latest 和固定下载链接。工作流不会比较版本大小，补发旧版本也会改变 Latest。
- 预发布标签（如 `v3.0.0-rc.1`）适合先验证大版本迁移，不会改变正式版下载链接。验证通过后，按正式版流程发布 `v3.0.0`。
