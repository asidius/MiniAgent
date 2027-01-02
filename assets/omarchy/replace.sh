#!/bin/bash
# Put MiniAgent in place of Omarchy's agent, for this user.  Usage: replace.sh on|off
set -euo pipefail

here=$(dirname "$(readlink -f "$0")")
state=${XDG_STATE_HOME:-$HOME/.local/state}/miniagent
block=$state/block
plugin=$HOME/.config/omarchy/plugins/miniagent.agents
bindings=$HOME/.config/hypr/bindings.lua
envfile=$HOME/.config/environment.d/90-miniagent.conf
saved=$state/omarchy-panel
shelljson=$HOME/.config/omarchy/shell.json
# Everything that starts Omarchy's agent, by name.
commands="omarchy-agent omarchy-agent-prompt omarchy-agent-desktop omarchy-agent-resume omarchy-voice"

unedit() {
  [[ -f $bindings ]] && sed -i '/^-- miniagent >>>$/,/^-- miniagent <<<$/d' "$bindings"
  return 0
}

case ${1:-} in
on)
  command -v omarchy-plugin-enable >/dev/null || { echo "This is not Omarchy." >&2; exit 1; }
  mkdir -p "$block" "$plugin" "$(dirname "$bindings")" "$(dirname "$envfile")"

  # Where the Agents panel sat, so "off" can put it back.
  if [[ ! -f $saved ]]; then
    file=$shelljson
    [[ -f $file ]] || file=${OMARCHY_PATH:-/usr/share/omarchy}/config/omarchy/shell.json
    jq -r '[(.bar.layout // {}) | to_entries[] | .key as $s | (.value | to_entries[])
      | select((.value.id? // .value) == "omarchy.agents") | "\($s) \(.key)"] | first // "right -"' \
      "$file" >"$saved" 2>/dev/null || echo "right -" >"$saved"
  fi

  for name in $commands; do
    cat >"$block/$name" <<'STUB'
#!/bin/sh
# Written by MiniAgent. Opens MiniAgent instead of Omarchy's agent.
name=${0##*/}
real=${OMARCHY_PATH:-/usr/share/omarchy}/bin/$name
[ -x "$real" ] || real=/usr/bin/$name
command -v miniagent >/dev/null || exec "$real" "$@"
case " $* " in *" --check "*) exit 1 ;; esac
if [ "$name" = omarchy-voice ] && [ "${1:-toggle}" != toggle ]; then exit 0; fi
exec miniagent --launch
STUB
    chmod 755 "$block/$name"
  done
  pkill -f 'python3 -m omarchy_voice' 2>/dev/null || true

  cp "$here"/{manifest.json,BarWidget.qml} "$plugin/"
  omarchy-plugin-disable omarchy.agents
  omarchy-shell shell rescanPlugins
  omarchy-plugin-enable miniagent.agents --section right

  unedit
  cat >>"$bindings" <<'LUA'
-- miniagent >>>
-- Found ahead of Omarchy's own commands.
hl.env("PATH", os.getenv("HOME") .. "/.local/state/miniagent/block:" .. (os.getenv("OMARCHY_PATH") or "/usr/share/omarchy") .. "/bin:" .. os.getenv("PATH"))
hl.unbind("SUPER + CTRL + X")
o.bind("SUPER + CTRL + X", "Agents", "miniagent")
-- miniagent <<<
LUA
  printf 'PATH=%s:${PATH}\n' "$block" >"$envfile"
  hyprctl reload >/dev/null 2>&1 || true
  echo "Done. Log out and back in to finish."
  ;;
off)
  omarchy-plugin-disable miniagent.agents || true
  rm -rf "$plugin" "$block" "$envfile"
  omarchy-shell shell rescanPlugins
  read -r section index <"$saved" 2>/dev/null || { section=right index=-; }
  if [[ $index == - ]]; then
    omarchy-plugin-enable omarchy.agents --section "$section"
  else
    omarchy-plugin-enable omarchy.agents --section "$section" --index "$index"
  fi
  unedit
  rm -f "$saved"
  hyprctl reload >/dev/null 2>&1 || true
  echo "Done. Omarchy's agent is back. Log out and back in to finish."
  ;;
*)
  echo "Usage: replace.sh on|off" >&2
  exit 1
  ;;
esac
