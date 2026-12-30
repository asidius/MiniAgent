---
name: replace-omarchy-agents
description: >
  Replace Omarchy's Agents bar panel with MiniAgent, check that it worked, or put the panel back. Use when asked to install MiniAgent on Omarchy, remove or replace the Agents panel or Agents app, or undo that. Triggers: MiniAgent, replace agents panel, remove omarchy agents, restore agents panel.
---

# Replace Omarchy's Agents panel with MiniAgent

`replace.sh` beside this file does the whole job and is safe to run again.

```bash
bash replace.sh on       # install or update MiniAgent, then swap
bash replace.sh status   # "replaced" or "stock"
bash replace.sh off      # put the panel back: same bar spot, settings and autostart state
```

`on` needs the user's sudo password if MiniAgent is missing or out of date. Run it in a terminal they can type into, and never ask for the password in chat.

## What changes

- `omarchy.agents` is disabled, not deleted. Never edit files under `$OMARCHY_PATH`.
- `~/.config/omarchy/plugins/miniagent.agents/`: bar button, urgent colour, usage refresh, and the `omarchy.agents` IPC name.
- `~/.config/hypr/bindings.lua`: a marked block points `Super+Ctrl+X` at MiniAgent.
- `~/.config/autostart/miniagent.desktop`.

Accounts, usage records, local models and the default agent stay where Omarchy keeps them.

## Check

1. `bash replace.sh status` prints `replaced`.
2. `omarchy-shell omarchy.agents open` opens MiniAgent.
3. The bar shows the MiniAgent button. If not: `omarchy plugin validate ~/.config/omarchy/plugins/miniagent.agents`.
4. Ask the user to press `Super+Ctrl+X`.

## Does not carry over

Drag to reorder, usage merged from other machines, the per-model breakdown, and panel keyboard navigation. Omi's voice command for opening the panel does not find MiniAgent.
