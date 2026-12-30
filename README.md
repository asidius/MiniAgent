<p align="center"><img src="docs/banner.png" alt="MiniAgent" width="100%"></p>

<p align="center"><b>One window for your coding agents, with Mini to look after it.</b><br>
<sub>Windows 10/11 and Arch Linux. Inspired by Omarchy. Agents use your own accounts.</sub></p>

<p align="center">
<a href="https://github.com/asidius/MiniAgent/releases/latest/download/MiniAgent-Setup.exe"><img src="docs/btn-windows.png" alt="Download for Windows" width="260"></a>
&nbsp;
<a href="https://github.com/asidius/MiniAgent/releases/latest/download/miniagent-x86_64.pkg.tar.zst"><img src="docs/btn-arch.png" alt="Download for Arch Linux" width="260"></a>
</p>

<p align="center">
<a href="#start">Get started</a> &nbsp;·&nbsp;
<a href="#use">Using it</a> &nbsp;·&nbsp;
<a href="#features">Features</a> &nbsp;·&nbsp;
<a href="#more">Good to know</a>
</p>

<p align="center"><img src="docs/home.png" alt="MiniAgent home screen" width="100%"></p>

<a name="start"></a>
<p><img src="docs/h-start.png" alt="Get started" width="100%"></p>

**Windows**

1. Run `MiniAgent-Setup.exe`. It is unsigned, so SmartScreen will ask.
2. Open MiniAgent from the tray. Windows Terminal is recommended.

Node.js is installed for you on the first agent install.

**Arch, CachyOS, Omarchy**

```sh
sudo pacman -U miniagent-x86_64.pkg.tar.zst
```

Then open MiniAgent from the app launcher.

- The tray icon needs a bar with a tray, such as Waybar. Without one, run `miniagent` again to reopen the window.
- Agents open in `$TERMINAL` or the first terminal found. npm agents install into `~/.local`.

> The Arch version is not yet confirmed on real hardware.

**Updates:** MiniAgent checks for a new release. Click **Update now** to install it (Arch asks for your password).

<a name="use"></a>
<p><img src="docs/h-use.png" alt="Using it" width="100%"></p>

Claude Code runs hidden and Mini shows the conversation, with Allow/Deny cards, past chats and a jump to the terminal. It uses your own Claude Code sign-in.

The switch above the chat changes to Hermes, run hidden through `hermes acp`. It keeps its own model, memory and skills; set those up once in a terminal (`hermes setup`). Telegram and other messaging channels stay Hermes's own. For Hermes only, turn off **Claude Code** under Settings, General (`claude_off` in `config.json`).

**Shortcuts**

| Action | Windows | Linux command |
|---|---|---|
| Launch default agent | `Win+Ctrl+Shift+A` | `miniagent --launch` |
| Open MiniAgent | `Win+Ctrl+X` | `miniagent` |
| Agent console | ``Win+Ctrl+` `` | `miniagent --console` |

On Linux, bind the commands yourself. Hyprland: `bind = SUPER SHIFT, A, exec, miniagent --launch`.

<a name="features"></a>
<p><img src="docs/h-features.png" alt="Features" width="100%"></p>

| Omarchy | MiniAgent |
|---|---|
| Agent install and launch | 23 agents; 17 one-click via npm, the rest open their installer page |
| Default agent | Settings > Agents |
| Agents panel and limits | Claude and Codex 5-hour and weekly limits, Claude 7-day tokens, 95% warning |
| Several subscriptions | Claude, Codex and Grok accounts |
| Local models | Ollama, LM Studio or another machine; runs Claude Code, Codex, OpenCode, Qwen or Copilot on them |
| Shared instructions and skills | `.agents/AGENTS.md` in your user folder, copied to each agent |
| Crash diagnosis | Windows: watches the Application log, hands the crash to your agent |
| Quake console | Windows: Terminal drop-down. Linux: `miniagent --console` |
| Theme | Windows: Mini Vinyl Terminal profile |
| Make theme / app / game | **Make +** in the sidebar |

**On Omarchy**, the Agents page does the job of the Agents panel: the same usage records and limits, subscriptions, providers, local models and default agent, all through Omarchy's own commands. **Replace Omarchy's Agents panel** at the bottom of General turns the bar panel off and points `Super+Ctrl+X` at MiniAgent; the same button puts it back.

Or let Omarchy's agent do it: tell it to read [skills/replace-omarchy-agents](skills/replace-omarchy-agents/SKILL.md) in this repo and follow it.

Not on that page: drag to reorder lines, merged totals from other machines, the per-model breakdown, and panel keyboard navigation. Voice (Omi) stays Omarchy's own.

Not ported on Windows: voice, agent control of the desktop, theme preview studio, limits for other providers.

<a name="more"></a>
<p><img src="docs/h-more.png" alt="Good to know" width="100%"></p>

**Safety:** unlike Omarchy, agents **ask before acting** by default. Turn on *Unattended mode* in Settings to change that.

<details>
<summary><b>Build it yourself, and fonts</b></summary>

`cargo test`, then `cargo build --release --target x86_64-pc-windows-gnu` for Windows, or `cd linux && makepkg -si` on Arch.

## Audit log

Settings, then **Audit log** records what MiniAgent sends to and receives from agents. **View audit log** opens one searchable page with that record, Hermes's own history (terminal, gateway, scheduled jobs) and the system log. **Set up system logging** records programs started and network connections: built-in Sysmon on Windows 11 (also DNS lookups), auditd on Linux.

A log password is required. MiniAgent's log and the log page are encrypted; the password is typed in the page and cannot be recovered. Passwords, keys and tokens are masked by pattern, which can miss some. The delete buttons remove MiniAgent's logs or the system log.

Limits: nothing inside Docker or WSL is seen by the system log, and Sysmon or auditd record all your programs, not only agents. The system log and Hermes's own history are not encrypted or masked. Files under MiniAgent's folder and Hermes history can be changed by anything running as you. Exports from the page are plain text.

`tools/readme_art.py` draws the README graphics.

JetBrains Mono, Playfair Display and a subset of Noto Serif CJK, all under the SIL Open Font License.

</details>
