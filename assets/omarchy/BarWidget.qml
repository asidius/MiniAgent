import QtQuick
import Quickshell
import Quickshell.Io
import qs.Commons
import qs.Ui

// Takes over from omarchy.agents: the bar button and the IPC name Omarchy's
// own commands call to open the panel.
BarWidget {
  id: root
  moduleName: "miniagent.agents"
  implicitWidth: button.implicitWidth
  implicitHeight: button.implicitHeight

  function open() { Quickshell.execDetached(["miniagent"]) }

  IpcHandler {
    target: "omarchy.agents"
    function open(): void { root.open() }
    function toggle(): void { root.open() }
    function close(): void {}
    function refresh(): void {}
    function showAgent(id: string, shown: string): void {}
  }

  WidgetButton {
    id: button
    anchors.fill: parent
    bar: root.bar
    text: "\u{F06A9}"
    tooltipText: "MiniAgent"
    onPressed: function(mouseButton) { root.open() }
  }
}
