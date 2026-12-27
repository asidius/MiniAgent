---
name: windows-config
description: Change Windows settings, the registry, PowerShell profile, Windows Terminal or installed apps. Use for any "set up / tweak my PC" request.
---
- Say what you will change before changing it. Prefer per-user (HKCU) over machine-wide.
- Back up first: `reg export <key> backup.reg`; copy config files to `<name>.bak`.
- Install software with winget. Never pipe a download into `iex`.
- Do not disable Defender, the firewall, UAC or SmartScreen.
- Finish by listing what changed and how to undo it.
