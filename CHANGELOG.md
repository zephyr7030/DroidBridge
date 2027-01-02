# Changelog / 更新日志

## 0.9.12

New
- Pause everything from Home: tap the status card and no agent can reach the phone, running work ends and no automation starts until you go on. Your connections and automations keep their own switches, and the pause outlasts a restart.
- The activity log can be searched, and keeps the last 5000 calls instead of 500.
- While a remote connection starts, its page shows what is happening, live.

Changed
- Root edition: a Cloudflare connection starts within a few seconds instead of about 15.

Fixed
- Cancelling a task that had just ended no longer keeps the phone busy.
- "End" in the small window could go unnoticed while the agent was reading the screen, so it went on.
- "End" now also stops a call that waits for the screen, and text before it is typed.
- A log entry whose task has expired opens the command that was run.
- Entries of a repeated call open their own details.
- Root edition: after an update, the old version is removed only once the new one works.

## 0.9.11

Changed
- Root edition: Diagnostics names the root manager that is installed, such as KernelSU, instead of Magisk for all of them. Thanks to zwz211123.
- The exported diagnostics tell how long each call through the ChatGPT tunnel waited before it reached the phone.

Fixed
- When running calls leave no room for a new task, agents are told to wait and try again, not to ask for less data.

## 0.9.10

New
- App edition: agents can type Chinese, emoji and any other text on the main screen with Shizuku alone, without the Accessibility service. Password fields still take only English letters, digits and symbols.

Changed
- When ChatGPT does not show its model a screenshot, the agent is told to read the controls or to ask you. Gemini may ask you to allow the tools again.

Fixed
- After much use, every call failed with RESOURCE_LIMIT until Runtime data was reset. Old calls now make way for new ones.
- Calls no longer get slower the more DroidBridge is used.

## 0.9.9

New
- Android's clipboard records now mark what DroidBridge read or wrote with the tag "DroidBridge", on Android 14 and later.

Changed
- The descriptions agents read are clearer, so they need fewer attempts to look up a tool, wait for a long task or set a daily automation. Gemini may ask you to allow the tools again.

Fixed
- An agent that calls a tool the wrong way is now told which part is wrong and how to write it.

## 0.9.8

New
- The activity log tells what agents worked on: the command, the file or the app. Tap a command to see all of it, the identity it ran as, its exit code and how long it took. Output, file contents, typed text, the clipboard and web addresses are not kept.
- File and app actions have their own names there, such as "Delete files" or "Install app".

Fixed
- A command that failed or timed out is now listed as failed, not as completed.

## 0.9.7

New
- Experimental: the second screen now opens on Android 13 too. Typing on the main screen may be interrupted while an agent works there. Not every phone was tested, so please report what fails.

Fixed
- Root edition: a Cloudflare tunnel that lost its connection without noticing, so that agents got error 503 or 530 until the remote connection was turned off and on, now recovers by itself, usually in about a minute.
- A remote connection that ends after running well starts again in seconds. It could take up to 5 minutes.
- The App no longer closes now and then when the small window goes away.

## 0.9.6

New
- Agents can install apps that come as .xapk, .apks or .apkm, with the data files an .xapk brings.
- Agents see the version of an app as you know it, such as 159.0.8154.109, when they install it or look it up.
- You can change the port DroidBridge listens on, in Settings.

Changed
- "To main screen" in the small window now gives you the app for good, with no "Done" to press, and the agent is told so.
- After "End", you can go on in the chat right away: the agent is refused only once.
- The hints on the ChatGPT page say that your Dot uses the same connection.
- The "in use" sign on the main screen no longer shows when an agent only looks at the screen.
- That sign and the small window go 10 seconds after the agent's last step. The small window comes back with the next one, where you left it.
- The Activity page lists the same as Home, running tasks included, and clearing it clears both.
- The switches for stopping an agent and for the small window are now under Settings > Operation preferences.

Fixed
- When the screen changed before an agent could tap, it now gets the new screen at once. Longer tasks in Gemini no longer run out of steps so easily.
- Home no longer says "Ready to use" while a connection that is on needs your attention.
- Home and other pages no longer show "Error" for a moment after the App is opened.
- Agents that ask you for a client ID, as the Muse app can, now connect with any ID you enter, such as 1.
- The message for Muse now avoids an error 403 from Cloudflare, and points to the new "Common errors" section of the README when something fails.
- An app you had open stays open when you press Done on an agent's last step, and long requests are no longer cut off in the small window.
- Opening the app an agent works in from your home screen always hands it to you.
- Root edition: opening Diagnostics while the backend is not running no longer closes the App, and the export works then too.
- The button for the ChatGPT plugins page opens the browser, not the ChatGPT app.
- Scrolling is smoother, most of all on Home and Settings, and an open App at rest no longer uses the battery for a hidden animation.
- Moving between pages is smoother right after the App is opened, and in the root edition right after an update.

## 0.9.5

New
- Home shows everything agents did, newest first and as it happens.
- The approved agents of a remote connection show how they connect, such as Tailscale Funnel or Cloudflare Tunnel.
- The small window of the second screen can start collapsed at the side of the screen. It still opens when the agent needs you.
- The ChatGPT connection is now called "ChatGPT (dot) official tunnel", as your dot uses it too, and its guide follows the new steps in ChatGPT.
- Agents that wait for a running task get the answer when it ends, instead of asking again and again.
- The "in use" sign on the main screen goes 1 minute after the agent's last step, an unused second screen after 2.
- Root edition: when your Cloudflare route does not lead to this phone, the remote connection says so and shows the address to enter.
- Root edition: when an updated version does not start, the previous one comes back by itself.

Fixed
- Root edition: a remote connection through Cloudflare reconnects by itself after a VPN app such as Clash restarted.
- Root edition: typing Chinese and similar text gives back what you had copied.
- After an update or a sudden end of the App, commands could be refused until the phone was restarted.
- End stops only the agent it names, not others that work at the same time.
- An agent no longer types or taps on a second screen page that has changed since it looked.
- Automations no longer start on DroidBridge's own notifications, and "Run now" shows the run it started.
- An archive no longer contains itself, and undoing a failed copy never deletes other files.
- Result files left behind by a sudden end are removed at the next start.

Gemini may ask for your permission again after this update, because the tool descriptions changed.

## 0.9.4

### English
Everything here came from letting small models do everyday tasks through DroidBridge alone. Both editions, unless noted.

New
- Agents find an app by the name on its icon, install an APK, send you a notification, and see the battery level.
- An app left open in the background opens on the second screen right away, and goes back afterwards. The app in front of you is still not taken.
- Agents scroll to a text in one step, and follow a running download or command.
- Automations can open a web address, send a notification, and run only by hand. They show the next run, and which step failed and why.
- Missing folders are created when an agent saves, copies, moves, downloads or unpacks a file.
- Fewer retries: a refused value is answered with the range that is allowed, and keys go by name, such as back or enter.

Fixed
- An agent on the main screen no longer gets the small window in its pictures, and its taps reach the app underneath.
- Two agents sharing the second screen: a tap by a button's text is refused once the other agent has opened an app there, instead of pressing the same text in the wrong app.
- Web pages are read completely the first time. When a page still shows nothing, the agent is told so.
- Long text is read page by page without broken characters, which mostly affected Chinese and Japanese. Command output too long for one answer can now be read in full.
- App edition with Shizuku: commands run as shell have the same network and system access as in adb shell.
- App edition without Shizuku: agents are told what is missing and what to ask you to turn on, when they read the screen, list apps, or open an app that does not exist.
- A wrong or outdated reference to a control is reported as such, no longer as a missing permission.
- Agents know that starting an automation does not mean it succeeded, and where to look up the result.
- Root edition: a packet capture saved to a folder that does not exist is no longer lost.

### 中文
本次改动均来自让小模型只凭 DroidBridge 完成日常任务的测试。未注明的两版均适用。

新增
- 智能体可按图标下的名称查找应用、安装 APK、向你发送通知，并查看电量。
- 留在后台的应用可直接在副屏打开，用完归还；你正在前台使用的应用仍不会被占用。
- 智能体可一步滚动到指定文字，并可跟进下载和命令的进度。
- 自动化可打开网址、发送通知，并可设为仅手动运行；会显示下次运行时间，以及失败的步骤和原因。
- 智能体保存、复制、移动、下载或解压文件时，自动创建缺少的文件夹。
- 减少重试：数值超出范围时告知允许的范围；按键可直接用名称，如 back、enter。

修复
- 智能体操作主屏时，截图中不再出现小窗，点击也能到达小窗下方的应用。
- 两个智能体共用副屏时，若对方已打开其他应用，按文字点击会被拒绝，不再误点其他应用中的同名按钮。
- 首次读取网页即可获得完整内容；页面仍无内容时会告知智能体。
- 分页读取长文本不再出现残缺字符（主要影响中文和日文）；过长的命令输出现可完整读取。
- 免 Root 版（使用 Shizuku）：以 shell 身份执行的命令，网络和系统访问范围与 adb shell 一致。
- 免 Root 版（未使用 Shizuku）：读取屏幕、列出应用或打开不存在的应用时，智能体会得知缺少哪项权限，以及应请你开启什么。
- 控件编号错误或已过期时如实说明，不再误报为缺少权限。
- 智能体会得知启动自动化不等于执行成功，以及在何处查看结果。
- Root 版：抓包保存到不存在的文件夹时，结果不再丢失。

## 0.9.3

### English
- Remote connection now shows how to add Meta Muse, through muse.ai in a browser.
- The App edition can type English letters, digits and symbols on the main screen through Shizuku when accessibility is off.
- Agents are told to open apps on the main screen by package name, so they no longer fail with a misleading error.

### 中文
- 远程连接新增 Meta Muse 接入指引，请在浏览器打开 muse.ai 添加。
- 免 Root 版未开启无障碍时，可通过 Shizuku 在主屏输入英文、数字和符号。
- 智能体在主屏打开应用时会得知须使用包名，不再收到误导性报错。

## 0.9.2

### English
- Fix (App edition with Shizuku): reading the main screen no longer interrupts other accessibility services, such as ad skippers and TalkBack.
- The App edition can now read pages that never stop moving through Shizuku.

### 中文
- 修复免 Root 版通过 Shizuku 读取主屏时，跳广告工具、TalkBack 等无障碍服务短暂中断的问题。
- 免 Root 版现可通过 Shizuku 读取画面持续变化的页面。

## 0.9.1

### English
- New gestures for agents: pinch, rotate, multi-tap and drag, on the main screen and in the small window.
- End now also stops a gesture that is already under way.
- When another automation or remote control program keeps the screen from being read, the agent says so and asks you to close it. Home shows it too when accessibility is affected.
- Fix input in the small window on Android 13, pages skipped while reading a long list, and stop switches that did not tell when a change was not saved.

### 中文
- 智能体新增手势：双指缩放、旋转、连点、拖动，主屏和小窗均可使用。
- 点击“终止对话”后，进行中的手势也会立即停止。
- 其他自动化或远程控制程序占用屏幕读取时，智能体会说明原因并提示关闭该程序；影响无障碍服务时，首页同步显示。
- 修复 Android 13 无法在小窗内操作、读取长列表漏页，以及停止开关保存失败时没有提示的问题。

## 0.9.0

### English
- Agents can reply to a notification; the root edition can also press its buttons.
- An automation can start when an app shows a notification.
- Settings > Activity lists the last 500 things agents did on this phone.
- An agent reads a long list in one call instead of scrolling page by page.
- Press volume down three times quickly to stop an agent on the main screen. This and the on-screen stop button each have a switch in Settings.
- Back, Home, Recents and the D-pad work without Shizuku once accessibility is on.
- A new look: Home shows every state in one card, and changing pages is much smoother.
- The App is available in Japanese, based on a translation by yuan-dev39.
- Fix: connections recover after the phone loses or changes its network; an outdated certificate library is replaced.

### 中文
- 智能体可以回复通知；Root 版还可以点击通知上的按钮。
- 自动化可在应用弹出通知时运行。
- 设置 > 操作记录：查看智能体最近 500 次操作。
- 智能体一次调用即可读完长列表，无需逐页滚动。
- 快速连按三次音量减键，可停止操作主屏幕的智能体；此功能与画面停止按钮可在设置中分别开关。
- 开启无障碍后，返回、主页、最近任务和方向键无需 Shizuku。
- 新界面：首页用一张卡片显示全部状态，切换页面更流畅。
- 新增日语界面，基于 yuan-dev39 的翻译。
- 修复：断网或切换网络后，连接自动恢复；更新存在漏洞的证书库。

## 0.8.5

### English
- While an agent works on the main screen, a small window shows its name with an End button. A notification takes its place when the window cannot be shown.
- Home tells "on, waiting for an agent" apart from "connected"; tasks show which agent asked and for what.
- The approval page says what the agent will be able to do, and missing permissions say what they are for.
- You can name the phone in Tailscale, and a failed authorization now gives its reason.
- Root edition: after this version, module updates no longer need a reboot.

### 中文
- 智能体操作主屏时，屏幕上显示小悬浮窗，标明智能体名称并可“终止对话”；悬浮窗无法显示时改为通知。
- 首页区分“已开启，等待智能体”与“已连接”；任务记录显示由哪个智能体发起及操作对象。
- 授权页说明智能体可使用的权限范围；未授予的权限注明用途。
- 可自定义手机在 Tailscale 中的名称；授权失败时显示具体原因。
- Root 版：此版本之后，更新模块无需重启。

## 0.8.4

### English
- While the second screen is in use, a notification with an End button stays in the notification shade, so you can stop the agent when the small window is hidden, as in Settings.
- The agent tells you about this button when the small window is hidden (Android 15 or later).
- The root module allows its app to show notifications; if you have turned them off, they stay off.

### 中文
- 使用副屏期间，通知栏显示带“终止对话”按钮的通知；小窗被隐藏时（例如智能体打开系统“设置”），可在此停止智能体。
- 小窗被隐藏时，智能体会告知此按钮的位置（Android 15 及以上）。
- Root 模块自动允许其应用显示通知；已手动关闭的保持关闭。

## 0.8.3

### English
- Stop in the small window now ends the agent's current turn in every tool. Afterwards, ask it to continue in the chat; nothing has to be done on the phone.
- Fix agents staying locked out of the screen after Stop until the phone was restarted.
- Agents with an outdated tool list are told to have it refreshed.

### 中文
- 点击小窗的“终止对话”后，智能体的全部工具调用随即停止；如需继续，在对话中告知即可，无需在手机上操作。
- 修复终止对话后智能体一直无法查看屏幕、重启手机才能恢复的问题。
- 智能体的工具列表过期时，会提示刷新。

## 0.8.2

### English
- The automation list and the connection status in Settings now stay current while you look at them.
- Cloudflare: the route step stays available after an agent is approved, folded; open it when you change the tunnel.
- Root edition: fix pages with a lot of text failing on the second screen.
- Fix an operation that could stay "running" after a storage error, and other rare timing problems.

### 中文
- 自动化列表和设置页的连接状态会随变化自动更新，无需重新进入页面。
- Cloudflare：授权智能体后仍保留路由步骤，默认收起，更换隧道时可展开查看。
- Root 版：修复副屏无法读取文字较多的页面的问题。
- 修复存储出错后操作可能一直显示“运行中”的问题，以及其他少见的时序问题。

## 0.8.1

### English
- First setup no longer asks for a permission mode. Grant what you like: every permission is optional, and Home only raises what can stop it from working.
- Texts are shorter across the App: what the page already shows is no longer explained again.
- Fix first setup jumping to the next page when a permission card was tapped.

### 中文
- 首次设置不再要求选择权限模式：权限均为可选，授予多少就用多少；首页只提示影响运行的问题。
- 精简全部界面文案，界面上已有的内容不再重复说明。
- 修复首次设置时点击权限卡片会直接跳到下一页的问题。

## 0.8.0

### English
- Root edition: Cloudflare Tunnel is built in. Use your own domain; the App guides you through every field. In our test from mainland China it answered much faster than Tailscale.
- The small window shows which agent is working, and you can rename approved agents. An unused second screen closes after 3 minutes.
- Agents open apps by the name on your phone and see the screen at once, so they need fewer calls.
- A missing Accessibility or Shizuku permission now opens the right page when tapped. Remote connection comes first.
- Root edition: permission to display over other apps is granted automatically, and the download is smaller.

### 中文
- Root 版内置 Cloudflare 隧道：用自己的域名，App 会一步步告诉你每一项怎么填；在中国大陆实测比 Tailscale 快很多。
- 小窗会显示是哪个智能体在操作，已授权的智能体可以改名；副屏闲置 3 分钟自动关闭。
- 智能体可以直接用手机上的应用名打开应用，并立刻看到界面，调用次数更少。
- 无障碍或 Shizuku 未就绪时，点一下就能去对应页面；远程连接排到最前。
- Root 版自动获得悬浮窗权限，安装包也更小了。

## 0.7.0

### English
- Second screen (App edition with Shizuku, and root edition): agents work on their own screen while you keep using the phone. A small window shows what they do; stop them, take the app over, or finish a step for them and press Done.
- Agents can send up to 30 steps in one call and name buttons by their text. Calls are faster: a screenshot takes about half the time.
- Pages show connections and Tasks as they are now; "Run now" says whether the run really started.
- Automation details show who runs a command and how long a step waits. Clearing data also clears remote access.
- Downloads end only when data stops arriving. Gemini is connected from its website in a desktop browser.

### 中文
- 第二屏幕（App 版 + Shizuku，以及 Root 版）：智能体在自己的屏幕上操作，你照常用手机。小窗显示它在做什么，可以终止、接手，或替它做完一步后点「操作完成」。
- 智能体一次可发最多 30 步，并能按文字点按钮；调用更快，截图约快一倍。
- 各页面显示连接和任务的当前状态；「立即运行」会告诉你是否真的开始了。
- 自动化详情会显示命令以什么身份运行、每步最多等多久；清除数据会一并清除远程连接。
- 下载只在长时间收不到数据时才中断；Gemini 的连接说明注明要用电脑浏览器标识的网页版。

## 0.6.7

### English
- Fix Gemini refusing to connect as an "unknown client" after its agent was removed or the App restarted.
- Remote access comes back by itself after a reboot, an update, a killed background process or a stopped tunnel, and a network drop no longer makes an agent pair again.
- An expired Tailscale login now asks you to log in again instead of still showing as connected.
- A call with wrong arguments now says which one and what it takes; observing without nodes also reports the app in front.

### 中文
- 修复移除智能体或 App 重启后，Gemini 提示「未知的客户端」连不上。
- 重启手机、更新、后台被杀或隧道中断后，远程连接会自动恢复；网络抖动不再导致智能体需要重新配对。
- Tailscale 登录过期时会提示重新登录，不再一直显示已连接。
- 参数写错时会指明是哪个参数、应该怎么填；不取控件树的屏幕观察也会返回当前前台应用。

## 0.6.6

### English
- Settings now shows the same number of remaining setup steps as the Execution & access page.

### 中文
- 设置里显示的待设置项数，现在与「执行环境与权限」页一致。

## 0.6.5

### English
- Cancelling an automation while it waits for an element no longer taps it; scheduling and remote access recover better from storage errors.
- x86_64 devices now update to the x86_64 APK (coming from 0.6.4 or earlier, install 0.6.5 once by hand).
- Editing a daily or weekly automation keeps its start date; the remote access page shows failed actions.

### 中文
- 自动化等待元素时取消，不会再点下去；存储出错后调度和远程连接恢复得更可靠。
- x86_64 设备的应用内更新改为下载 x86_64 安装包（从 0.6.4 及更早版本升级需手动安装一次 0.6.5）。
- 编辑每日/每周自动化会保留原起始日期；远程连接页能看到操作失败的提示。

## 0.6.4

### English
- `context status` now tells agents the newest signed release, and where DroidBridge's source and issues are.
- New read-only `context diagnostics`: the same fault records as the App's diagnostics export.

### 中文
- `context status` 会告知智能体最新正式版本，以及源码和 issue 地址。
- 新增只读的 `context diagnostics`：与 App「导出排查信息」相同的故障记录。

## 0.6.3

### English
- Fix Gemini failing to connect (rejected redirect URL, then missing `state`).
- Calls that may already have taken effect (such as a timeout) now report an unknown outcome, so agents look before repeating them; the "open with" chooser no longer counts as the app being in front.
- Remote connection page shows the address and external tunnel target again; Local MCP's first call resets with a new token.

### 中文
- 修复 Gemini 无法连接（提示重定向网址被拒、缺少 `state`）。
- 可能已生效的失败（如超时）标为结果未知，避免智能体重复操作；「打开方式」选择框不再算作应用已到前台。
- 远程连接页恢复显示地址与外部隧道目标；本地 MCP 换令牌后重新等待首次调用。

## 0.6.2

### English
- Simpler connection, with guides for Claude, Gemini, Antigravity, Claude Code and Codex; setup waits for the first call (skippable).
- App launches report whether the app really reached the front; optional background launch without Shizuku.
- Tool results show the request id and how far the call got; fixed connectors refusing taps.
- Remote replies are gzip-compressed.

### 中文
- 连接更简单，增加 Claude、Gemini、Antigravity、Claude Code、Codex 的连接引导；首次设置等待智能体调用（可跳过）。
- 启动应用会返回是否真的到了前台；无 Shizuku 时可选开启后台打开应用。
- 工具结果附带请求 id 与执行阶段；修复部分连接器拒绝点击操作。
- 远程响应启用 gzip 压缩。

## 0.6.1

### English
- **Fix embedded Tailscale HTTPS certificates on ARM64 (`TLSV1_ALERT_INTERNAL_ERROR`)**: build `arm64-v8a` `tsnet-helper` with `GOOS=linux` (instead of `GOOS=android`, where Tailscale's `ipn/localapi/cert.go` is stubbed out), include Android 14+ Conscrypt APEX CA roots (`/apex/com.android.conscrypt/cacerts`), disable `netns` `SO_BINDTODEVICE("lo")` fallback for userspace `tsnet`, proactively warm up Let's Encrypt certificates in the background, and automatically reset stale `0.6.0` `GOOS=android` Tailscale node state on `node OS changed` so upgrades recover cleanly.
- **Fix browser `HTTP 403` when submitting the OAuth authorization form**: change the OAuth consent page's `Referrer-Policy` from `no-referrer` to `same-origin` so Chromium/Edge sends the same-origin `Origin` header instead of `Origin: null` on form `POST /oauth/authorize`.
- **On-demand 10-minute single-use pairing codes across all remote transports**: configuring Tailscale Funnel, Tailnet-only, or Custom external tunnel no longer asks for a static PIN upfront. Once running, tap **Pair new agent** in Remote Access to generate a visible, copyable 6-digit one-time pairing code (valid for 10 minutes) in place without resetting open OAuth authorizations.

### 中文
- **修复 ARM64 内置 Tailscale HTTPS 证书签发失败（`TLSV1_ALERT_INTERNAL_ERROR`）**：将 `arm64-v8a` 的 `tsnet-helper` 改为 `GOOS=linux` 编译（解决 `GOOS=android` 下 Tailscale 禁用 `localapi/cert.go` 的问题），补齐 Android 14+ Conscrypt 系统根证书路径（`/apex/com.android.conscrypt/cacerts`），为用户态 `tsnet` 关闭会回退绑死 `lo` 的 `netns`，增加后台 Let's Encrypt 证书预热，并在检测到旧版 `0.6.0` 节点的 `node OS changed` 告警时自动重置状态引导重登。
- **修复浏览器提交 OAuth 授权表单报 `HTTP 403`**：将授权页 `Referrer-Policy` 从 `no-referrer` 改为 `same-origin`，避免 Chrome / Edge 提交同源表单时发送 `Origin: null` 触发同源校验拦截。
- **全部三种远程连接方式升级为按需一次性配对码**：配置 Tailscale Funnel、仅 Tailnet 或自定义外部隧道时不再提前要求设置固定 PIN；开启后点击「**配对新智能体**」即可就地生成 10 分钟有效、单次使用、大字明文可复制的 6 位配对码，且不作废已打开的浏览器授权页。

## 0.6.0

### English
- **Remote access (OAuth 2.1) on both App and Root editions**: the non-root App edition now ships the full OAuth 2.1 remote MCP connector (formerly Root-only) backed by a shared Rust `RemoteStore` and shared `RemoteAccessScreen`, with a one-tap 6-digit pairing PIN generator, foreground service protection, Shizuku keep-alive, and live status in Home and Agent Connections.
- **Built-in Tailscale (`tsnet`) tunnel on both editions**: connect Gemini, Claude, and other OAuth agents with zero custom domain setup via **Public Funnel** (`https://<device>.<tailnet>.ts.net/mcp` with automatic HTTPS) or **Tailnet-only** mode, while keeping Android's single VPN slot free and retaining full support for custom external tunnels (Cloudflare Tunnel, reverse proxies, etc.).
- **Decoupled local & remote listener**: remote access now runs cleanly even when Local MCP is turned off (refusing loopback static-token calls while serving authorized remote OAuth requests).
- **Onboarding & split-ABI APKs**: first-launch setup now enables the **Remote agents (Gemini, Claude, etc.)** path directly into remote access configuration, refreshes Shizuku descriptions, and ships separate `arm64-v8a` and `x86_64` App APKs to keep download sizes compact.

### 中文
- **App 版与 Root 版全面支持 OAuth 2.1 远程访问**：非 Root App 版现已接入完整的 OAuth 2.1 远程 MCP 连接器（与 Root 版共用同一套 Rust `RemoteStore` 与共享 `RemoteAccessScreen`），新增一键生成 6 位配对码、前台服务与 Shizuku 保活，以及首页/智能体连接页实时状态展示。
- **双端内置 Tailscale（`tsnet`）免域名隧道**：支持**公网 Funnel**（免购域名、自动签发 HTTPS 证书获得 `https://<device>.<tailnet>.ts.net/mcp`，适配 Gemini、Claude 等云端智能体）与**仅 Tailnet 内网**模式，且**不占用 Android 唯一 VPN 槽位**；同时完整保留自定义外部隧道（Cloudflare Tunnel、自建反代等）。
- **本地 MCP 与远程监听解耦**：关闭本地 MCP 时远程访问仍可独立运行（拒绝本机 loopback 静态 token 请求，仅放行匹配公网 Host 的 OAuth/MCP 请求）。
- **引导页同步与分 ABI 打包**：首次引导页正式启用**远程智能体（Gemini、Claude 等）**入口并直达远程访问配置，同步更新 Shizuku 引导文案；App 版改为分别发布 `arm64-v8a` 与 `x86_64` APK 以精简下载体积。

## 0.5.12

### English
- App edition: supports root-started Shizuku (UID 0) alongside ADB-started Shizuku (UID 2000) so
  temporary-root setups can keep one DroidBridge app and one saved agent connection (#7). When
  Shizuku runs as UID 0, `command.run` explicitly separates identities: `run_as="root"` executes as
  UID 0 (gated by a verified `execution.root_guard` probe) while `run_as="shell"` and non-root
  Shizuku primitives drop privileges to UID/GID 2000. Packet capture and injection remain Root
  module-only.

### 中文
- App 版支持 root 启动的 Shizuku（UID 0）与 ADB 启动的 Shizuku（UID 2000），便于临时 Root 场景
  在同一款 App 中保留同一套已保存智能体连接（#7）。当 Shizuku 以 UID 0 运行时，`command.run`
  严格区分身份：`run_as="root"` 以 UID 0 执行（经独立的 `execution.root_guard` 探针校验），而
  `run_as="shell"` 及其他非 root 原语在启动前降权回真实 UID/GID 2000，不静默提权。抓包与注包仍
  仅属 Root 模块版。

## 0.5.11

### English
- Diagnostics export (`Settings → Diagnostics → Export diagnostics`) now includes a sanitized
  `live_snapshot.tunnel` section for the ChatGPT Secure MCP Tunnel on both editions: lifecycle
  counters and a bounded 64-event ring covering poll status, command arrival with redacted request
  references, `handle_tunnel()` entry/exit, response submission outcomes, and reconnect/error
  transitions, without recording credentials, tunnel IDs, shard tokens, or MCP payloads (#4).

### 中文
- 诊断导出（**设置 → 诊断 → 导出诊断信息**）在两个版本中均新增脱敏的 `live_snapshot.tunnel`
  段，用于排查 ChatGPT 安全 MCP 隧道问题：记录轮询/命令/响应计数及最近 64 条有界事件（轮询状态、
  带脱敏请求引用哈希的命令到达、`handle_tunnel()` 进出、响应回传结果与重连/错误切换），不记录
  凭据、隧道 ID、shard token 或 MCP 参数内容（#4）。

## 0.5.10

### English
- Fixed: DroidBridge could report ready while every command failed with `RESOURCE_LIMIT`, and a
  restart did not help. When an old request expired, DroidBridge counted only a small fixed amount
  as freed, although the request's saved input could be much larger, so a nearly full store refused
  every new request before it could save the cleaned-up history. It now measures the store after
  removing expired requests (#5).
- Root edition: when the process guarding a command is killed before it finishes, the command's
  processes no longer leave DroidBridge unavailable (`CLEANUP_UNVERIFIED`) until the next reboot.
  The guard now records the process group of its command; DroidBridge ends that group when it can
  prove the group is the one the guard created, and recovers by itself once the group is empty.
- `visual.observe`: the text an agent reads now lists one control per line (class, text,
  description, short id, bounds and the flags that are set) instead of the whole JSON object. Nodes
  with no visible area, such as cards scrolled off the screen or hidden tabs, and layout containers
  with no text, id or action are left out of that text and only counted. `structuredContent` still
  carries the complete result.
- Root edition: **Remote access** lets Gemini and other agents that connect to an HTTPS address
  with OAuth reach the phone through your own tunnel, without a separate gateway. Open
  **Agent connection → Remote access**, enter your public address and a PIN, and point the tunnel at
  the local MCP port. Each agent is approved once with the PIN on an authorization page served by
  the phone, gets its own token and can be revoked on that page. The local MCP token is never
  accepted on the public address.

### 中文
- 修复：卓爱桥可能显示已就绪，但所有命令都以 `RESOURCE_LIMIT` 失败，重启也没用。旧请求过期时，卓爱桥只按一个
  很小的固定值计算释放的空间，而请求保存的输入可能大得多，于是接近满的存储会在清理结果保存之前就拒绝所有新请求。
  现在会在清掉过期请求后按实际大小重新计算（#5）。
- Root 版：看护命令的进程在命令结束前被杀掉后，命令留下的进程不会再让卓爱桥一直不可用（`CLEANUP_UNVERIFIED`）
  直到重启。看护进程现在会记下命令所在的进程组；能确认该进程组确实是看护进程创建的那一组时，卓爱桥会结束它，
  进程组清空后自动恢复。
- `visual.observe`：智能体读到的文本改为一个控件一行（类名、文字、描述、简短 id、边界和为真的标记），不再是整段
  JSON。没有可见区域的节点（例如滚出屏幕的卡片、隐藏的分类标签）和没有文字、id、动作的布局容器不列出，只给数量。
  `structuredContent` 仍是完整结果。
- Root 版新增 **远程访问**：Gemini 等通过 HTTPS 地址和 OAuth 连接的智能体，可以经你自己的隧道直接连到手机，
  不再需要单独的网关。打开 **智能体连接 → 远程访问**，填入公网地址和 PIN，把隧道指向本地 MCP 端口即可。每个智能体在
  手机提供的授权页上用 PIN 授权一次，获得自己的令牌，也可以在这个页面单独吊销。公网地址上不接受本地 MCP 令牌。

## 0.5.9

### English
- Local MCP now also serves agents whose MCP client still starts with `initialize` (MCP 2025-03-26,
  2025-06-18 and 2025-11-25), such as Codex CLI. Clients on MCP 2026-07-28, such as Claude Code, work
  as before. From a computer, any free local port can be forwarded (`adb forward tcp:<any> tcp:8765`).
- **Copy setup prompt** on the Local MCP page copies a prompt for your AI agent (Codex, Claude Code,
  opencode and others): the agent forwards the port, adds DroidBridge to its own MCP configuration
  and checks the connection. The same prompt with placeholders is in `AGENT-SETUP.md`. It contains
  the access token, so the copy is marked sensitive.
- `visual`: each tap and long-press target is now its own alternative in the published input schema,
  so connectors that flatten nested schemas no longer refuse a coordinate tap with "Value matches
  multiple schemas". The inputs DroidBridge accepts are unchanged.
- For contributors: the root daemon and the Rust core now build and pass their tests on desktop
  Linux.

### 中文
- 本地 MCP 现在也支持仍以 `initialize` 开始连接的智能体客户端（MCP 2025-03-26、2025-06-18、2025-11-25），例如
  Codex CLI；使用 MCP 2026-07-28 的客户端（例如 Claude Code）照常可用。从电脑连接时，本机转发端口可以任选
  （`adb forward tcp:<任意端口> tcp:8765`）。
- 本地 MCP 页面新增「复制安装提示词」：粘贴给你的 AI 智能体（Codex、Claude Code、opencode 等），它会自己转发端口、
  把卓爱桥加进自己的 MCP 配置并检查连接。带占位符的同一份提示词见 `AGENT-SETUP.md`。提示词里包含访问令牌，复制时会
  标记为敏感内容。
- `visual`：发布的输入 schema 现在把点击和长按的每种目标都列成独立的选项，会把嵌套 schema 展开的连接器不再以
  「Value matches multiple schemas」拒绝坐标点击。卓爱桥实际接受的输入没有变化。
- 面向贡献者：Root 后台和 Rust 核心现在可以在桌面 Linux 上编译并通过测试。

## 0.5.8

### English
- DroidBridge (no root): a failed update check or download now shows the stage and a stable code
  (for example `fetch_manifest` · `DNS_FAILED`, `fetch_signature` · `HTTP_503`, `verify_manifest` ·
  `REJECTED`) with a reason in plain words, and **Copy diagnostics** copies the app version, Android
  API, ABIs, time and the failure for a report. A failed check used to show only "Error".
- The README and the release notes now say that the APK, although named `arm64-v8a`, also carries the
  x86_64 libraries.

### 中文
- 卓爱桥（免 Root）：检查更新或下载失败时，现在会显示失败阶段和稳定的错误码（例如 `fetch_manifest` · `DNS_FAILED`、
  `fetch_signature` · `HTTP_503`、`verify_manifest` · `REJECTED`）以及通俗的原因，「复制诊断信息」会复制应用版本、
  Android API、ABI、时间和失败信息，方便反馈。以前检查失败只显示「Error」。
- README 和发布说明现在写明：这个 APK 虽然文件名带 `arm64-v8a`，同时也包含 x86_64 库。

## 0.5.7

### English
- `visual`: text typed into the focused editor (no `node_ref`) and key presses other than Wake Up
  now name the `observation_id` of the screen they were meant for when sent through MCP. An input
  without it is refused as invalid; one whose app is no longer in front is refused with
  `STALE_REFERENCE` instead of landing in another app. Automation steps are unchanged.
  Update agents or prompts that press Back, Home or other keys without observing first.
- `visual`: new `lease` action. `acquire` takes exclusive use of screen input for `ttl_ms` (1 second
  to 10 minutes, 60 seconds by default). While it is held every interaction, scheduled automation
  steps included, must carry its `lease_id`, otherwise it is refused with `PERMISSION_DENIED`; each
  interaction renews the lease, and `release` or expiry frees it. Observing is never restricted.
  The lease lasts only as long as the Runtime process.

### 中文
- `visual`：通过 MCP 调用时，向聚焦输入框输入文字（不带 `node_ref`）和除唤醒外的按键，必须带上所对应屏幕的
  `observation_id`。缺少时按无效参数拒绝；该应用已不在前台时以 `STALE_REFERENCE` 拒绝，不会输入到别的应用里。
  自动化步骤不变。如果智能体或提示词会不先观察就直接按返回、主页等键，需要相应调整。
- `visual`：新增 `lease` 动作。`acquire` 在 `ttl_ms`（1 秒到 10 分钟，默认 60 秒）内独占屏幕输入；
  持有期间所有交互（包括定时自动化的步骤）都必须带上 `lease_id`，否则返回 `PERMISSION_DENIED`；
  每次交互会续期，`release` 或到期后释放。观察不受限制。租约只在 Runtime 进程存续期间有效。

## 0.5.6

### English
- DroidBridge (no root): when all 16 MCP call slots are held by calls that are still running, for
  example calls whose client already gave up, a new call now waits at most 10 seconds and is then
  answered with a retryable `RESOURCE_LIMIT` error that says the host is busy, instead of waiting
  without limit. The running calls are not cancelled.
- Developers: the release check now runs the architecture gate, and the update helpers shared by
  the Runtime host and the update screens live in a neutral package, restoring the layering rules
  that 0.5.4 and 0.5.5 broke. No behavior changes.

### 中文
- 卓爱桥（免 Root）：16 个 MCP 调用名额都被仍在运行的调用占着（例如客户端已经放弃的调用）时，新调用最多等待 10 秒，
  之后会收到说明"主机忙碌"的可重试 `RESOURCE_LIMIT` 错误，不再无限等待。正在运行的调用不会被取消。
- 开发者：发布检查现在会运行架构检查，Runtime 主机与更新界面共用的更新辅助代码移到中立包中，恢复了 0.5.4 和 0.5.5
  破坏的分层规则，行为没有变化。

## 0.5.5

### English
- DroidBridge (no root): keep a blocking MCP host call counted against the concurrency limit until it actually finishes, even if its client disconnects or the tunnel request times out.
- Add regression coverage for client cancellation, disposal of an undeliverable reply, and capacity recovery after a host error.
- The root edition carries the matching release version; this MCP host fix applies to the App edition.

### 中文
- 卓爱桥（免 Root）：客户端断开或隧道请求超时后，仍在运行的 MCP 后台调用继续占用并发名额，直到实际完成，避免连续取消请求突破并发上限。
- 增加回归验证，覆盖客户端取消、无法送达的结果释放，以及调用报错后恢复并发名额。
- Root 版同步版本号；本次 MCP 调用修复作用于 App 版。

## 0.5.4

### English
- Recover update maintenance when the verified target APK was installed externally, and protect cached APKs still referenced by maintenance.
- Preserve update failure codes and stages; show bounded installer diagnostics correlated to the current attempt and session.
- Handle installer callbacks in the Runtime process with a deadline, reject stale or duplicate confirmation callbacks, and reconcile actual package facts after restart.
- Detect Shizuku Plus and guide Compat Hub setup. Open the available manager without changing authorization or execution identity.
- Keep ARM64 and x86_64 support in the existing APK filename.

### 中文
- 外部安装准确目标 APK 后恢复更新维护状态，保护维护记录仍引用的缓存 APK。
- 保留更新失败的错误码与阶段，展示与当前安装尝试、会话对应的有限诊断信息。
- 在 Runtime 进程处理安装回执并限制处理时间，拒绝旧回执和重复确认，重启后根据真实安装事实恢复。
- 识别 Shizuku Plus 并引导配置 Compat Hub，按实际可用的管理器提供入口，保持授权与执行身份校验。
- 沿用原 APK 文件名，继续支持 ARM64 和 x86_64。

## 0.5.3

### English

- DroidBridge (no root): the release APK now supports x86_64 devices alongside ARM64, with native Runtime libraries and execution guards for both architectures. The download filename and in-app update path stay the same.
- DroidBridge (no root): App guard probe faults retain the failing launch or verification step and the OS errno when available. Failed probes still withdraw readiness and quarantine execution.
- Native x86_64 packaging is supported; ChromeOS ARC execution and Shizuku behavior still require device verification.

### 中文

- 卓爱桥（免 Root）：正式 APK 新增 x86_64 设备支持，同时保留 ARM64；两种架构均包含原生 Runtime 库与执行 guard。下载文件名与 App 内更新路径保持不变。
- 卓爱桥（免 Root）：App guard 探测故障保留启动或验证的失败步骤，以及可用的系统 errno；探测失败时仍撤回就绪状态并隔离执行。
- 支持原生 x86_64 打包；ChromeOS ARC 的执行与 Shizuku 行为仍需真机验证。

## 0.5.2

### English

**Changed**
- DroidBridge (no root): Shizuku keep-alive now also covers local MCP, not only the ChatGPT tunnel.
  It is on by default and can be turned off on the capabilities page (Keep alive → Turn off). While
  on, Shizuku wakes DroidBridge after it is stopped, including when you stop it yourself.
- DroidBridge (no root): keep-alive grants the battery-optimization exemption and background
  permission only when they are missing, and turning it off withdraws exactly what it granted.
- MCP tools explain how to use them: how to page through a file read, which coordinates and
  observation to tap with, when an automation change needs `expected_revision`, how to follow a
  command started with `as_task`, and that `cancel_requested` alone does not mean a task stopped.
  Each tool carries checked examples, and the tool list no longer repeats schema definitions a tool
  does not use.

**Fixed**
- The ChatGPT connection no longer stays failed for good after the control plane refuses it, for
  example on a network whose proxy blocks OpenAI. It shows failed and tries again every few
  minutes; DroidBridge (no root) also tries again at once when the phone moves to another network.
- A reply to ChatGPT that the network dropped mid-way could hold the connection while it still
  showed running; such a reply is now given up after 30 seconds.
- DroidBridge (no root): after the phone moves to another network, it reconnects to ChatGPT at once
  instead of waiting for the previous network's connection to time out.
- A ChatGPT call whose deadline was written like `1m30s` or `1.5s` ran without a deadline; such
  deadlines are now honored.
- Root edition: a scheduled automation could fail with `wake alarm timer arm failed` after the
  phone's clock was adjusted (for example by network time). The alarm was in fact set; it is now
  treated as set.

**For developers**
- `tools/mcp-testing.md` with `tools/mcp_test_support.py`, `tools/mcp_fixture_server.py` and
  `tools/mcp_fixture_test.py`: a kit for testing DroidBridge over MCP on a device. It checks task
  results to their end state, bounds network captures, saves screenshots from the observe reply
  without a second read, and keeps tokens and image data out of its logs.

### 中文

**变更**
- 卓爱桥（免 Root）：Shizuku 保活现在也覆盖本地 MCP，不再只跟随 ChatGPT 隧道。默认开启，可在「执行环境与权限」页的「后台保活」中关闭。
  开启时，DroidBridge 被停止后（包括手动停止）由 Shizuku 唤醒。
- 卓爱桥（免 Root）：保活只在缺少时才授予电池优化豁免和后台运行许可，关闭时只撤销它自己授予的部分。
- MCP 工具补充了用法说明：文件如何分页读取、点击时用哪次观察的坐标、修改自动化何时需要 `expected_revision`、
  如何跟踪用 `as_task` 启动的命令，以及 `cancel_requested` 并不代表任务已经停止。每个工具都附带经过校验的示例，
  工具列表也不再重复附上用不到的结构定义。

**修复**
- ChatGPT 连接被控制面拒绝后（例如所在网络的代理拦截了 OpenAI）不再一直停在失败状态：现在显示失败，并每隔几分钟重试一次；
  卓爱桥（免 Root）在手机切换到其他网络时还会立即重试。
- 回复 ChatGPT 时如果网络中途断开，连接可能一直卡住却仍显示「运行中」；现在这类回复 30 秒后放弃。
- 卓爱桥（免 Root）：手机切换网络后会立即重新连接 ChatGPT，不再等待旧网络上的连接超时。
- ChatGPT 调用的截止时间如果写成 `1m30s` 或 `1.5s` 这种格式，以前会被当作没有截止时间；现在会按截止时间处理。
- Root 版：手机时间被调整后（例如网络自动校时），定时自动化可能报 `wake alarm timer arm failed` 而失败。
  实际上闹钟已经设好，现在按已设好处理。

**面向开发者**
- 新增 `tools/mcp-testing.md`，配套 `tools/mcp_test_support.py`、`tools/mcp_fixture_server.py` 和 `tools/mcp_fixture_test.py`，
  用于在真机上通过 MCP 测试 DroidBridge。它会检查任务一直到最终状态、限制抓包大小、直接从 observe 的回复里保存截图而不再读第二次，
  并且日志里不记录 token 和图片数据。

## 0.5.1

### English

**Changed**
- Status now reports the phone's name (the device name set in Android Settings, else its model) as
  `device.name`, so several phones connected to one ChatGPT account can be told apart. The ChatGPT
  setup page suggests this name for the plugin instead of the fixed `DroidBridge`.
- The command tool's schema now says that the default timeout is 30 seconds (root allows up to one
  hour), that `as_task` suits long work, and that every process a command starts, background ones
  included, ends with the command.

**Fixed**
- When the Runtime's store could not be written for a moment while a task or automation was
  finishing, the task stayed `running` and the Runtime stayed `STORE_UNAVAILABLE` until it was
  restarted. The finished result is now written again until the store takes it, after which the
  Runtime is ready again by itself.
- In the root edition, one denied launch, clipboard or notification call marked that whole function
  family unavailable until the backend restarted. A denial now only answers that call; the family is
  checked again at once and stays available unless the check fails too, and a family whose check
  failed is checked again every minute.
- Wake alarm and store write failures in the root edition's log now include the system error number.

### 中文

**变更**
- 状态中新增 `device.name`，即手机名称（Android 设置中的设备名称，未设置时为型号），同一个 ChatGPT 账号连接多台手机时可以区分。
  ChatGPT 设置页建议的插件名称改为这个手机名称，不再固定为 `DroidBridge`。
- 命令工具的说明现在写明：默认超时 30 秒（Root 最长一小时）；耗时的工作适合用 `as_task`；命令启动的所有进程（包括后台进程）都会随命令结束。

**修复**
- 任务或自动化结束时，如果 Runtime 的存储恰好暂时无法写入，任务会一直停在 `running`，Runtime 也一直是 `STORE_UNAVAILABLE`，
  只能重启恢复。现在结束结果会重试写入直到存储恢复，之后 Runtime 自动回到就绪。
- Root 版中，启动、剪贴板或通知只要被拒绝一次，整个功能族就会被标为不可用，直到后端重启。现在一次拒绝只影响那一次调用：
  会立即重新检测该功能族，只有检测也失败才标为不可用；检测失败的功能族每分钟重新检测一次。
- Root 版日志中的唤醒闹钟和存储写入失败现在附带系统错误码。

## 0.5.0

### English

**Changed**
- DroidBridge now comes in two editions, released separately at the same version:
  - **DroidBridge** is the app for phones without root. It runs everything itself, uses Shizuku
    when it is running, and updates itself from its Updates page. Releases are tagged
    `apk-v<version>`.
  - **The root edition** is a module for Magisk, KernelSU or APatch. Its backend runs as root on
    its own, serves ChatGPT and local MCP itself and starts at boot without any app. Installing the
    module also installs the **DroidBridge Root** app, which shows the backend's state and settings
    but runs nothing itself. Module updates come through the root manager. Releases are tagged
    `magisk-v<version>`.
- Both editions are new packages, so settings, tasks and automations from 0.4.x are not carried
  over. Uninstall the 0.4.x app before installing either edition; it would otherwise offer to put
  its own module back. Then set up the ChatGPT tunnel and local MCP again.
- The root edition serves local MCP on port 8766, so it can run next to DroidBridge on 8765.
- In the root edition, commands run as root only; `run_as` `app` and `shell` report
  `RUN_AS_UNAVAILABLE`.

- Tapping right after reading the screen works on pages that keep changing (rotating banners,
  changing hints, running timers). A tap now checks only the app in front and the element it aims
  at; a change to that element, something covering it, another window or a new display still
  refuses it. A stale reference is now reported as retryable and says what changed.
- DroidBridge reads only what is on screen, as the root edition does, so long pages no longer use
  up the node budget with content off screen.

**Fixed**
- Once a request had expired, its record could make every later change to the Runtime's store fail
  with `IO_ERROR` until the Runtime data was reset. Expired requests are now cleared first, and a
  store that cannot be written takes the Runtime out of ready with `STORE_UNAVAILABLE` instead of
  leaving it ready while every call fails.
- Reading a file with more than 16 KB returned inline, including the default 64 KB read, failed
  with `RESOURCE_LIMIT`.
- In DroidBridge, creating a file that already exists reported `CAPABILITY_UNAVAILABLE` instead of
  `ALREADY_EXISTS`.
- Shell commands through Shizuku longer than 16 KB failed, although commands up to 32 KB are allowed.
- The root edition could not read the screen while it kept changing (for example a running
  stopwatch); it now reads it as it is.
- `resources/read` on a capture reference now says to use the network capture reader, and the
  command tool's schema states its size limits.

### 中文

**变更**
- 卓爱桥现在分为两个版本，以相同版本号分别发布：
  - **卓爱桥** 是面向未 Root 手机的 App，自己完成所有工作；Shizuku 运行时会使用 Shizuku，并在「更新」页自行更新。
    发布标签为 `apk-v<版本>`。
  - **Root 版** 是适用于 Magisk、KernelSU 或 APatch 的模块。它的后端以 Root 身份独立运行，直接提供 ChatGPT 和本地 MCP，
    开机自启，不依赖任何 App。安装模块时会一并安装 **DroidBridge Root** App，用于查看后端状态和修改设置，本身不承担运行。
    模块更新由 Root 管理器提供。发布标签为 `magisk-v<版本>`。
- 两个版本都是新的应用包，0.4.x 的设置、任务和自动化不会迁移。安装任一版本前请先卸载 0.4.x 的 App，否则它会提示装回它自带的模块；
  之后重新设置 ChatGPT 隧道和本地 MCP。
- Root 版的本地 MCP 使用 8766 端口，可以和使用 8765 端口的卓爱桥同时运行。
- Root 版只以 Root 身份运行命令；`run_as` 为 `app` 或 `shell` 时返回 `RUN_AS_UNAVAILABLE`。

- 在一直变化的页面上（轮播广告、变化的提示词、正在走的计时器），读屏后立即点击不再被判过期。点击现在只核对前台 App 和要点的那个元素；
  该元素本身变了、被遮挡、换了窗口或显示参数变了，仍会拒绝。过期错误现在标为可重试，并说明是什么变了。
- 卓爱桥读屏只返回屏幕上可见的内容（与 Root 版一致），长页面不再被屏幕外的节点占满节点预算。

**修复**
- 某个请求过期后，它的记录可能让运行时存储之后的每次修改都失败并报 `IO_ERROR`，直到重置运行时数据。现在会先清理过期请求；
  存储无法写入时，运行时会以 `STORE_UNAVAILABLE` 退出就绪状态，而不是保持就绪却让每次调用都失败。
- 读取文件时内联返回超过 16 KB（包括默认的 64 KB）会报 `RESOURCE_LIMIT`。
- 卓爱桥中创建已存在的文件时报 `CAPABILITY_UNAVAILABLE`，现在报 `ALREADY_EXISTS`。
- 通过 Shizuku 运行超过 16 KB 的 shell 命令会失败，而接口允许最长 32 KB。
- Root 版在屏幕持续变化时（例如秒表在走）读不到屏幕元素，现在会按当前画面读取。
- 对抓包引用调用 `resources/read` 时会提示改用网络抓包读取；命令工具的 schema 写明了大小上限。

## 0.4.3

### English

**New**
- Opening the app checks that the installed root module matches the app. When it does not, the app
  offers to install the module it carries. Updates now installs the app only; the module comes
  inside it.
- Errors say what failed. A failed call names the step that failed and, when the system refused
  it, the system's own error; a command run as the App also reports the App's step. A command that
  could not be started reports `EXECUTION_FAILED` and running out of files, memory or storage
  reports `RESOURCE_LIMIT`, instead of `IO_ERROR` for everything.

**Fixed**
- When a command's cleanup could not be confirmed, the root backend stayed unavailable until it
  was restarted by hand. It now shows that it is recovering and comes back by itself once cleanup
  is confirmed; if cleanup can never be confirmed, it says a reboot is needed.
- The root backend could stay unavailable after it restarted while the app was finishing a command.
- Some calls replaced the details of a failure with a generic message.

### 中文

**新增**
- 打开应用时会检查已安装的 Root 模块是否与应用版本一致，不一致时直接提示安装应用内置的模块。「更新」页现在只更新应用，模块随应用一起提供。
- 报错会说明哪里出错：失败时会给出出错的步骤，系统拒绝时附带系统给出的错误；以 App 身份运行的命令也会带上 App 端的出错步骤。
  命令未能启动时报 `EXECUTION_FAILED`，文件句柄、内存或存储耗尽时报 `RESOURCE_LIMIT`，不再一律报 `IO_ERROR`。

**修复**
- 某条命令的清理无法确认后，Root 后端会一直不可用，只能手动重启。现在会显示「正在自动恢复」，确认清理完成后自动恢复；
  如果清理永远无法确认，会提示需要重启手机。
- Root 后端在应用正好结束一条命令时重启，可能一直停在不可用。
- 部分调用失败时，具体原因被替换成笼统的提示。

## 0.4.2

### English

**New**
- The app installs the root module itself. The APK carries the module; tap **Install module**
  (or **Update module**), allow DroidBridge in your root manager, then reboot. KernelSU and APatch
  do not ask: allow DroidBridge in their Superuser list first. If an install fails, the module ZIP
  can be exported and installed in the manager by hand.
- ChatGPT setup follows ChatGPT's current flow: turn on Developer mode in ChatGPT's Security
  settings (still rolling out to some Plus accounts), then on the plugins page tap Add → Create MCP
  app and set Authentication to None.
- Settings is grouped on cards, and each row shows its current state.

**Fixed**
- Time-triggered automations could stop for good after a single failed step of the scheduler,
  while DroidBridge still showed as running; the scheduler now retries.
- First setup forgot ChatGPT's first call when the app restarted.
- The root daemon's error log could be silently discarded after clearing the app's data, and
  storage errors now record the underlying system error, so failures can be diagnosed.
- The root daemon's log files were world-writable; they are now readable by root only.

### 中文

**新增**
- 应用内安装 Root 模块：APK 已内置模块，点「安装模块」（或「更新模块」），在 root 管理器中允许卓爱桥，然后重启即可。
  KernelSU 和 APatch 不会弹出授权请求，请先在它们的「超级用户」中允许卓爱桥。安装失败时可以导出模块 ZIP，在管理器中手动安装。
- ChatGPT 设置按 ChatGPT 当前流程更新：在 ChatGPT「安全」设置中打开开发者模式（部分 Plus 账号仍在灰度），
  再在插件页点「添加 → 创建 MCP 应用」，认证选「无」。
- 设置页改为卡片分组，每一项都显示当前状态。

**修复**
- 调度器某一步出错一次后，定时自动化会永久停止，而卓爱桥仍显示运行中；现在出错后会自动重试。
- 应用重启后，首次设置会忘记 ChatGPT 已经调用过。
- 清除应用数据后，Root 守护进程的错误日志可能被静默丢弃；存储出错时现在会记录具体的系统错误，便于排查。
- Root 守护进程的日志文件原本所有人可写，现在仅 root 可读写。

## 0.4.1

### English

**Fixed**
- The root module never became ready on 0.4.0: the daemon still reported the 0.3.0 version code, so
  every root capability stayed "unknown" and DroidBridge ran without root. Install both the 0.4.1
  APK and the 0.4.1 module.
- After the root backend took over while the app was running, commands as the app identity were
  unavailable until the app restarted.
- Reopening the app after leaving it could stay on "starting" forever.
- A storage write interrupted at the wrong moment (a full disk, a killed process) could block every
  later change until the app's data was cleared.
- The local MCP endpoint no longer stops for good after one failed connection, and idle or slow
  connections are closed, so other apps can no longer exhaust it.
- The background Runtime starts off the main thread, so a slow start after boot no longer risks a
  crash.

**Changed**
- ChatGPT setup goes one step at a time: connect the tunnel, then create the plugin and confirm it,
  then make a first call; first setup finishes only after ChatGPT has actually called DroidBridge,
  and leaving first setup early asks for confirmation.
- The desktop-browser note on the ChatGPT page is a dialog, reopened from the ⓘ button.
- Settings is grouped on cards, and every row shows its current state; Updates sits last.
- The MCP protocol version moved from the connection pages to About.
- A refused request tells your AI the reason in `details.reason`, and `retryable` is true while
  DroidBridge is switching its execution backend.

### 中文

**修复**
- 0.4.0 的 Root 模块永远无法就绪：守护进程报的还是 0.3.0 的版本号，所有 Root 能力一直显示"未知"，卓爱桥实际没有用上 Root。
  请同时安装 0.4.1 的 APK 和 0.4.1 的模块。
- 应用运行中切换到 Root 后端后，以应用身份运行的命令在应用重启前一直不可用。
- 退出应用后再打开，可能一直停在"启动中"。
- 写入存储时恰好被打断（存储已满、进程被杀），之后所有修改都会失败，直到清除应用数据。
- 本地 MCP 不会再因一次连接失败而彻底停止，空闲或过慢的连接会被关闭，其他应用无法再把它占满。
- 后台运行环境改在主线程之外启动，开机后启动较慢时不再有崩溃风险。

**改进**
- ChatGPT 设置改为分步：先连接隧道，再新建插件并确认，最后调用一次；只有 ChatGPT 真正调用过卓爱桥才能完成首次设置，
  未完成就退出首次设置会弹窗确认。
- ChatGPT 页面上"需要在电脑浏览器中打开"的提示改为弹窗，可通过右上角 ⓘ 重新查看。
- 设置页改为卡片分组，每一项都显示当前状态；"更新"放在最下方。
- MCP 协议版本从连接页移到了"关于"。
- 请求被拒绝时，AI 能在 `details.reason` 里看到具体原因；执行后端切换期间 `retryable` 为 true。

## 0.4.0

### English

**Automations**
- Screen steps find their target when they run: tap, long-press or type into an element matched by
  its text, accessibility label or view id, waiting up to a minute for it to appear. Saved screen
  steps used to reference an observation that expires in five minutes, so every one of them failed.
- Build one from templates: run it every day, every week, every so often, once, when DroidBridge
  starts or when the network changes; steps open an app, tap or long-press text on screen, type,
  press a key, wait, run a command or copy to the clipboard.
- A step can continue when it fails, and a later step can branch on how the last one went
  (`succeeded`, `error_code`, `exit_code`).
- **Run now**, in the app and over MCP (`automation.run`), without touching the schedule.
- Each automation has a page with its steps in words and its run history. Anything an AI built with
  conditions or loops is shown read-only — ask your AI to change it.

**App**
- Tasks live on Home in one list, running work first, named in words instead of `tool.action`.
  The tabs are Settings, Home and Automations.
- Icons across Settings, Home, Data, About, Diagnostics, Updates, the agent connections and the
  automation pages.
- First setup: Back returns to the previous step, and Home says whether an AI can use the phone now
  rather than only whether the Runtime process started.
- Opening the app no longer flashes an error while the backend is still starting.

**Fixed**
- Clearing the app's data while the root module was running left the root backend permanently
  unusable, across reboots: the module's log writer recreated the app's data directory as root and
  the daemon then rejected every connection.
- A daemon disconnect killed the background Runtime process, and a Runtime that died while the UI
  was binding crashed the app.
- The "notifications are off" warning stayed after notifications were allowed.
- The automation editor's Save button sat under the system navigation bar; leaving some pages could
  close the app.
- A command that fails now fails its automation step unless the step continues on failure.
- The daemon records why a companion connection ended, instead of retrying in silence.

### 中文

**自动化**
- 屏幕操作改为运行时现场查找目标：按文字、无障碍描述或控件 ID 找到元素后点击、长按或输入，最多等待一分钟。
  以前保存的点击引用的是 5 分钟就过期的屏幕记录，到点运行必然失败。
- 用模板搭建：每天、每周、每隔一段时间、仅一次、卓爱桥启动时、网络切换时；步骤包括打开应用、点击或长按屏幕上的文字、
  输入文字、按键、等待、运行命令、复制到剪贴板。
- 步骤可以设为"失败后继续"，后面的步骤可以按上一步的结果分支（是否成功、错误码、命令退出码）。
- **立即运行**：App 里和 MCP（`automation.run`）都能触发，且不影响原本的定时安排。
- 每条自动化都有详情页，中文列出步骤和运行记录。AI 建的带条件、循环的自动化显示为只读，改动交给 AI。

**应用**
- 任务并入首页，只有一栏，正在运行的排最前，名称改为中文而不是 `tool.action`。底部标签为设置、首页、自动化。
- 设置、首页、数据、关于、诊断、更新、智能体连接和自动化各页都加了图标。
- 首次设置时按返回会回到上一步；首页的状态按"AI 现在能不能用这台手机"判断，而不只是后台进程是否启动。
- 打开应用时不再先闪一下错误。

**修复**
- 在 Root 模块运行时清除应用数据，会让 Root 后端永久不可用、重启也好不了：模块写日志时以 root 身份重建了应用的数据目录，
  之后守护进程拒绝一切连接。
- 守护进程断开会连带杀掉后台运行进程；后台在界面连接的瞬间退出会导致应用崩溃。
- 允许通知后，"通知已关闭"的提示不会消失。
- 自动化编辑页的保存按钮被系统导航栏挡住；部分页面返回时会直接退出应用。
- 命令执行失败现在算该步骤失败，除非勾选了"失败后继续"。
- 守护进程会记录连接结束的原因，不再静默重试。

## 0.3.0 (pre-release / 预发布)

### English

**New**
- Setup guide on the **Execution & access** page: every permission step opens its own system page,
  a summary counts what is left, and the next step is highlighted.
- Background running group shared by every agent connection: battery optimization, background
  restriction, the manufacturer autostart page, and locking the app in recent apps.
- Rooted phones without the Magisk module are sent to the module download; unrooted phones read
  "No root detected" and are never asked about root.
- The Magisk module keeps the App alive while a ChatGPT tunnel is enabled and restores it after a
  reboot; Shizuku does the same until the next reboot.
- `visual.interact` types any text on the Magisk backend: text the system `input` command cannot
  type (Chinese, full-width forms, emoji, supplementary planes) is pasted through a sensitive
  clipboard entry and the previous clipboard is restored.
- `visual.interact` key presses accept `meta_state` (Shift, Ctrl, Alt, Meta) on the Magisk and
  Shizuku backends, for example Ctrl+A.
- Landscape layout: every page is one readable column.
- Home names every connected agent ("Local MCP, ChatGPT connected") and keeps connection facts current.
- The ChatGPT tunnel page shows the last control-plane failure while the tunnel is not running.
- Home offers **Clear and recover** when an interrupted request keeps the Magisk backend from
  starting. This is a stopgap; the underlying settlement issue will be fixed in a later release.

**Fixed**
- A capture stopped while a request settled could fail with `REVISION_CONFLICT`; artifact records
  and Runtime commits now rebase across each other.
- A rejected `input` command reports `EXECUTION_FAILED` instead of a misleading `IO_ERROR`.
- Shizuku text beyond ASCII is refused up front with `UNSUPPORTED` instead of failing inside the
  framework.
- The daemon writes the reason it exits to its log.

### 简体中文

**新增**
- **执行环境与权限** 页加入设置引导：每项权限都有直达对应系统页面的按钮，顶部显示剩余项数，并突出下一步。
- 所有智能体连接共用的「后台运行」分组：电池优化、后台限制、厂商自启动设置、在最近任务中锁定。
- 已 Root 但未装 Magisk 模块的手机会被引导下载模块；未 Root 的手机显示「未检测到 root」，不会被提示。
- 开启 ChatGPT 隧道后，Magisk 模块会保活 App，并在重启后自动恢复；Shizuku 可保活到下次重启。
- Magisk 后端下 `visual.interact` 可以输入任意文字：系统 `input` 命令打不出的文字（中文、全角、Emoji、扩展汉字）改为通过标记为敏感的剪贴板粘贴，完成后恢复原剪贴板。
- Magisk 与 Shizuku 后端的按键支持 `meta_state`（Shift、Ctrl、Alt、Meta），例如 Ctrl+A。
- 横屏排版：所有页面改为居中的单栏。
- 首页列出所有已连接的智能体（如「本地 MCP和ChatGPT 已连接」），并保持连接状态实时更新。
- ChatGPT 隧道未运行时，连接页显示最近一次连接失败的原因。
- 当被中断的请求导致 Magisk 后端无法启动时，首页提供「清除并恢复」。这是临时方案，根本问题将在后续版本修复。

**修复**
- 停止抓包时若恰好有其他请求在结算，可能报 `REVISION_CONFLICT`；现在产物记录与运行时提交会互相重基。
- `input` 命令被拒绝时返回 `EXECUTION_FAILED`，不再误报 `IO_ERROR`。
- Shizuku 下非 ASCII 文本在调用前就返回 `UNSUPPORTED`，不再在系统框架内失败。
- 守护进程退出时会把原因写入日志。
