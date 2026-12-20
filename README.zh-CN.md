<p align="center">
  <img src=".github/assets/icon.png" alt="卓爱桥图标" width="120">
</p>

<h1 align="center">卓爱桥 DroidBridge</h1>

<p align="center">
  <b>运行在手机上的 Android MCP 服务器。</b><br>
  在任何地方连接 Claude、Gemini、ChatGPT 等智能体，让它们操作你的手机，<br>
  并在手机本机运行定时自动化——不需要电脑，不需要 ADB。
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
  <img alt="Android 13–17" src="https://img.shields.io/badge/Android-13%E2%80%9317-3DDC84">
  <img alt="arm64-v8a, x86_64" src="https://img.shields.io/badge/ABI-arm64--v8a%20%7C%20x86__64-lightgrey">
  <img alt="MCP 2026-07-28" src="https://img.shields.io/badge/MCP-2026--07--28-8A2BE2">
  <a href="https://github.com/zephyr7030/DroidBridge/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/zephyr7030/DroidBridge"></a>
  <a href="https://github.com/zephyr7030/DroidBridge/releases"><img alt="下载量" src="https://img.shields.io/github/downloads/zephyr7030/DroidBridge/total?label=%E4%B8%8B%E8%BD%BD%E9%87%8F"></a>
  <a href="https://t.me/anDroidBridge"><img alt="Telegram 群组" src="https://img.shields.io/badge/Telegram-%E4%BA%A4%E6%B5%81%E7%BE%A4-26A5E4?logo=telegram&logoColor=white"></a>
  <a href="https://ko-fi.com/zephyr7030"><img alt="在 Ko-fi 上支持" src="https://img.shields.io/badge/Ko--fi-%E6%94%AF%E6%8C%81-FF5E5B?logo=kofi&logoColor=white"></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <b>简体中文</b>
</p>

<p align="center">
  <img src=".github/assets/poster-zh.png" alt="卓爱桥：让 AI 真的在你手机上操作" width="800">
</p>

## 为什么选卓爱桥

- **任何智能体，在哪都能连。** Claude、Gemini、Antigravity 等智能体通过内置 Tailscale（无需自有域名）、
  Cloudflare 隧道（Root 版已内置）或你自己的 HTTPS 隧道连接，每个都在手机上用一次性配对码授权。ChatGPT 走 OpenAI 官方安全隧道，
  不开放端口，中间没有我们自己的中转。
- **手机照样归你用。** 有 Shizuku 或 Root 时，智能体在第二屏幕上干活，你继续用自己的屏幕。小窗实时显示它在做什么，随时可以终止或接手。
- **运行在手机上。** MCP 服务器和它驱动的一切都在设备里。只有想用电脑上的智能体时才需要电脑和 ADB。
- **比对话更持久的自动化。** 说一次，手机就按计划或事件一直做下去；Root 版由开机自启、不依赖任何 App 的后端执行。
- **权限恰好等于你授予的。** 没有额外的远程权限层，没有统计数据，开源（Apache-2.0）。

| 在第二屏幕上操作 | 一条命令做完 |
|:---:|:---:|
| <img src=".github/assets/demo/zh/second-screen.gif" alt="Gemini 在小窗里操作时钟应用加闹钟，对话照常显示" width="270"> | <img src=".github/assets/demo/zh/command.gif" alt="Gemini 用一条命令加好同一个闹钟" width="270"> |
| 让 Gemini 用视觉操作：它在小窗里打开时钟，加好 7:30 的闹钟，对话一直在眼前。 | 让它自己选办法：不打开任何应用，闹钟直接加好。 |

<p align="center"><sub>同一台手机上的 Gemini，原速播放，只剪短了较长的等待。</sub></p>

## 连接方式

三种连接方式并列：

| 连接方式 | 适用于 | 如何到达手机 |
|---|---|---|
| **ChatGPT 官方隧道** | 网页版 ChatGPT（开发者模式） | OpenAI 官方安全隧道（Secure MCP Tunnel）。手机通过 HTTPS 主动向 OpenAI 取任务，不开放端口，也不需要公网地址。 |
| **本地 MCP** | 同一台手机上的智能体，或通过 `adb forward` 连接的电脑 | `127.0.0.1:8765/mcp`（Root 版为 8766 端口）上的 Streamable HTTP，使用 Bearer 令牌。 |
| **远程连接** | Claude、Gemini、Antigravity、Claude Code、Codex 等通过 HTTPS 地址和 OAuth 连接的智能体 | 内置 Tailscale（**公网 Funnel** 无需自有域名自动提供 `https://<设备>.<tailnet>.ts.net/mcp`，或**仅 Tailnet** 内网访问，不占用系统 VPN 槽位）；Root 版还内置 **Cloudflare 隧道**，用自有域名；也可使用你自己的外部 HTTPS 隧道。每个智能体用一次性配对码授权一次（OAuth 2.1），获得可单独吊销的令牌。 |

## 智能体能做什么

| 工具 | 覆盖范围 |
|---|---|
| `context` | 卓爱桥状态和能力、工具目录、最新正式版本，以及用于反馈问题的 App 故障记录（`diagnostics`） |
| `visual` | 观察屏幕（截图和界面层级）、点击、长按、滑动、输入文字、按键和组合键，可逐个做，也可一次发最多 30 步；在第二屏幕上操作，并能把应用交给你；输入可绑定到所观察的应用，并可用租约独占屏幕输入 |
| `android` | 查看应用、启动应用和 Intent、剪贴板、通知 |
| `filesystem` | 查看、读取、写入、编辑、移动、删除、ZIP 打包解包、下载文件 |
| `command` | 以应用或 Shell（Shizuku）身份运行命令；Root 版以 Root 身份运行 |
| `network` | DNS、TCP、TLS 诊断；抓包和注入流量（Root 版） |
| `automation` | 创建、修改、启用、删除和运行自动化（见下） |
| `task_control` | 列出、查看、取消后台任务 |

每个工具都带有 MCP 安全标注（`readOnlyHint`、`destructiveHint`、`openWorldHint`），ChatGPT 等客户端会在执行改动类操作前请你确认。

## 不依赖 AI 在线的自动化

对智能体说一次，手机就会一直做下去。自动化保存在设备上，运行时不需要智能体、电脑或打开的对话。

| | 可以搭建的内容 |
|---|---|
| **触发** | 某个时间点 · 每 N 分钟（1 分钟到 30 天）· 日历规则（RRULE，带时区）· 事件（`runtime.ready`、`network.default_changed`） |
| **步骤** | 调用工具动作（`visual` 的 interact 和 element，`android` 的启动与剪贴板，`filesystem` 的管理与下载，`command` 运行，`network` 诊断）· 顺序 · 按已保存状态、触发数据或上一步结果做条件分支 · 重复 · 延时 · 设置状态 · 每一步可选择失败时是否中止 |
| **控件步骤** | 在运行时按文字、描述或资源 ID 找到控件，再点击、长按或输入，所以保存的自动化不会持有过期引用 |
| **运行** | 每次最长一小时；状态在多次运行之间保留；每次运行都是一个可列出、查看、取消的任务 |
| **Root 版** | 后端开机自启，不依赖任何 App，为到点的运行设置唤醒闹钟，步骤可以用 Root 身份执行（Shell 命令） |

智能体用 `automation` → `save` 保存一个：

```json
{
  "name": "Morning check",
  "enabled": true,
  "trigger": {
    "type": "rrule",
    "rrule": "DTSTART:20261014T080000\nRRULE:FREQ=DAILY",
    "timezone": "Asia/Shanghai"
  },
  "action": {
    "type": "sequence",
    "children": [
      {"type": "call", "tool": "android", "action": "launch",
       "args": {"operation": "package", "package_name": "com.android.settings"}},
      {"type": "delay", "duration_ms": 3000},
      {"type": "call", "tool": "visual", "action": "element",
       "args": {"operation": "tap", "by": "text", "value": "Network & internet"}}
    ]
  }
}
```
## 选择版本

卓爱桥有两个版本：

- **卓爱桥** 是一个自己完成所有工作的 App。普通手机就能用，[Shizuku](https://shizuku.rikka.app/) 运行时还能获得 Shell 身份。
- **Root 版** 是一个 Root 模块。它的后端以 Root 身份独立运行，开机自启，不受任何 App 状态影响。安装模块时会一并安装
  **DroidBridge Root** App，用于查看后端状态和修改设置，本身不承担运行。

两个版本可以装在同一台手机上：卓爱桥的本地 MCP 使用 8765 端口，Root 版使用 8766 端口。

| | 卓爱桥 | 卓爱桥 + Shizuku | Root 版（Magisk / KernelSU / APatch） |
|---|---|---|---|
| 看屏幕 / 点击 / 输入 | 无障碍服务 | ✓（输入：仅 ASCII¹） | ✓ |
| 截屏 | 屏幕捕获授权 | ✓ | ✓ |
| 第二屏幕 | — | ✓ | ✓ |
| 通知 | 通知使用权 | 通知使用权 | ✓ |
| Shell 命令 | 应用身份 | 应用和 Shell 身份（Shizuku 以 Root 启动时为 Root） | Root 身份 |
| 抓包 / 注入 | — | — | ✓ |
| 后台保活 | 电池与自启动设置 | 保持到下次重启 | 独立运行，重启后自动恢复 |

¹ 通过 Shizuku 时，中文、Emoji 等非 ASCII 文字需要无障碍服务。

卓爱桥的 **执行环境与权限** 页会逐项引导：每一项都有直达对应系统设置的按钮，已被 Shizuku 覆盖的项目会自动隐藏。

## 系统要求

- Android 13 到 17，**arm64-v8a** 设备（模拟器与 ChromeOS 可使用独立的 **x86_64** APK）；Root 版仅支持 arm64-v8a。
- 连接 ChatGPT：需要支持网页开发者模式的套餐（Plus 及以上），以及在 OpenAI 平台创建的安全隧道和 Runtime API Key。
- 连接 Claude、Gemini 等远程智能体：需要一个免费的 Tailscale 账号；或 Cloudflare 账号和自有域名（Root 版）；或你自己的 HTTPS 隧道。
- 可选：[Shizuku](https://shizuku.rikka.app/)，以及 [Magisk](https://github.com/topjohnwu/Magisk)、[KernelSU](https://github.com/tiann/KernelSU) 或 [APatch](https://github.com/bmax121/APatch)，用于 Root 版。

## 安装

**卓爱桥**

1. 在[最新版本](https://github.com/zephyr7030/DroidBridge/releases/latest)（标签 `apk-v<版本>`）按设备架构下载并安装：ARM64 手机下载 `droidbridge-<版本>-arm64-v8a.apk`，x86_64 设备或模拟器下载 `droidbridge-<版本>-x86_64.apk`。
2. 打开卓爱桥，首次启动引导会让你选择智能体类型，并逐项完成权限设置。

版本附带 `SHA256SUMS.txt` 和按架构区分的签名更新清单（arm64-v8a 用 `release.json`，x86_64 用 `release-x86_64.json`），App 的 **更新** 页会用签名校验自身更新，并下载与当前安装架构一致的安装包。

**Root 版**

1. 在最新的 [`magisk-v` 版本](https://github.com/zephyr7030/DroidBridge/releases?q=magisk-v&expanded=true)中下载 `droidbridge-magisk-<版本>.zip`。
2. 在 Magisk、KernelSU 或 APatch 中安装模块，安装时会一并安装 DroidBridge Root App。
3. 重启手机，然后打开 DroidBridge Root。

模块更新由你的 Root 管理器提供。

## 连接 ChatGPT

1. 在 [OpenAI 平台](https://platform.openai.com/settings/organization/tunnels) 创建安全隧道，并创建一个可使用该隧道的 [API Key](https://platform.openai.com/api-keys)。
2. 在 App 中打开 **智能体连接 → ChatGPT 官方隧道**，粘贴 Tunnel ID 和 Key，打开隧道。Key 之后不再显示：卓爱桥用 Android Keystore 加密保存，Root 版保存为仅 Root 可读。
3. 在电脑浏览器打开 [ChatGPT 安全设置](https://chatgpt.com/settings/security)，开启 **开发者模式**（对 Plus 账号仍在灰度测试）。
   再在 [ChatGPT 插件页](https://chatgpt.com/plugins) 点 **添加 → 创建 MCP 应用**，用你的隧道连接，认证选 **无**。App 页面上有这两个页面的链接。
4. 让 ChatGPT 使用卓爱桥，第一次调用会显示在 App 里。

## 连接 Claude、Gemini 等远程智能体

**卓爱桥**与 **Root 版**均支持远程访问，且无需开启**本地 MCP**。

**方式一：内置 Tailscale（推荐，无需自有域名或安装 Tailscale App）：**

1. 打开 **智能体连接 → 远程连接**，云端智能体（如 Claude、Gemini、Antigravity）选择 **内置 Tailscale · 公网 Funnel**，仅限同一 Tailnet 内的智能体选择 **仅 Tailnet 内网**。内置节点在用户空间运行，不占用 Android 的 VPN 槽位。
2. 点 **保存并启动 Tailscale**，登录 Tailscale 账号；如提示未启用 Funnel，按引导一键启用即可。
3. **第 1 步 · 添加到智能体**：在页面上选你的智能体（Claude、Gemini、Antigravity、Claude Code、Codex 或其他），页面会告诉你在该智能体里从哪里添加，并给出要复制的内容：连接器地址（`https://<设备>.<tailnet>.ts.net/mcp`），Claude Code 和 Codex 则是终端命令。Gemini 须在电脑浏览器的网页版里添加，或把手机浏览器标识（UA）设为桌面标识。
4. **第 2 步 · 在授权页输入配对码**：智能体打开授权页时，在手机点 **获取配对码**，输入一次性 6 位配对码（10 分钟内有效）。

Funnel 的流量要经过 Tailscale 的中继服务器才能到达手机。如果手机到这些服务器很慢（例如在中国大陆，我们实测经东京中继每次 TLS 握手需要 3 到 19 秒），智能体可能一直显示"正在连接"甚至超时。遇到这种情况请改用方式二或方式三。

**方式二：Cloudflare 隧道（仅 Root 版，需要自有域名）：**

模块自带 Cloudflare 官方的 `cloudflared`，手机上无需另外安装。

1. 打开 **智能体连接 → 远程连接**，选择 **Cloudflare 隧道**，点 **打开 Cloudflare 隧道页** 新建一条隧道，复制页面给出的整条安装命令，不用执行。
2. 回到 App 点 **从剪贴板粘贴**，令牌会自动取出；再填你在 Cloudflare 上的域名并保存。
3. 按页面提示在 Cloudflare 里添加路由，然后按上面第 3、4 步添加到智能体并配对。

**方式三：自定义外部隧道：**

1. 用你自己的 HTTPS 地址接到手机（例如反向代理，或在自有域名上自行运行 [Cloudflare Tunnel](https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/)），服务地址填 `http://127.0.0.1:8765`（Root 版为 `8766`），不要改写 `Host` 头。
2. 打开 **智能体连接 → 远程连接**，选择 **自定义外部隧道**，填入公网 HTTPS 地址（例如 `https://phone.example.com`）并保存。
3. 在智能体里添加连接器地址（`https://phone.example.com/mcp`），再按上面第 3、4 步用 **获取配对码** 完成配对。

已授权的智能体会列在这个页面上，显示最近一次调用，每个都可以单独吊销。配对码为单次有效（10 分钟过期），连续输错 5 次自动作废。

## 连接本地智能体

1. 在 App 中打开 **智能体连接 → 本地 MCP** 并打开它。
2. 点 **复制安装提示词**，粘贴给你的智能体（Codex、Claude Code、opencode 等）。智能体会在电脑上自己转发端口、把服务加进它自己的 MCP 配置并检查连接。提示词里包含访问令牌。带占位符的同一份提示词见 [AGENT-SETUP.md](AGENT-SETUP.md)。

如果想手动配置，复制令牌后：

1. 让 MCP 客户端连接 `http://127.0.0.1:8765/mcp`（Root 版为 `8766`），请求头 `Authorization: Bearer <令牌>`。端点使用 MCP 2026-07-28，同时兼容仍以 `initialize` 开始连接的客户端（2025-03-26、2025-06-18、2025-11-25）。从电脑连接时先转发端口，本机端口可以任选：

   ```bash
   adb forward tcp:8765 tcp:8765
   ```

   Claude Code：

   ```bash
   claude mcp add --transport http droidbridge http://127.0.0.1:8765/mcp --header "Authorization: Bearer <令牌>"
   ```

   Codex（令牌放在环境变量里）：

   ```bash
   codex mcp add droidbridge --url http://127.0.0.1:8765/mcp --bearer-token-env-var DROIDBRIDGE_TOKEN
   ```

## 截图

| 首页 | 执行环境与权限 | 智能体连接 | 设置 |
|---|---|---|---|
| <img src=".github/assets/screenshots/zh/home.png" width="200"> | <img src=".github/assets/screenshots/zh/capabilities.png" width="200"> | <img src=".github/assets/screenshots/zh/agents.png" width="200"> | <img src=".github/assets/screenshots/zh/settings.png" width="200"> |

## 安全与隐私

- 一切都在手机上运行。卓爱桥没有自己的服务器，也不上传任何统计数据。
- 智能体获得的权限**恰好**等于你在手机上授予的权限，没有额外的远程权限层可能配错。请只连接你信任的智能体。
- ChatGPT 隧道只通过 TLS 与 `api.openai.com` 通信，使用固定的 WebPKI 根证书库。
- 本地 MCP 只监听本机回环地址，必须携带令牌。
- 远程访问只服务你配置的地址（或内置 Tailscale 分配的主机名；内置节点运行在用户空间，不占用系统 VPN 槽位），那里不接受本地令牌；接入新智能体需在手机按需生成 10 分钟有效的一次性 6 位配对码，手机上只保存已签发令牌的哈希。访问令牌有效 1 小时，刷新令牌 30 天；同一个刷新令牌被用两次时，会吊销该智能体。
- 系统 `input` 命令无法输入的文字（例如中文、Emoji）会通过剪贴板粘贴：写入时标记为敏感内容，粘贴后恢复你原来的剪贴板。

发现安全问题请按 [SECURITY.md](SECURITY.md) 私下报告。

## 从源码构建

构建需要固定版本的工具链（JDK 17、Android SDK 37、NDK 29、Rust 1.98、Go 1.27.5），目前脚本面向 Windows + PowerShell 7：

```bash
./gradlew :standalone:assembleDebug :root-frontend:assembleDebugMagiskModule
```

具体版本、libpcap 步骤和工具链检查见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 交流

提问、反馈设备情况、获取版本更新：欢迎加入 [Telegram 群组](https://t.me/anDroidBridge)。
问题报告请优先提交到 [GitHub Issues](https://github.com/zephyr7030/DroidBridge/issues)。

## 鸣谢

感谢 **Mike**（[@mikex8593-ai](https://github.com/mikex8593-ai)）在 Pixel、折叠屏和 Chromebook 上耐心、详细的真机测试与反馈。
这些反馈促成了：过期请求记录导致存储不可写的修复、存储写入失败后任务一直运行的修复、对 MCP 并发名额问题的排查、
ChromeOS 所需的 x86_64 版本、更新失败诊断，以及更快的截图。

## 支持项目

卓爱桥由作者利用业余时间开发和维护。如果它对你有帮助，可以在 [Ko-fi](https://ko-fi.com/zephyr7030) 上支持。提交问题和设备报告同样很有帮助。

## 许可证

卓爱桥以 [Apache License 2.0](LICENSE) 授权。第三方组件及其许可证见 [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt)。

卓爱桥是独立项目，与 OpenAI、Anthropic、Google、Tailscale、Magisk、Shizuku 均无隶属或背书关系。文中产品名称归各自所有者所有。
