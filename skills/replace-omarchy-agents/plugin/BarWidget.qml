import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Ui

// Takes over from omarchy.agents: the bar button, its urgent colour, and the
// IPC name Omarchy's own commands call to open the panel.
BarWidget {
  id: root
  moduleName: "miniagent.agents"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  property bool urgent: false

  function open() { Quickshell.execDetached(["miniagent"]) }
  function refresh() { if (!update.running) update.running = true }

  Process {
    id: update
    command: ["omarchy-agent-usage-update"]
    onExited: check.running = true
  }
  Process {
    id: check
    command: ["bash", "-c", "cat ~/.local/state/omarchy/agents/usage/*.json 2>/dev/null | jq -s 'any(.[].limits[]?; .percent >= 0.9)'"]
    stdout: StdioCollector { onStreamFinished: root.urgent = String(text).trim() === "true" }
  }
  // The panel was what kept the records fresh.
  Timer {
    interval: root.urgent ? 180000 : 900000
    running: true
    repeat: true
    triggeredOnStart: true
    onTriggered: root.refresh()
  }

  IpcHandler {
    target: "omarchy.agents"
    function open(): void { root.open() }
    function toggle(): void { root.open() }
    function close(): void {}
    function refresh(): void { root.refresh() }
    function showAgent(id: string, shown: string): void {}
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: "\u{F06A9}"
    active: root.urgent
    tooltipText: "MiniAgent"
    onPressed: function(mouseButton) {
      if (mouseButton === Qt.RightButton) Quickshell.execDetached(["omarchy-agent", "--pick"])
      else root.open()
    }
  }
}
