# padmate lite

**Windows 上的轻量 Xbox (XInput) 手柄 → 键盘映射器：Rust 运行时 + 原版 padmate 界面（WebView2）。**

[下载安装包](https://github.com/MizupiG/padmate-lite/releases/latest) · [致谢与来源](https://github.com/MizupiG/padmate-lite/blob/main/CREDITS.md) · [原版 padmate](https://github.com/wdcyxxycdw/padmate)

> [!IMPORTANT]
> **特别感谢原作者 [Cui Yuxuan（@wdcyxxycdw）](https://github.com/wdcyxxycdw)！**
> 
> 我在红薯上刷到了这个程序,下载下来后试了一下,哇噻!这也太牛*了,就是我发现后台占用有1个g那么大,我的电脑才16g内存,现在内存什么的也不便宜,然后我就去和dsh大谈三天整了个后台占用小的，带有我的想法的版本出来;我希望所有热爱画画的人都不会因设备条件受限而无法更好的创作。可能有一些bug我没测出来，甚至安装都可能有bug，希望能提供反馈，条件允许的话可以先拿ai修（只有这段话是我自己写的其他全都是dsh写的嘻嘻）
>
> padmate lite 的界面、图标、配置格式与许多设计都来自他创作的 **[padmate](https://github.com/wdcyxxycdw/padmate)**。没有原作者的作品，就没有这个项目。原版 padmate 功能更完整、设备支持更广；如果你需要脚本、宏、多手柄或更多手柄型号，请使用并支持原版。也请把 Star 送给原作者：<https://github.com/wdcyxxycdw/padmate>。

## 这是什么

padmate lite 是一个**非官方的社区衍生版本**，基于 padmate 1.2.0 的界面与设计，把运行时重写成了更轻的 Rust + Win32 原生程序：

- 映射引擎、XInput 输入、键鼠输出、径向菜单、托盘和窗口宿主都是 Rust 原生代码；
- 界面使用 padmate 的原版渲染层（`padmate-rs/ui/`，含“呼出轮盘快捷键”页面），由系统 WebView2 承载，不启动 Electron，也不用 three.js/WebGL；
- 兼容原版 padmate 的配置与数据格式，首次启动会把旧的 `%APPDATA%\padmate` 用户数据（配置、规则、轮盘、语言和 `profiles/` 等，不含浏览器缓存与日志）自动复制到安装目录，之后只读写安装目录里的数据。

**与 padmate lite 共存：** 不要同时运行 padmate 和 padmate lite，否则两边都会发送按键。请先退出其中一个。

**与上游的差别：** 目前只支持 XInput 手柄、单手柄；脚本执行、脚本/宏管理、自动下载并安装更新、延迟测试、overlay、多手柄、震动/LED 等尚未实现。需要这些功能时，请使用[原版 padmate](https://github.com/wdcyxxycdw/padmate)。

## 安装

1. 打开 [Releases](https://github.com/MizupiG/padmate-lite/releases/latest)，下载 `padmate-lite-0.2.28-setup.exe`。
   **无法访问 GitHub？** 可以试试第三方加速镜像：[线路 1](https://gh-proxy.com/https://github.com/MizupiG/padmate-lite/releases/latest/download/padmate-lite-0.2.28-setup.exe) · [线路 2](https://gh-proxy.org/https://github.com/MizupiG/padmate-lite/releases/latest/download/padmate-lite-0.2.28-setup.exe)。它们只是转发官方 Release 文件，可能失效或限速，不要在镜像页输入账号信息；下载后请核对 Release 附件中的 `SHA256SUMS.txt` 里记录的 SHA-256。
2. 双击运行。安装包目前没有代码签名，如果 Windows SmartScreen 阻止运行，请点“更多信息”→“仍要运行”。
3. 安装向导里可以修改安装位置。默认装到 `%LOCALAPPDATA%\Programs\padmate lite`，只安装给当前用户，不需要管理员权限；也可以选择其他文件夹（包括 `D:\` 这样的已有目录或根目录）。只会拒绝已有同名项目（本程序文件、`ui`、`docs` 等）的文件夹，避免覆盖已有内容。
4. 需要系统已有 **WebView2 Runtime**（Windows 11 通常自带）。

安装程序会结束正在运行的 `padmate-lite.exe`，复制程序文件，创建开始菜单/桌面快捷方式，登记“应用和功能”里的卸载项；如果之前开启过“登录时启动”，会把原来的自启动项改为新路径，并使用 `--tray` 参数让开机启动只驻留托盘。

**卸载：** 从开始菜单运行“卸载 padmate lite”。只删除本安装器放入的程序文件、快捷方式和卸载项，不会删除安装目录里的配置/用户数据（`profiles/`、`config.json`、`state.json`、`radial.json` 等），也不会动安装目录里其他文件。卸载后如果目录里还留有这些数据，可以自行备份或删除。

## 使用

1. 如果原版 padmate 或旧版 padmate lite 正在运行，先退出（托盘右键 → 退出）。
2. 从桌面/开始菜单启动 **padmate lite**，或者直接运行免安装目录里的 `padmate-lite.exe`。
3. 关闭窗口（点 X）只是隐藏到托盘；**最小化窗口会释放整个 WebView2 界面并回收内存**，映射继续工作；再打开窗口时界面自动重建。
4. 托盘图标右键：**打开窗口 / 退出**。
5. 数据保存在 `padmate-lite.exe` 所在的安装目录（`profiles\<id>\profile.json`、`config.json`、`state.json`、`radial.json` 等）。首次启动时如果这里有旧数据目录的数据，会从 `%APPDATA%\padmate` 复制过来；原来的 `%APPDATA%\padmate` 不会被删除。安装目录需要可写（默认的 `%LOCALAPPDATA%\Programs\padmate lite` 可写；不建议装到受保护的系统目录）。
6. 需要 `WebView2Loader.dll` 与 `ui/` 和 exe 放在同一目录。

## 界面与功能

左侧栏切换 **映射 / 配置 / 脚本 / 设置**。映射页是 2D 手柄图片 + 标签/引线，点击标签可编辑绑定。

- **按键映射**：键盘组合键、鼠标事件、`press` / `tap` / `hold`、层、`block`、`functionSet`；摇杆支持 standard / eightWay / fourWay / fourWayDiagonal / knob 五种模式，带死区、饱和、斜向、滞回。开启“按软件自动切换配置”时按“用于”规则选择配置，未匹配时使用默认配置（全局映射关闭则自动暂停）；不读取窗口标题。旧配置里的 `mouse` 摇杆模式会自动按 `fourWay` 处理。
- **快捷键录入**：普通映射的快捷键输入框点击后可直接按组合键（如 `Ctrl+Z`）录制，右侧“多键”按钮进入顺序录制：依次按下要连续触发的快捷键，每按一个就追加一步（`Enter` 也会作为一步记录，例如先按 `6` 再按 `Enter` 得到 `6 → Enter`）；可用“撤销/清空”修改，点“完成”保存、点“取消”放弃，录制中按住 `Esc` 1 秒取消。多于一个键时保存为 tap 模式的“按顺序发送”步骤，可继续编辑、增删。
- **全局映射开关（默认关闭）**：映射页右上角、“运行中/已暂停”和暂停按钮旁边有一个“全局映射”开关，保存在 `config.json` 的 `mappingEnabled`。它只在“按软件自动切换配置”开启时起作用：关闭时，没有匹配到“用于”规则的软件会显示默认配置并自动暂停映射（状态显示“已暂停”，不输出按键）；打开后，未匹配的软件也用默认配置继续映射，不再自动暂停。匹配到规则的软件始终使用对应配置。手动“暂停映射”按钮和系统焦点保护仍然生效；关闭“按软件自动切换配置”后所有软件使用当前选中的配置。新安装或旧配置没有 `mappingEnabled` 时一律从关闭开始。
- **只提示更新**：打开主界面时在后台查询 GitHub 的最新 Release；有新版本时弹出提示，可以选“以后再说”或“查看发布页”（在浏览器里打开发布页，由你手动下载安装）。设置 → 关于 里也有“检查更新”。自动检查失败不会打扰，手动检查失败会提示；**不会自动下载、安装或重启**，装新版本仍需手动运行 setup。检查使用系统 WinHTTP 设置，若网络需要代理自动认证，可能检查失败。
- **呼出轮盘快捷键**：映射页的“呼出轮盘”标签，左右摇杆各一张卡片。
  - 顶部 **“启用呼出轮盘”** 开关，默认开启；关闭后不打开径向菜单，功能键和两只摇杆都按普通映射处理。状态保存在 `radial.json` 的 `enabled`。
  - **每只摇杆的呼出方式互相独立**：每张卡片可以选“功能键呼出”“直接推呼出”或“不呼出”，分别保存在 `radial.json` 的 `leftMode` / `rightMode`（`function` / `direct` / `off`，默认都是 `function`）。
    - **功能键呼出**：按住功能键（Xbox 默认 Start，可在“设置 → 手柄”更改）再推这只摇杆；即使当前配置里还没填任何轮盘快捷键，也会显示一个空的轮盘（未设置的方向不触发，也不会回退到摇杆平时映射）。
    - **直接推呼出**：不用按功能键。推过这只摇杆的“方向触发幅度”后就会打开轮盘（此时不选中任何方向）；继续推到 **“触发快捷键幅度”** 滑杆（默认 80%，范围 30%–100%，保存在 `radial.json` 的 `leftDirectThreshold` / `rightDirectThreshold`）才算选中并**锁定方向**。锁定后往回松手也会保持选中，摇杆回到中间时一定触发所选项；没到触发幅度就松手才会取消且不触发。轮盘打开期间该侧摇杆接管普通映射，关闭后恢复；此时**按一下功能键会取消这个轮盘**，不触发方向，也不会触发功能键自身的普通绑定。这次按下不会打开功能键侧的轮盘；取消后要等这只摇杆回中并松开功能键，才能再次呼出。轮盘底部会显示“按 Start 取消”的提示（显示实际功能键名）。建议把这个幅度设得高于该摇杆的“方向触发幅度”，否则一打开就已经处于选中状态，没有取消的余地。如果这个配置里没有任何轮盘快捷键，直接推不生效，仍走普通映射。
    - **不呼出**：这只摇杆始终走普通映射，不会被功能键或直接推呼出轮盘（已填写的轮盘快捷键会保留，方便以后切回）。
    - 只要至少一侧设为“功能键呼出”，功能键只打开那些功能键侧的轮盘；其余情况功能键走普通映射。例外：直接推轮盘已经打开时，功能键优先用于取消它（见上），这次按下不打开功能键侧轮盘。早期版本里每只摇杆单独设置的长按呼出键已停用。
  - **轮盘材质** 可在“浅色磨砂”和“烟熏磨砂”之间切换，保存在 `radial.json` 的 `material`（`light` / `dark`，默认 `light`）；两种材质都去掉了外圈阴影。
  - 每个摇杆默认四个方向，设置斜向后扩展为八个方向（最多八个）。方向编辑区是一个可点击的圆盘：点击上/下/左/右（或斜向）扇区即可切换要编辑的方向；下方的“显示名称”可改名，“快捷键”输入框点击后直接按组合键录制，例如 `Ctrl+Z`、`Space`、`F13`，留空则不触发；要按顺序连续触发多个键，可点输入框右侧的“多键”按钮进入顺序录制：依次按下要连续触发的快捷键（例如先按 `6` 再按 `Enter`，`Enter` 也作为一步记录），可用“撤销/清空”修改，点“完成”保存，录制中按住 `Esc` 1 秒取消。点“+ 添加斜向快捷键”后圆盘会补上四个斜向扇区。
  - 推动一侧的摇杆选择方向，**摇杆回到中间时触发并关闭**（直接推呼出要先把摇杆推到“触发快捷键幅度”才算选中并锁定方向；锁定后松手回中必触发，没到就松手会取消；直接推轮盘打开时按功能键可直接取消且不触发）。只按住功能键不会触发。轮盘打开时该侧摇杆临时按方向处理（旋钮模式暂停，关闭后恢复）。
  - **左右摇杆各管各的**：例如只让左侧“直接推呼出”、右侧“不呼出”，则左侧直接推呼出轮盘，右侧始终走普通映射；若两边都设为“功能键呼出”，按住功能键会同时显示两个轮盘，它们各自选择、各自回中触发。若一侧直接推呼出的轮盘已经打开，另一侧的功能键轮盘不会在这次按下时打开，直到功能键松开再按。
  - 每个摇杆的 8 个方向在专属轮盘层 `__wheel_ls` / `__wheel_rs` 中写入 `block`，未设置的方向不会透传到平时绑定。
- **径向菜单（原生 GDI+ 悬浮窗）**：无外阴影的浅色或烟熏磨砂玻璃卡片，当前方向以图标同款的蓝紫渐变高亮；窗口置顶、鼠标穿透、不抢焦点，主窗口藏在托盘时也能弹出。材质/位置/大小/旋转在“呼出轮盘”页调整并即时保存（`radial.json` 的 `material`/`x`/`y`/`size` 等）。呼出轮盘页的选中态、位置预览和滑杆也统一为图标的蓝紫配色（“运行中”、连接状态和手柄 A 键仍保留语义绿色）。
- **实时的 Windows 亚克力背景**：轮盘背景改用系统原生的亚克力模糊，会跟随后面的窗口实时变化，不再自己截屏重算；因此性能开销很低，也不会有旧版实时刷新的 CPU 负担。卡片在 Windows 11 上由 DWM 按系统圆角裁剪（固定的系统圆角，非连续圆角）。“呼出轮盘”页的 **“面板透明度”** 滑杆可调整面板的通透程度（数值越高越透明；默认 69%，最高 92%，避免面板完全看不见），保存在 `radial.json` 的 `transparency`。原生模糊强度由系统决定，应用内不再提供模糊度设置。
- **开机自启动**：设置页的 **“登录时启动”** 开关（默认关闭）。开启时写入当前用户的 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 值 `padmate-lite`，命令为 `"<安装目录>\padmate-lite.exe" --tray`：登录后只驻留托盘，不弹出主窗口；点击托盘图标才打开窗口。不需要管理员权限，关闭即删除；旧版只写了路径的自启动项会在启动或覆盖安装时自动补上 `--tray`。
- **按软件自动切换配置**：配置页的“用于”旁点“添加软件”，支持三种方式：
  - **点选窗口…**：切到目标程序并点击它的窗口，读取当前前台程序的 exe；不读取窗口标题。
  - **从已安装的软件中选择…**：扫描当前用户和所有用户的开始菜单快捷方式，解析 `.lnk` 的可执行文件目标，并过滤系统组件、卸载程序、安装器等。
  - **浏览…**：用文件对话框选择本机 `.exe`，按文件名绑定。
  - 绑定保存在 `config.json` 的 `rules`（按 exe 名匹配配置）；只在“按软件自动切换配置”开启时生效。这个总开关默认关闭，需要时手动打开。
  - **未匹配时使用默认配置，是否输出由“全局映射”决定**：开启“按软件自动切换配置”后，当前前台软件没有命中任何“用于”规则（包括游戏）时，会切到**默认配置**（不会沿用上一个软件的配置，也不会弹出轮盘）。若右上角“全局映射”关闭，此时自动**暂停映射**；打开后则用默认配置继续输出。想临时暂停/恢复，用旁边的“暂停映射”按钮。需要所有软件共用一套映射时，关闭“按软件自动切换配置”并选择配置（例如“默认”配置）。
  - **查看 padmate 时保持指定软件的配置**：如果之前在前台的是某个指定软件（例如游戏），Alt-Tab 到 padmate 窗口后，顶部配置会继续优先使用最近那个指定软件的规则，不会因为点开 padmate 就切到默认配置或自动暂停。为避免把快捷键送进 padmate 自己的输入框，padmate 窗口有焦点时仍然不发送按键；切回指定软件后恢复输出。
- **导入原版配置**：在“配置”页点 **“导入原版配置…”**，可以选择原版 padmate 导出的 `.padmate` 文件，或直接选择原版的 `profile.json`。导入后会替换当前的**默认配置**（`profiles/default/profile.json`），替换前会弹窗确认；导入前会检查文件格式和大小（最多 4 MiB）。`.padmate` 里只读取 `profile/profile.json`，不导入脚本、宏、图片等其他文件；清单标记的格式版本高于 1 时会拒绝导入。

### 未实现 / 占位

- 脚本执行、脚本/宏管理（`script` 动作保留但不执行；脚本页是空壳）。
- 自动下载/安装更新（目前只有新版本提示和打开发布页）、延迟测试、overlay 开关、配置修复/备份导出、快捷提示单导出。
- SDL 多手柄、震动、LED、原始输入监视、Joy-Con 2、DualSense/DualShock/Switch 支持。
- 日志页已删除（日志入口不再显示）。

## 截图

![映射页：原版界面 + 2D 手柄图片（“平时 / 呼出轮盘”两个标签）](padmate-rs/docs/screenshot-keys.png)

![呼出轮盘页：按住功能键呼出，左右摇杆各四个主方向，可再加斜向；每个方向可设置快捷键和显示名称](padmate-rs/docs/screenshot-wheel.png)

![轮盘材质：浅色磨砂 / 烟熏磨砂可随时切换（图中选中烟熏磨砂）](padmate-rs/docs/screenshot-material.png)

![图标改色：之前（深蓝黑 + 薄荷绿）与现在（蓝紫渐变 + 白色手柄）](padmate-rs/docs/icon-before-after.png)

## 从源码构建

需要：

- Windows 10/11 x64；
- Rust stable 的 `x86_64-pc-windows-gnu` 工具链（默认 host 即可）；
- [Node.js](https://nodejs.org/)（仅用于把图标/版本信息写入 exe；可用 `PADMATE_NODE` 指定 `node.exe`）；
- MinGW binutils（`ld`、`dlltool`）。如果放在 `tools\mingw-binutils\mingw64\bin` 会被自动加入 PATH；否则请确保已在 PATH 中。仓库不重新分发这套 GPL 工具；
- NSIS 3.10：仓库自带的 `tools/nsis-portable/` 会被自动使用，也可把 `makensis` 放进 PATH。

```powershell
cd padmate-rs
$env:PADMATE_NODE = "C:\Program Files\nodejs\node.exe"
.\build-release.ps1
```

脚本会：

1. `cargo build --release --locked --bin padmate-web`；
2. 用 `padmate-rs/tools/icon-embed.cjs` 写入图标和版本信息；
3. 把 exe、`ui/`、`WebView2Loader.dll`（来自 `tools/`）、`README.md`、`LICENSE`、图标和文档复制到 `dist/`；
4. 调用 `tools/nsis-portable/.../makensis.exe` 生成 `dist/padmate-lite-0.2.28-setup.exe`。

说明：

- 如果仓库所在路径包含非 ASCII 字符，GNU `ld` 可能无法处理目标目录。可把 `CARGO_TARGET_DIR` 设为纯 ASCII 路径，例如 `$env:CARGO_TARGET_DIR = 'D:\padmate-rs-target'`；脚本会通过 `cargo metadata` 读取实际 target 目录。
- 仓库不提交 `.cargo/config.toml`；如需使用 crates.io 镜像或自定义 `target-dir`，请在自己的 `.cargo/config.toml` 中配置。
- 运行测试：`cargo test --lib`（77 项，覆盖键位解析、映射引擎、层/块、摇杆模式、每侧轮盘、顺序按键、磨砂材质、配置规则、数据迁移、导入和桌面集成等）。
- `padmate-rs/ui/` 是已构建好的前端产物；其源码在 `app/`（来自上游 padmate 的 `app/` 快照，MIT，已包含本项目的界面改动）。重新构建前端请参考 `app/package.json` 中的脚本，并把 renderer 的输出目录放到 `padmate-rs/ui/`；普通使用者不需要重新构建前端。

## 项目结构

| 路径 | 内容 |
|---|---|
| `padmate-rs/` | Rust 运行时、映射引擎、WebView2 宿主、径向菜单、托盘、安装测试等 |
| `padmate-rs/ui/` | 已构建的渲染层（来自 `app/`，被 WebView2 加载） |
| `padmate-rs/assets/` | 改色后的图标、手柄图片资源 |
| `padmate-rs/tools/` | 图标写入脚本及 `resedit` 依赖 |
| `app/` | 上游 padmate 的前端源码快照（MIT），含本项目界面修改 |
| `packaging/` | NSIS 安装器脚本 |
| `tools/` | NSIS 3.10、WebView2Loader，以及可选的本地 binutils 目录 |
| `dist/` | 构建输出（被 `.gitignore` 忽略；发布时由 GitHub Releases 提供） |

## Contributors / 贡献者

感谢每一位让 padmate lite 变得更好的人：

- **Cui Yuxuan（[@wdcyxxycdw](https://github.com/wdcyxxycdw)）** — 原版 padmate 的作者。本项目的界面、图标、设计语言和配置格式源自他的作品，详见[致谢与来源](https://github.com/MizupiG/padmate-lite/blob/main/CREDITS.md)。
- **MizupiG（[@MizupiG](https://github.com/MizupiG)）** — padmate lite 的维护者、构建与发布者。
- **DeepSeek Harness（AI 编码助手）** — 协助实现 Rust 运行时、修复问题，以及测试、文档和发布流程。

## 致谢

再一次，真心感谢 **[Cui Yuxuan（@wdcyxxycdw）](https://github.com/wdcyxxycdw)** 创作并开源了 padmate。这个项目的界面、图标、交互和配置格式都建立在他的工作之上；所有为 padmate lite 付出的努力，都应当首先归功于原版打下的基础。详细来源与许可见 [CREDITS.md](https://github.com/MizupiG/padmate-lite/blob/main/CREDITS.md)。

> **关于身份：** padmate lite 不是 padmate 官方发行版，与原作者没有隶属或背书关系。padmate lite 的问题请反馈到本仓库，不要打扰原项目；原版 padmate 的问题请反馈给[上游](https://github.com/wdcyxxycdw/padmate/issues)。

## License

MIT。原项目与 padmate lite 的版权声明见 [LICENSE](https://github.com/MizupiG/padmate-lite/blob/main/LICENSE)；上游原始许可证见 [LICENSE.padmate](https://github.com/MizupiG/padmate-lite/blob/main/LICENSE.padmate)。

---

## English

**padmate lite** is a lightweight, unofficial community rewrite of [padmate](https://github.com/wdcyxxycdw/padmate): a Windows gamepad-to-keyboard mapper with a Rust/Win32 runtime and the original padmate WebView2 interface.

**Huge thanks to the original author, [Cui Yuxuan (@wdcyxxycdw)](https://github.com/wdcyxxycdw)**, for creating and open-sourcing padmate. The interface, icon, configuration format, and interaction design come from his work. padmate lite is not an official release and is not affiliated with or endorsed by the original author. If you need the full feature set (scripts, macros, more controller types, multi-controller support), please use and support the original padmate project.

**Contributors:** **Cui Yuxuan (@wdcyxxycdw)** (original padmate author, whose work this project builds upon), **MizupiG** (padmate lite maintainer), and **DeepSeek Harness** (AI coding assistant: implementation, fixes, testing, documentation and release).
