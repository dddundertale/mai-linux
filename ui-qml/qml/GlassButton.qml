import QtQuick
import QtQuick.Controls

Button {
    id: btn
    property color accentColor: "#38bdf8"
    implicitHeight: 36
    implicitWidth: Math.max(88, labelItem.implicitWidth + 28)

    contentItem: Text {
        id: labelItem
        text: btn.text
        color: btn.hovered ? "#ffffff" : "#e2e8f0"
        font.pixelSize: 13
        font.bold: true
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    background: Rectangle {
        radius: 12
        color: btn.down ? "#4538bdf8" : (btn.hovered ? "#331e293b" : "#440f172a")
        border.color: btn.hovered ? btn.accentColor : "#33ffffff"
        border.width: 1
        Behavior on color { ColorAnimation { duration: 140 } }
        Behavior on border.color { ColorAnimation { duration: 140 } }
    }

    MouseArea {
        anchors.fill: parent
        acceptedButtons: Qt.NoButton
        cursorShape: Qt.PointingHandCursor
    }
}
