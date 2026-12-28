# MiniAgent

![MiniAgent home screen](docs/home.png)

Omarchy-style coding agent hub for Windows and Arch Linux.

## Install

### Windows
Get `MiniAgent-Setup.exe` from [Releases](../../releases). It is unsigned, so SmartScreen will ask.

Needs Windows 10 or 11. Windows Terminal recommended. Node.js is installed for you on the first agent install.

Updates: MiniAgent checks for a new release and installs it when you click **Update now**.

### Arch, CachyOS, Omarchy
Download `miniagent-x86_64.pkg.tar.zst` from [Releases](../../releases), then:

```sh
sudo pacman -U miniagent-x86_64.pkg.tar.zst
```

Differences from Windows:
- Tray icon needs a bar with a tray, such as Waybar. Without one, run `miniagent` again to reopen the window.
- No crash watch or built-in hotkeys. Bind `miniagent --launch` and `miniagent --console` to keys. On Hyprland: `bind = SUPER SHIFT, A, exec, miniagent --launch`.
- Agents open in `$TERMINAL` or the first terminal found. npm agents install into `~/.local`.

Not yet confirmed on real hardware.

## Chat
Claude Code runs hidden and Mini shows the conversation, with Allow/Deny cards, past chats and a jump to the terminal. It uses your own Claude Code sign-in.

The switch above the chat changes to Hermes, run hidden through `hermes acp`. It keeps its own model, memory and skills; set those up once in a terminal (`hermes setup`). Telegram and other messaging channels stay Hermes's own.

## Look
Paper on black, in the same dossier style as MiniNord: title plate, framed Claude / Hermes, folder and terminal boxes, `//` on what is chosen.

## Features
| Omarchy | MiniAgent |
|---|---|
| Agent install and launch | 23 agents; 17 one-click via npm, the rest open their installer page |
| Default agent | Settings > Agents |
| Agents panel and limits | Claude and Codex 5-hour and weekly limits, Claude 7-day tokens, 95% warning |
| Several subscriptions | Claude, Codex and Grok accounts |
| Local models | Ollama, LM Studio or another machine; runs Claude Code, Codex, OpenCode, Qwen or Copilot on them |
| Shared instructions and skills | `%USERPROFILE%\.agents\AGENTS.md`, copied to each agent |
| Crash diagnosis | Watches the Application log, hands the crash to your agent |
| Quake console | Windows Terminal drop-down |
| Theme | Mini Vinyl Windows Terminal profile |
| Make theme / app / game | Buttons under Settings > Usage |

Not ported yet: voice (Omavoice), agent control of the desktop, theme preview studio, limits for other providers.

## Hotkeys (Windows)
- `Win+Ctrl+Shift+A` launch default agent
- `Win+Ctrl+X` open MiniAgent
- ``Win+Ctrl+` `` agent console

## Safety
Unlike Omarchy, agents **ask before acting** by default. Turn on *Unattended mode* in Settings to change that.

## Build
`cargo test`, then `cargo build --release --target x86_64-pc-windows-gnu` for Windows, or `cd linux && makepkg -si` on Arch.

## Fonts

JetBrains Mono, Playfair Display and a subset of Noto Serif CJK, all under the SIL Open Font License.
