<h1 align="center">卓爱桥 DroidBridge</h1>

<p align="center"><a href="README.md">English</a> · <b>简体中文</b></p>

<p align="center">
  <img src=".github/assets/poster-zh.png" alt="卓爱桥：让 AI 真的在你手机上操作" width="820">
</p>

<p align="center">
  <b>装在手机上的 MCP 服务器，让 ChatGPT、Gemini、Claude 等智能体直接操作你的安卓手机。</b><br>
  不需要电脑，不需要 ADB，开源免费。
</p>

<p align="center">
  <a href="https://github.com/zephyr7030/DroidBridge/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/zephyr7030/DroidBridge?label=%E6%9C%80%E6%96%B0%E7%89%88%E6%9C%AC"></a>
  <a href="https://github.com/zephyr7030/DroidBridge/releases"><img alt="下载量" src="https://img.shields.io/github/downloads/zephyr7030/DroidBridge/total?label=%E4%B8%8B%E8%BD%BD%E9%87%8F"></a>
  <img alt="Android 13–17" src="https://img.shields.io/badge/Android-13%E2%80%9317-3DDC84">
  <a href="LICENSE"><img alt="许可证 Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
  <a href="https://t.me/anDroidBridge"><img alt="Telegram 群组" src="https://img.shields.io/badge/Telegram-%E4%BA%A4%E6%B5%81%E7%BE%A4-26A5E4?logo=telegram&logoColor=white"></a>
</p>

<p align="center">
  <a href="#安装">安装</a> · <a href="#连接智能体">连接智能体</a> · <a href="#自动化">自动化</a> · <a href="#工具一览">工具一览</a> · <a href="#安全与隐私">安全与隐私</a>
</p>

## 看它怎么做

| 它在小窗里操作，你照常用手机 | 一条命令直接做完 |
|:---:|:---:|
| <img src=".github/assets/demo/zh/second-screen.gif" alt="Gemini 在小窗里操作时钟应用加闹钟，对话照常显示" width="300"> | <img src=".github/assets/demo/zh/command.gif" alt="Gemini 用一条命令加好同一个闹钟" width="300"> |
| 让 Gemini 用视觉操作：它在副屏上打开时钟，设好 7:30，写上标签。 | 让它自己选办法：不打开任何应用，闹钟就加好了。 |

<p align="center"><sub>手机上的 Gemini，原速播放，剪掉了部分等待。</sub></p>

## 能让它做什么

连接后，用平时说话的方式告诉智能体就行：

> 打开时钟，加一个 7:30 的闹钟，标签写"晨跑"。
>
> 妈妈刚发来消息，回她一句"晚上七点到家"。
>
> 把购物车从头到尾看一遍，算算一共多少钱。
>
> 收到带"取件码"的短信，就自动打开快递应用。
>
> 下载目录里哪些文件最占地方？列出来让我选着删。

- **手机照样归你用。** 智能体在副屏上干活（需要 Shizuku 或 Root），小窗显示是谁在操作、做到哪了。你可以随时终止、接手，或替它完成一步再交还。
- **随时停得下来。** 智能体操作主屏幕时，屏幕上有停止按钮，快速按三次音量减键也能停。它做过什么，都能在 **设置 → 操作记录** 里看到。
- **在哪都能连。** 出门在外，也能从网页或手机上的智能体连回这台手机。
- **说一次，一直做。** 自动化存在手机上，到点或收到通知时自己运行，不需要智能体在线。
- **权限由你定。** 智能体能做的，就是你在手机上授予的那些；每个远程智能体都要配对，随时可以吊销。

## 安装

需要 Android 13 到 17。先选一个版本：

| | 适合谁 | 下载 |
|---|---|---|
| **卓爱桥** | 没有 Root 的手机。装上 [Shizuku](https://shizuku.rikka.app/) 后可以使用副屏和 Shell 命令 | [最新版本](https://github.com/zephyr7030/DroidBridge/releases/latest)里的 `arm64-v8a.apk`；模拟器和 ChromeOS 用 `x86_64.apk` |
| **Root 版** | 已用 Magisk、KernelSU 或 APatch 取得 Root 的 arm64 手机。后台独立运行，开机自启 | 最新的 [`magisk-v` 版本](https://github.com/zephyr7030/DroidBridge/releases?q=magisk-v&expanded=true)里的 `droidbridge-magisk-<版本>.zip` |

- **卓爱桥：** 安装 APK 后打开。以后在 App 的 **更新** 页升级。
- **Root 版：** 在 Root 管理器里安装 ZIP，重启，再打开随模块装好的 **DroidBridge Root**。以后由 Root 管理器提示更新；从 0.8.5 起，更新通常无需重启。支持 init.rc 注入的 KernelSU 环境可以由 Android init 在 supervisor 退出时重启它；此模式下模块更新需要重启手机。其他 Root 环境继续使用原有保活方案。在 Root App 的诊断页面可查看实际使用的 Root 管理器及保活方式。

两个版本可以装在同一台手机上，互不影响。

### 第一次设置

1. **选连接方式。** 打开卓爱桥，点 **开始设置**，按你用的智能体选，见下方[连接智能体](#连接智能体)。
2. **开权限。** 每一项旁边都有按钮，直接打开对应的设置页。权限都是可选的，开了什么，智能体就能做什么。想用副屏，先装好并启动 Shizuku，再在这里授权。
3. **连上智能体。** 按页面给出的步骤添加连接。远程连接还要在授权页输入手机上的 6 位配对码。
4. **说第一句话。** 对智能体说"看看我手机现在的状态"。它答得上来，就设置好了。

Root 版不需要前两步：打开 **DroidBridge Root**，从 **智能体连接** 开始。

<details>
<summary><b>两个版本的能力对比</b></summary>

| | 卓爱桥 | 卓爱桥 + Shizuku | Root 版 |
|---|---|---|---|
| 看屏幕、点击 | 无障碍服务 | ✓ | ✓ |
| 截屏 | 需你同意屏幕捕获 | ✓ | ✓ |
| 输入文字 | 无障碍服务 | 副屏上任意文字；主屏幕上的中文和 Emoji 需要无障碍服务 | ✓ |
| 副屏和小窗 | — | ✓ | ✓ |
| 查看、回复通知 | 通知使用权 | 通知使用权 | ✓ |
| 命令 | 应用身份 | 应用或 Shell 身份 | Root 身份 |
| 抓包、注入流量 | — | — | ✓ |
| 内置 Cloudflare 隧道 | — | — | ✓ |
| 后台运行 | 需设置电池与自启动 | 保活到下次重启 | 独立运行，重启后自动恢复 |

App 里的 **执行环境与权限** 页会逐项告诉你还缺什么，并直接打开对应的设置页面。

</details>

## 连接智能体

在 App 里打开 **智能体连接**，按你用的智能体选：

| 你用的智能体 | 选这个 | 需要准备 |
|---|---|---|
| Gemini、Claude、Muse、Antigravity，以及不在手机旁边的 Claude Code、Codex | [远程连接](#远程连接) | 免费的 Tailscale 账号，或自有域名 |
| ChatGPT 客户端和 Dot | [ChatGPT（Dot）官方隧道](#chatgptdot官方隧道) | OpenAI API Key |
| 同一台手机上的智能体，或用数据线连着手机的电脑 | [本地 MCP](#本地-mcp) | 无 |

### 远程连接

先让手机有一个公网地址，三选一：

| 方式 | 特点 |
|---|---|
| **内置 Tailscale** | 最省事。不用买域名，不用装 Tailscale App，也不占用系统 VPN |
| **Cloudflare 隧道**（Root 版） | 用你自己的域名，`cloudflared` 已内置。在中国大陆实测响应比 Tailscale 快很多 |
| **自定义外部隧道** | 你已经有自己的 HTTPS 隧道或反向代理 |

<details>
<summary><b>用 Tailscale 开通</b></summary>

1. 进入 **远程连接**，选 **内置 Tailscale · 公网 Funnel**。如果智能体和手机在同一个 Tailscale 网络里，选 **仅 Tailnet 内网**。
2. 点 **保存并启动 Tailscale**，登录账号；提示启用 Funnel 时按引导开启。

手机会得到一个 `https://<设备>.<tailnet>.ts.net/mcp` 地址。Funnel 流量要经过 Tailscale 的中继，在中国大陆可能很慢，表现为智能体一直"正在连接"或超时，这时请换另外两种方式。

</details>

<details>
<summary><b>用 Cloudflare 隧道开通（Root 版）</b></summary>

需要一个已经接入 Cloudflare 的域名。

1. 进入 **远程连接**，选 **Cloudflare 隧道**，点 **打开 Cloudflare 隧道页**，新建一条隧道。系统任选一个，复制页面给出的整条安装命令，不用执行。
2. 回到 App 点 **从剪贴板粘贴**，令牌会自动取出。填上你的域名，保存。
3. 照着 App 列出的每一项，在 Cloudflare 里添加路由。

</details>

<details>
<summary><b>用你自己的隧道开通</b></summary>

1. 把你的 HTTPS 地址指向手机上的 `http://127.0.0.1:8765`（Root 版是 `8766`），不要改写 `Host` 请求头。
2. 进入 **远程连接**，选 **自定义外部隧道**，填入地址，例如 `https://phone.example.com`，保存。

</details>

有了地址，再把它加到智能体里：

1. 在 **远程连接** 页选你的智能体，页面会告诉你去哪里添加，并给出要复制的内容。
2. 智能体打开授权页时，在手机上点 **获取配对码**，把 6 位数字填进去。

> [!NOTE]
> Gemini 只能在网页版里添加连接，请用电脑浏览器，或把手机浏览器切换为桌面版网站。加好之后，手机上的 Gemini App 就能直接用。
>
> Muse 如要求填写 Client ID，可填任意英文字母或数字，例如 `1`。

已授权的智能体会列在同一页，可以改名，也可以随时吊销。

### ChatGPT（Dot）官方隧道

手机主动向 OpenAI 取任务，不开放端口，也不需要公网地址。

<details>
<summary><b>开通步骤</b></summary>

1. 在 [OpenAI 平台](https://platform.openai.com/settings/organization/tunnels)创建一条安全隧道（Secure MCP Tunnel），再创建一个能使用它的 [API Key](https://platform.openai.com/api-keys)。
2. 在 App 里打开 **ChatGPT（Dot）官方隧道**，填入 Tunnel ID 和 Key，打开开关。
3. 用电脑浏览器打开 [ChatGPT 插件页](https://chatgpt.com/plugins)，点 **添加 → 添加自定义 MCP 服务器**。连接选你的隧道，认证选无需认证，创建为插件并安装。
4. 新建对话，输入 `@` 选择这个插件。

</details>

### 本地 MCP

1. 打开 **本地 MCP**，点 **复制安装提示词**。
2. 粘贴给你的智能体（Codex、Claude Code、opencode 等），它会自己完成配置并检查连接。

提示词里包含访问令牌，请像密码一样保管。

<details>
<summary><b>手动配置</b></summary>

地址是 `http://127.0.0.1:8765/mcp`（Root 版是 `8766`），请求头带 `Authorization: Bearer <令牌>`。从电脑连接时先转发端口：

```bash
adb forward tcp:8765 tcp:8765
```

Claude Code：

```bash
claude mcp add --transport http droidbridge http://127.0.0.1:8765/mcp --header "Authorization: Bearer <令牌>"
```

Codex（令牌放在环境变量 `DROIDBRIDGE_TOKEN` 里）：

```bash
codex mcp add droidbridge --url http://127.0.0.1:8765/mcp --bearer-token-env-var DROIDBRIDGE_TOKEN
```

端点使用 MCP 2026-07-28，也兼容以 `initialize` 开始连接的 2025-03-26、2025-06-18 和 2025-11-25 版客户端。安装提示词的模板见 [AGENT-SETUP.md](AGENT-SETUP.md)。

</details>

### 自定义端口

默认端口是 `8765`（Root 版是 `8766`），可在 **设置 → 端口** 修改，保存后所有连接会自动重启。各连接方式需要做的事：

| 连接方式 | 修改端口后 |
|---|---|
| 内置 Tailscale、ChatGPT（Dot）官方隧道 | 不受影响 |
| Cloudflare 隧道 | 在 Cloudflare 把该路由的服务 URL 改为 `http://127.0.0.1:<新端口>` |
| 自定义外部隧道 | 把隧道指向 `http://127.0.0.1:<新端口>` |
| 本地 MCP | 智能体改用新地址，或重新复制安装提示词给它 |

### 常见错误

远程连接失败时，先看 App 的 **远程连接** 页，那里会显示最近一次授权失败的原因。

| 现象 | 原因和处理 |
|---|---|
| “未知的客户端 / Unknown client” | 0.9.5 及更早的版本只接受卓爱桥自己签发的 Client ID。请升级到 0.9.6 或更高版本，之后智能体要求填写时可填任意英文字母或数字，例如 `1` |
| 403，并带有 `error 1010` | Cloudflare 会拒绝部分程序的默认标识，例如 Python 的 `urllib`，请求没有到达手机。请让智能体发送自定义的 `User-Agent`，例如 `DroidBridge-Connector/1.0`。如果智能体做不到，可在 Cloudflare 的 **Security → Settings** 关闭 **Browser integrity check**，这会对整个域名生效 |
| 使用自己的隧道时返回 403，没有上面的编号 | 隧道改写了 `Host` 请求头，请保持原样 |
| 登录前返回 401 | 正常现象，智能体需要打开授权页完成配对 |
| 502、503 或 530 | 隧道正常但卓爱桥没有运行，或手机不在线，或修改端口后没有更新 Cloudflare 或外部隧道的指向。0.9.6 及更早的版本还可能在隧道断开后未能察觉，请升级，或关闭远程连接后重新开启。请打开卓爱桥，确认远程连接已开启，一分钟后重试 |
| Muse 在配对后提示“我们无法完成此应用的连接” | 打开授权页的浏览器和 Muse App 登录的不是同一个 Muse 账号。请改用同一个账号，再重新连接 |
| “授权已过期”，或配对码被拒绝 | 授权页和配对码的有效期都是 10 分钟，输错 5 次配对码也会作废。请从智能体重新发起连接，并获取新的配对码 |
| `invalid_target` | 智能体使用的还是旧地址，请用 App 当前显示的地址重新添加 |
| 以前能用，现在要求重新登录 | 授权被吊销，或超过 30 天未使用。请重新配对 |

## 自动化

让智能体建一次，手机就会照着做下去。运行时不需要智能体、电脑或打开的对话。

- **什么时候运行：** 某个时间点、每隔一段时间（1 分钟到 30 天）、日历规则，收到某个应用的通知时，网络切换或卓爱桥启动时，或者仅在你手动运行时。
- **能做什么：** 打开应用和网址、点击和输入、发送通知、整理和下载文件、运行命令、检查网络，并支持条件、重复和等待。
- **看得见：** 每次运行都会出现在首页的“最近操作”里，可以查看，也可以取消；失败时会指出是哪一步、什么原因。

Root 版的自动化不依赖 App，重启后照常运行，还会在到点时唤醒手机系统。

<details>
<summary><b>示例：每天早上 8 点打开设置里的"网络和互联网"</b></summary>

这是智能体用 `automation` 的 `save` 保存的内容，你不需要自己写：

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

`element` 在运行时才按文字、描述或资源 ID 找控件，所以界面位置变了也能找到。每次运行最长一小时。

</details>

## 工具一览

| 工具 | 智能体用它做什么 |
|---|---|
| `visual` | 看屏幕、点击、连点、滑动、拖动、双指缩放和旋转、输入、按键，一次最多 30 步；把长列表一次读完；使用副屏，把应用交给你 |
| `android` | 查找、打开和安装应用（支持 `.apk`、`.xapk`、`.apks`、`.apkm`），读写剪贴板，查看和回复通知，向你发送通知 |
| `filesystem` | 查看、读写、移动、删除、打包和下载文件 |
| `command` | 运行命令 |
| `network` | 诊断 DNS、TCP 和 TLS；Root 版还能抓包和注入流量 |
| `automation` | 创建和管理自动化 |
| `task_control` | 跟进和取消后台任务 |
| `context` | 查看卓爱桥的状态、可用能力和故障记录 |

每个工具都标明了是否只读、是否会改动数据，ChatGPT 等客户端会据此在执行前请你确认。

## 使用前须知

- 手机息屏时，副屏会暂停；卓爱桥不会自己点亮屏幕。闲置 2 分钟后，副屏自动关闭。
- Android 13 的副屏为实验性支持：智能体操作副屏时可能会收起你正在使用的键盘；Android 14 及以上没有这个问题。
- 你正在前台使用的应用，智能体不能拿走；后台打开的应用可以借用，用完归还。
- 系统设置和支付等页面会隐藏悬浮小窗，这是安卓的保护，卓爱桥不会绕过。
- Shizuku 在手机重启后可能需要重新启动。
- 不同厂商的系统行为可能不同，遇到问题请[告诉我们](https://github.com/zephyr7030/DroidBridge/issues)。

## 界面截图

| 首页 | 执行环境与权限 | 智能体连接 | 设置 |
|:---:|:---:|:---:|:---:|
| <img src=".github/assets/screenshots/zh/home.png" alt="首页" width="200"> | <img src=".github/assets/screenshots/zh/capabilities.png" alt="执行环境与权限页" width="200"> | <img src=".github/assets/screenshots/zh/agents.png" alt="智能体连接页" width="200"> | <img src=".github/assets/screenshots/zh/settings.png" alt="设置页" width="200"> |

## 安全与隐私

> [!IMPORTANT]
> 已连接的智能体可以使用你在手机上授予卓爱桥的全部权限。请只连接你信任的智能体。

- **没有中间服务器。** 我们没有自己的服务器，也不收集任何使用数据。
- **远程智能体逐个授权。** 配对码由你在手机上生成，只能用一次，10 分钟内有效，输错 5 次作废。手机只保存令牌的哈希值。
- **本地 MCP 只对本机开放，** 并且必须带令牌。远程地址不接受这个令牌。
- **密钥加密保存。** ChatGPT 隧道的 Key 由 Android Keystore 加密；Root 版的密钥文件只有 Root 能读。
- **操作记录只保存在手机上。** 保留最近 500 次调用的命令原文、文件路径和应用，不包含命令输出、输入的文字和屏幕内容。命令中可能带有你交给智能体的密码，可在 **设置 → 操作记录** 中清除。
- **更新经过签名。** App 会先验证签名再安装更新，每个版本都附有 `SHA256SUMS.txt`。

发现安全问题，请按 [SECURITY.md](SECURITY.md) 私下报告。

## 参与和支持

- **交流：** [Telegram 群组](https://t.me/anDroidBridge)
- **反馈问题：** [GitHub Issues](https://github.com/zephyr7030/DroidBridge/issues)
- **从源码构建：** 见 [CONTRIBUTING.md](CONTRIBUTING.md)
- **支持作者：** 卓爱桥利用业余时间开发，欢迎在 [Ko-fi](https://ko-fi.com/zephyr7030) 上支持

感谢 **Mike**（[@mikex8593-ai](https://github.com/mikex8593-ai)）在 Pixel、折叠屏和 Chromebook 上的细致测试。他们的反馈促成了多项稳定性修复、ChromeOS 所需的 x86_64 版本，以及更快的截图。

日语界面以 [@yuan-dev39](https://github.com/yuan-dev39) 的翻译为基础。译文有不自然的地方，欢迎[指出](https://github.com/zephyr7030/DroidBridge/issues)。

## 许可证

以 [Apache License 2.0](LICENSE) 授权，第三方组件见 [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt)。

卓爱桥是独立项目，与 OpenAI、Anthropic、Google、Tailscale、Cloudflare、Magisk、Shizuku 均无隶属或背书关系，文中产品名称归各自所有者所有。
