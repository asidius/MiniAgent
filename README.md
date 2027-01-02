# MiniAgent

A desktop app for [Hermes Agent](https://github.com/NousResearch/hermes-agent), kept in bounds. Windows 10/11 and Arch Linux.

Downloads: [latest release](https://github.com/asidius/MiniAgent/releases/latest).

## Start

1. Install: run `MiniAgent-Setup.exe`, or `sudo pacman -U miniagent-x86_64.pkg.tar.zst`.
2. Open MiniAgent. If Hermes is missing, a terminal opens and sets it up:
   - installs Hermes from [hermesagent.com](https://hermesagent.com) (its own setup wizard is skipped)
   - locks it down (your password)
   - opens `hermes model`: pick Anthropic and sign in, or paste an API key
3. Send a message.

Stopped part way? Press **Continue setup** on the home screen.

## Security

| | Linux | Windows |
|---|---|---|
| Hermes sees only `~/.hermes` and the work folder | yes (bubblewrap) | no |
| Web only while your message is being answered (switch in General) | yes | no |
| Asks before risky commands, messages, connected apps, scheduled jobs | yes | yes |
| Rules need an administrator to change | yes (`/etc/hermes`) | yes (`ProgramData\hermes`) |

- Ordinary commands, web and file edits in the work folder run without asking. Commands Hermes flags as dangerous still ask. This is pattern matching and can miss some.
- The rules are in [assets/policy.yaml](assets/policy.yaml). MiniAgent will not start Hermes without them.
- Use a project folder. Everything in it is readable, `.env` files included (reading those by tool is denied; an allowed command still can).
- On Linux, **Web only while answering** (on by default) lets the sandbox reach the public web only between your message and its answer. Otherwise only Claude is reachable. Your own computer and network never are. While an answer is running, a command can send out what it can read, your Claude sign-in included. The terminal button and Phone need the switch off.
- Hermes keeps your sign-in or API key in `~/.hermes`, which an allowed command can read. Set a spend limit on a key.
- `hermes` started outside MiniAgent is not sandboxed.

## Omarchy

**Settings > General > Replace Omarchy's agent** (shown on Omarchy only). Omarchy's agent commands, Agents panel and Omi voice open MiniAgent instead. Log out and back in after. The same button restores them.

It stops launches by name, not by full path, and running `hermes` or `claude` yourself still works.

## Claude

Either works:

- **Your sign-in:** run `hermes model` in a terminal and pick Anthropic. Hermes keeps it in `~/.hermes`. Anthropic decides which plans and apps may use it ([terms](https://code.claude.com/docs/en/legal-and-compliance)).
- **API key:** **Set API key**, from the [Anthropic console](https://console.anthropic.com). Billed per use.

A Claude Code sign-in is not borrowed.

## Phone

**Settings > Phone > Start** answers Telegram and other channels. Set them up in Hermes first. On Linux the gateway runs in the sandbox, only while MiniAgent runs.

## Audit log

**Settings > General**. Needs a password. The log is encrypted; passwords and keys are masked by pattern, which can miss some.

## Uninstall

**Settings > General > Uninstall everything**. Type `YES` in the terminal. It removes Hermes (with its sign-in, keys, chats and settings), the lock rules, MiniAgent's data and MiniAgent, and undoes the Omarchy switch. Your work folder stays.

System logging you set up: its Linux audit rule is removed; Windows Sysmon stays.

Removing only the app (`pacman -R miniagent`, or Windows Apps) leaves the rest in place.

By hand, on Linux, after **Restore Omarchy's agent** if you used it:

```bash
hermes uninstall --full --yes
sudo rm /etc/hermes/config.yaml /etc/hermes/.env
rm -rf ~/.config/MiniAgent ~/.config/autostart/miniagent.desktop
sudo pacman -R miniagent
```

## Signed updates

Off until a release key exists. Once, from a checkout, with `gh` signed in:

```bash
bash tools/make-signing-key.sh
git add assets/update.pub && git commit -m "Sign updates" && git push
```

Apps from that release on install only updates signed with the key. Back up `miniagent-signing.pem` somewhere offline, then delete it. The copy in GitHub's secrets signs releases, so protect the account with two-factor sign-in: whoever controls it can still publish signed builds.

## Build

`cargo test`, then `cd linux && makepkg -si`, or `cargo build --release --target x86_64-pc-windows-gnu`.

Fonts: JetBrains Mono and Playfair Display, SIL Open Font License.
