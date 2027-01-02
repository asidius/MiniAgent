# MiniAgent

A desktop app for [Hermes Agent](https://github.com/NousResearch/hermes-agent), kept in bounds. Windows 10/11 and Arch Linux.

Downloads: [latest release](https://github.com/asidius/MiniAgent/releases/latest).

## Start

1. Install: run `MiniAgent-Setup.exe`, or `sudo pacman -U miniagent-x86_64.pkg.tar.zst`.
2. **Settings > Hermes > Install or update**.
3. **Lock down**.
4. **Set API key**.

## Security

| | Linux | Windows |
|---|---|---|
| Hermes sees only `~/.hermes` and the work folder | yes (bubblewrap) | no |
| Asks before commands, code, file writes, web, messages | yes | yes |
| Rules need an administrator to change | yes (`/etc/hermes`) | yes (`ProgramData\hermes`) |

- Answers are **Allow once** or **Deny**.
- The rules are in [assets/policy.yaml](assets/policy.yaml). MiniAgent will not start Hermes without them.
- Use a project folder. Everything in it is readable, `.env` files included (reading those by tool is denied; an allowed command still can).
- The network stays open. A command you allow can send what it can read.
- Hermes keeps its API key in `~/.hermes`, which an allowed command can read. Set a spend limit on the key.
- `hermes` started outside MiniAgent is not sandboxed.

## Claude

Use an [Anthropic API key](https://console.anthropic.com). Anthropic does not allow other apps to route requests through a Free, Pro or Max sign-in ([terms](https://code.claude.com/docs/en/legal-and-compliance)).

## Phone

**Settings > Phone > Start** answers Telegram and other channels. Set them up in Hermes first. On Linux the gateway runs in the sandbox, only while MiniAgent runs.

## Audit log

**Settings > General**. Needs a password. The log is encrypted; passwords and keys are masked by pattern, which can miss some.

## Build

`cargo test`, then `cd linux && makepkg -si`, or `cargo build --release --target x86_64-pc-windows-gnu`.

Fonts: JetBrains Mono and Playfair Display, SIL Open Font License.
