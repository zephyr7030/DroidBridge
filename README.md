<h1 align="center">DroidBridge</h1>

<p align="center"><b>English</b> · <a href="README.zh-CN.md">简体中文</a></p>

<p align="center">
  <img src=".github/assets/poster-en.png" alt="DroidBridge: AI that actually uses your phone" width="820">
</p>

<p align="center">
  <b>An MCP server that runs on your Android phone, so ChatGPT, Gemini, Claude and other agents can use it.</b><br>
  No PC, no ADB. Free and open source.
</p>

<p align="center">
  <a href="https://github.com/zephyr7030/DroidBridge/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/zephyr7030/DroidBridge"></a>
  <a href="https://github.com/zephyr7030/DroidBridge/releases"><img alt="Downloads" src="https://img.shields.io/github/downloads/zephyr7030/DroidBridge/total?label=downloads"></a>
  <img alt="Android 13–17" src="https://img.shields.io/badge/Android-13%E2%80%9317-3DDC84">
  <a href="LICENSE"><img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue"></a>
  <a href="https://t.me/anDroidBridge"><img alt="Telegram group" src="https://img.shields.io/badge/Telegram-group-26A5E4?logo=telegram&logoColor=white"></a>
</p>

<p align="center">
  <a href="#install">Install</a> · <a href="#connect-an-agent">Connect an agent</a> · <a href="#automations">Automations</a> · <a href="#tools">Tools</a> · <a href="#security-and-privacy">Security and privacy</a>
</p>

## See it work

| In a small window, while you use the phone | With a single command |
|:---:|:---:|
| <img src=".github/assets/demo/en/second-screen.gif" alt="Gemini adds an alarm in the Clock app, shown in a small floating window over the chat" width="300"> | <img src=".github/assets/demo/en/command.gif" alt="Gemini adds the same alarm with one command" width="300"> |
| Asked to work by sight, Gemini opens Clock on a second screen, sets 7:30 and adds a label. | Asked for a command, it sets the same alarm without opening any app. |

<p align="center"><sub>Gemini on the phone, at original speed, with some of the waiting cut out.</sub></p>

## What you can ask for

Once connected, tell your agent what you want in plain words:

> Open Clock and add an alarm for 7:30 called "Morning run".
>
> Mum just texted. Reply "Home by seven".
>
> Go through my whole shopping cart and add up the total.
>
> When a text that mentions a parcel arrives, open my delivery app.
>
> Which files in Downloads take the most space? List them so I can pick what to delete.

- **You keep your phone.** With Shizuku or root, the agent works on a second screen. A small window shows which agent is working and what it does. Stop it, take over, or finish a step for it and hand the app back.
- **Stop it at any moment.** While an agent works on the main screen, there is a Stop button on it, and three quick presses of volume down stop the agent too. **Settings → Activity** shows what agents did.
- **Connect from anywhere.** Reach the phone from an agent on the web, on a computer or on the phone itself.
- **Ask once, keep it running.** Automations are saved on the phone and run on time, or when a notification arrives, without the agent.
- **You set the limits.** An agent can do what you allowed on the phone and no more. Each remote agent is paired first and can be revoked at any time.

## Install

You need Android 13 to 17. Pick an edition:

| | For | Download |
|---|---|---|
| **DroidBridge** | Phones without root. Add [Shizuku](https://shizuku.rikka.app/) to get the second screen and shell commands | `arm64-v8a.apk` from the [latest release](https://github.com/zephyr7030/DroidBridge/releases/latest), or `x86_64.apk` for emulators and ChromeOS |
| **Root edition** | arm64 phones rooted with Magisk, KernelSU or APatch. Runs on its own in the background and starts at boot | `droidbridge-magisk-<version>.zip` from the newest [`magisk-v` release](https://github.com/zephyr7030/DroidBridge/releases?q=magisk-v&expanded=true) |

- **DroidBridge:** install the APK and open it. Later versions arrive on the app's **Updates** page.
- **Root edition:** install the ZIP in your root manager, reboot, then open **DroidBridge Root**, which comes with the module. Your root manager offers later versions; from 0.8.5 on, they normally need no reboot. On KernelSU with init.rc injection, Android init can restart DroidBridge’s supervisor if it exits; this mode requires a reboot for module updates. Other root environments keep the existing supervisor. The Root app’s Diagnostics page reports the installed root manager and actual supervision mode.

Both editions can be installed on the same phone without getting in each other's way.

### First setup

1. **Choose a connection.** Open DroidBridge, tap **Start setup** and choose by the agent you use; see [Connect an agent](#connect-an-agent).
2. **Turn on permissions.** Each item has a button that opens the right settings page. All of them are optional: an agent can do what you turn on. For the second screen, install and start Shizuku first, then allow it here.
3. **Connect the agent.** Follow the steps on the page. A remote connection also asks for the 6-digit pairing code from the phone.
4. **Say something.** Ask the agent "How is my phone doing?" If it can tell you, you are set.

The root edition needs neither of the first two steps: open **DroidBridge Root** and start at **Agent connection**.

<details>
<summary><b>Compare the editions</b></summary>

| | DroidBridge | DroidBridge + Shizuku | Root edition |
|---|---|---|---|
| See the screen and tap | Accessibility service | ✓ | ✓ |
| Screenshots | With your screen-capture consent | ✓ | ✓ |
| Type text | Accessibility service | Any text on the second screen; on the main screen, non-English text and emoji need the Accessibility service | ✓ |
| Second screen and small window | — | ✓ | ✓ |
| Read and reply to notifications | Notification access | Notification access | ✓ |
| Commands | As the app | As the app or shell | As root |
| Capture and inject network traffic | — | — | ✓ |
| Built-in Cloudflare Tunnel | — | — | ✓ |
| Running in the background | Needs battery and autostart settings | Kept alive until the next reboot | Runs on its own and returns after a reboot |

The **Execution & access** page in the app lists what is still missing and opens the right settings page for each item.

</details>

## Connect an agent

Open **Agent connection** in the app and choose by the agent you use:

| Your agent | Choose | You need |
|---|---|---|
| Gemini, Claude, Muse, Antigravity, or Claude Code and Codex away from the phone | [Remote connection](#remote-connection) | A free Tailscale account, or your own domain |
| ChatGPT clients and Dot | [ChatGPT (Dot) official tunnel](#chatgpt-dot-official-tunnel) | An OpenAI API key |
| An agent on the same phone, or on a computer connected to it by USB | [Local MCP](#local-mcp) | Nothing else |

### Remote connection

First give the phone a public address, in one of three ways:

| Method | Good to know |
|---|---|
| **Built-in Tailscale** | The easiest. No domain to buy, no Tailscale app to install, and Android's VPN slot stays free |
| **Cloudflare Tunnel** (root edition) | Uses your own domain, with `cloudflared` built in. In our test from mainland China it answered much faster than Tailscale |
| **Custom external tunnel** | For an HTTPS tunnel or reverse proxy you already have |

<details>
<summary><b>Set up Tailscale</b></summary>

1. Open **Remote connection** and choose **Built-in Tailscale · Public Funnel**. If the agent is in the same Tailscale network as the phone, choose **Tailnet only**.
2. Tap **Save and start Tailscale** and sign in. If you are asked to enable Funnel, follow the link.

The phone gets an address such as `https://<device>.<tailnet>.ts.net/mcp`. Funnel traffic passes through Tailscale's relays, which can be very slow from mainland China: the agent keeps "connecting" or times out. Use one of the other two methods then.

</details>

<details>
<summary><b>Set up Cloudflare Tunnel (root edition)</b></summary>

You need a domain that is already on Cloudflare.

1. Open **Remote connection**, choose **Cloudflare Tunnel** and tap **Open Cloudflare tunnels** to create one. Pick any system and copy the whole install command it shows. You need not run it.
2. Back in the app, tap **Paste from clipboard**. The token is picked out for you. Enter your domain and save.
3. Add the route in Cloudflare, using the values the app lists for each field.

</details>

<details>
<summary><b>Use your own tunnel</b></summary>

1. Point your HTTPS address at `http://127.0.0.1:8765` on the phone (root edition: `8766`), and leave the `Host` header unchanged.
2. Open **Remote connection**, choose **Custom external tunnel**, enter the address, such as `https://phone.example.com`, and save.

</details>

Then add that address to your agent:

1. On the **Remote connection** page, pick your agent. The page shows where to add the connection and what to copy.
2. When the agent opens its sign-in page, tap **Get pairing code** on the phone and enter the 6 digits there.

> [!NOTE]
> Gemini connections can only be added on its website. Use a computer browser, or switch your phone's browser to the desktop site. After that, the Gemini app on your phone can use the connection too.
>
> If Muse asks for a client ID, enter any letters or digits, such as `1`.

Approved agents are listed on the same page, where you can rename or revoke them.

### ChatGPT (Dot) official tunnel

The phone asks OpenAI for work, so no port is opened and no public address is needed.

<details>
<summary><b>Set it up</b></summary>

1. On the [OpenAI platform](https://platform.openai.com/settings/organization/tunnels), create a Secure MCP Tunnel and an [API key](https://platform.openai.com/api-keys) that may use it.
2. In the app, open **ChatGPT (Dot) official tunnel**, enter the Tunnel ID and the key, and turn it on.
3. In a computer browser, open [ChatGPT plugins](https://chatgpt.com/plugins) and choose **Add → Add custom MCP server**. Select your tunnel under **Connection**, set Authentication to **No authentication**, create it as a plugin and install it.
4. In a new conversation, type `@` and choose the plugin.

</details>

### Local MCP

1. Turn on **Local MCP** and tap **Copy setup prompt**.
2. Paste it into your agent (Codex, Claude Code, opencode and others). The agent sets itself up and checks the connection.

The prompt contains your access token, so treat it like a password.

<details>
<summary><b>Set it up by hand</b></summary>

The address is `http://127.0.0.1:8765/mcp` (root edition: `8766`), with the header `Authorization: Bearer <token>`. From a computer, forward the port first:

```bash
adb forward tcp:8765 tcp:8765
```

Claude Code:

```bash
claude mcp add --transport http droidbridge http://127.0.0.1:8765/mcp --header "Authorization: Bearer <token>"
```

Codex, with the token in the environment variable `DROIDBRIDGE_TOKEN`:

```bash
codex mcp add droidbridge --url http://127.0.0.1:8765/mcp --bearer-token-env-var DROIDBRIDGE_TOKEN
```

The endpoint speaks MCP 2026-07-28 and also serves clients that begin with `initialize` (2025-03-26, 2025-06-18 and 2025-11-25). The setup prompt's template is in [AGENT-SETUP.md](AGENT-SETUP.md).

</details>

### Custom port

The port is `8765` (root edition: `8766`). Change it under **Settings → Port**; every connection then restarts by itself. What is left for you to do:

| Connection | After the port changed |
|---|---|
| Built-in Tailscale, ChatGPT (Dot) official tunnel | Nothing |
| Cloudflare Tunnel | In Cloudflare, set the service URL of the route to `http://127.0.0.1:<new port>` |
| Custom external tunnel | Point the tunnel to `http://127.0.0.1:<new port>` |
| Local MCP | Give the agent the new address, or copy the setup prompt to it again |

### Common errors

For a failed remote connection, first look at **Remote connection** in the app: it shows why the last sign-in failed.

| What you see | Cause and fix |
|---|---|
| "Unknown client" | Up to 0.9.5, only client IDs that DroidBridge issued are accepted. Update to 0.9.6 or later, then enter any letters or digits if the agent asks for an ID, such as `1` |
| 403 with `error 1010` | Cloudflare refuses the default signature of some programs, such as Python's `urllib`, and the request never reaches the phone. Send a `User-Agent` of your own, for example `DroidBridge-Connector/1.0`. If the agent cannot, turn off **Browser integrity check** in Cloudflare under **Security → Settings**; this applies to the whole domain |
| 403 without that number, through your own tunnel | The tunnel rewrites the `Host` header. Leave it as it is |
| 401 before signing in | Normal. The agent has to open the sign-in page and pair |
| 502, 503 or 530 | The tunnel is up but DroidBridge is not, the phone is offline, or the port was changed and Cloudflare or your own tunnel still points to the old one. Up to 0.9.6, the tunnel could also lose its connection unnoticed: update, or turn the remote connection off and on. Open DroidBridge, check that the remote connection is on, and try again after a minute |
| Muse: "We couldn't complete this app connection" after pairing | The browser that opened the sign-in page is signed in to another Muse account than the Muse app. Use the same account in both, then connect again |
| "Authorization expired", or the pairing code is refused | The sign-in page and the pairing code last 10 minutes, and 5 wrong codes end the pairing. Start again from the agent and get a new code |
| `invalid_target` | The agent still has an old address. Add the connection again with the address the app shows now |
| The agent connected before and now has to sign in again | An approval ends when you revoke it or after 30 days without use. Pair again |

## Automations

Have an agent create one once, and the phone keeps running it, with no agent, computer or open conversation.

- **When it runs:** at a set time, every so often (1 minute to 30 days), by a calendar rule, when an app shows a notification, when the network changes or DroidBridge starts, or only when you run it.
- **What it can do:** open apps and web addresses, tap and type, send you a notification, manage and download files, run commands and check the network, with conditions, repeats and waits.
- **You can see it:** each run appears in the recent activity on the home page, where you can open or cancel it. A failed run names the step and the cause.

In the root edition, automations need no app. They carry on after a reboot and wake the system when a run is due.

<details>
<summary><b>Example: open "Network & internet" in Settings every day at 8:00</b></summary>

This is what an agent saves with `automation` → `save`. You don't have to write it yourself:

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

`element` looks for the control by text, description or resource id when the run happens, so it still works if the layout moved. A run can take up to one hour.

</details>

## Tools

| Tool | What an agent does with it |
|---|---|
| `visual` | See the screen, tap, multi-tap, swipe, drag, pinch, rotate, type and press keys, up to 30 steps at once; read a long list in one go; work on the second screen and hand an app to you |
| `android` | Find, open and install apps (`.apk`, `.xapk`, `.apks`, `.apkm`); use the clipboard; read and reply to notifications, and send you one |
| `filesystem` | Find, read, write, move, delete, zip and download files |
| `command` | Run commands |
| `network` | Diagnose DNS, TCP and TLS; in the root edition, also capture and inject traffic |
| `automation` | Create and manage automations |
| `task_control` | Follow and cancel background tasks |
| `context` | Read DroidBridge's status, capabilities and fault records |

Every tool says whether it only reads or can change something. Clients such as ChatGPT use this to ask you before they act.

## Good to know

- The second screen pauses while the phone's screen is off, and DroidBridge never turns the screen on by itself. Unused for 2 minutes, the second screen closes.
- On Android 13 the second screen is experimental: an agent's step there can close your keyboard while you type. Android 14 and later prevent this.
- An agent cannot take an app you are using. It can borrow one that is open in the background, and gives it back afterwards.
- System settings and payment pages hide floating windows, including ours. This is Android's protection, and DroidBridge does not work around it.
- Shizuku may have to be started again after a reboot.
- Phones from different makers can behave differently. If something does not work, please [tell us](https://github.com/zephyr7030/DroidBridge/issues).

## Screenshots

| Home | Execution & access | Agent connection | Settings |
|:---:|:---:|:---:|:---:|
| <img src=".github/assets/screenshots/en/home.png" alt="Home page" width="200"> | <img src=".github/assets/screenshots/en/capabilities.png" alt="Execution and access page" width="200"> | <img src=".github/assets/screenshots/en/agents.png" alt="Agent connection page" width="200"> | <img src=".github/assets/screenshots/en/settings.png" alt="Settings page" width="200"> |

## Security and privacy

> [!IMPORTANT]
> A connected agent can use everything you allowed DroidBridge to do on the phone. Only connect agents you trust.

- **No server of ours.** We run no server and collect no usage data.
- **Remote agents are approved one by one.** You create the pairing code on the phone. It works once, for 10 minutes, and is void after 5 wrong attempts. The phone stores only hashes of the tokens it issues.
- **Local MCP listens on the phone only** and always requires its token. The remote address does not accept that token.
- **Keys are protected.** The ChatGPT tunnel key is encrypted with the Android Keystore; in the root edition only root can read it.
- **The activity log stays on the phone.** It keeps the last 500 calls with their commands, file paths and apps, but no output, typed text or screen content. A command can contain a password you gave the agent; clear the log under **Settings → Activity**.
- **Updates are signed.** The app checks the signature before it installs an update, and every release includes `SHA256SUMS.txt`.

Please report vulnerabilities privately, as described in [SECURITY.md](SECURITY.md).

## Community and support

- **Chat:** [Telegram group](https://t.me/anDroidBridge)
- **Report a problem:** [GitHub Issues](https://github.com/zephyr7030/DroidBridge/issues)
- **Build from source:** see [CONTRIBUTING.md](CONTRIBUTING.md)
- **Support the author:** DroidBridge is made in spare time, and you can support it on [Ko-fi](https://ko-fi.com/zephyr7030)

Thanks to **Mike** ([@mikex8593-ai](https://github.com/mikex8593-ai)) for careful testing on a Pixel, a Fold and a Chromebook. Their reports led to several stability fixes, the x86_64 build ChromeOS needs, and faster screenshots.

The Japanese interface builds on the translation by [@yuan-dev39](https://github.com/yuan-dev39). If something reads oddly, please [tell us](https://github.com/zephyr7030/DroidBridge/issues).

## License

[Apache License 2.0](LICENSE). Third-party components are listed in [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt).

DroidBridge is an independent project, not affiliated with or endorsed by OpenAI, Anthropic, Google, Tailscale, Cloudflare, Magisk or Shizuku. Product names are trademarks of their respective owners.
