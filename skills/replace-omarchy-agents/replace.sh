#!/bin/bash
# Swap Omarchy's Agents panel for MiniAgent.  Usage: replace.sh [on|off|status]
set -euo pipefail

here=$(cd "$(dirname "$(readlink -f "$0")")" && pwd)
plugin=~/.config/omarchy/plugins/miniagent.agents
bindings=~/.config/hypr/bindings.lua
autostart=~/.config/autostart/miniagent.desktop
saved=~/.local/state/miniagent/omarchy-panel.json
shelljson=~/.config/omarchy/shell.json
release=https://github.com/asidius/MiniAgent/releases/latest/download/miniagent-x86_64.pkg.tar.zst

# Where the panel sits on the bar, with its settings, so "off" can put it back.
remember() {
  local file=$shelljson had=false
  [[ -f $saved ]] && return 0
  [[ -f $file ]] || file=${OMARCHY_PATH:-/usr/share/omarchy}/config/omarchy/shell.json
  [[ -f $autostart ]] && had=true
  mkdir -p "$(dirname "$saved")"
  jq --argjson autostart "$had" '
    [(.bar.layout // {}) | to_entries[] | .key as $section | (.value | to_entries[])
      | select((.value.id? // .value) == "omarchy.agents")
      | {section: $section, index: .key, entry: .value}] as $found
    | ($found[0] // {}) + {autostart: $autostart}' "$file" >"$saved" 2>/dev/null ||
    printf '{"autostart":%s}\n' "$had" >"$saved"
}

enable_panel() {
  local section index key value
  section=$(jq -r '.section // ""' "$saved" 2>/dev/null) || section=""
  if [[ -z $section ]]; then
    # No saved spot: use Omarchy's default, or it lands in the centre.
    omarchy-plugin-enable omarchy.agents --section right --before omarchy.bluetooth ||
      omarchy-plugin-enable omarchy.agents --section right
    return
  fi
  index=$(jq -r .index "$saved")
  omarchy-plugin-enable omarchy.agents --section "$section" --index "$index"
  while IFS=$'\t' read -r key value; do
    omarchy-bar set omarchy.agents "$key" "$value" --json || echo "Could not restore the panel setting $key." >&2
  done < <(jq -r '.entry | objects | del(.id) | to_entries[] | [.key, (.value | tojson)] | join("\t")' "$saved")
}

unbind() {
  [[ -f $bindings ]] && sed -i '/^-- miniagent >>>$/,/^-- miniagent <<<$/d' "$bindings"
  return 0
}

case ${1:-on} in
on)
  command -v omarchy-agent >/dev/null || { echo "This is not Omarchy." >&2; exit 1; }
  # Older builds lack the Usage page. Upgrading needs sudo, so only from a terminal.
  latest=$(curl -fsS -o /dev/null -w '%{redirect_url}' "${release%/download/*}" 2>/dev/null | sed 's|.*/tag/v||') || latest=""
  have=$(pacman -Q miniagent 2>/dev/null | awk '{sub(/-[^-]*$/, "", $2); print $2}') || have=""
  old=false
  [[ -t 0 && -n $have && -n $latest && $have != "$latest" ]] && old=true
  if $old || ! command -v miniagent >/dev/null; then
    tmp=$(mktemp -d)
    curl -fL -o "$tmp/miniagent.pkg.tar.zst" "$release"
    sudo pacman -U "$tmp/miniagent.pkg.tar.zst"
    rm -rf "$tmp"
    # A running copy keeps the old code; the next open starts the new one.
    pkill -x miniagent || true
  fi
  mkdir -p "$plugin" "$(dirname "$bindings")" "$(dirname "$autostart")"
  remember
  cp "$here"/plugin/{manifest.json,BarWidget.qml} "$plugin/"
  omarchy-plugin-disable omarchy.agents
  omarchy-shell shell rescanPlugins
  omarchy-plugin-enable miniagent.agents --section right
  unbind
  cat >>"$bindings" <<'LUA'
-- miniagent >>>
hl.unbind("SUPER + CTRL + X")
o.bind("SUPER + CTRL + X", "Agents", "miniagent")
-- miniagent <<<
LUA
  printf '[Desktop Entry]\nType=Application\nName=MiniAgent\nExec="%s" --hidden\n' "$(command -v miniagent)" >"$autostart"
  hyprctl reload >/dev/null 2>&1 || true
  echo "Done. MiniAgent has replaced the Agents panel."
  ;;
off)
  omarchy-plugin-disable miniagent.agents || true
  rm -rf "$plugin"
  omarchy-shell shell rescanPlugins
  enable_panel
  unbind
  [[ $(jq -r .autostart "$saved" 2>/dev/null) == false ]] && rm -f "$autostart"
  rm -f "$saved"
  hyprctl reload >/dev/null 2>&1 || true
  echo "Done. Omarchy's Agents panel is back."
  ;;
status)
  if grep -qs '^-- miniagent >>>$' "$bindings"; then echo replaced; else echo stock; fi
  ;;
*)
  echo "Usage: replace.sh [on|off|status]" >&2
  exit 1
  ;;
esac
