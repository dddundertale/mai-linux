import QtQuick
import QtQuick.Controls

SpinBox {
    id: spin
    implicitHeight: 36
    implicitWidth: 116
    editable: false

    contentItem: Text {
        text: spin.textFromValue(spin.value, spin.locale)
        color: "#f8fafc"
        font.pixelSize: 13
        font.bold: true
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
    }

    up.indicator: Rectangle {
        x: parent.width - width - 3
        y: 3
        width: 30
        height: parent.height - 6
        radius: 9
        color: spin.up.pressed ? "#4538bdf8" : (spin.up.hovered ? "#33ffffff" : "#1affffff")
        Text {
            anchors.centerIn: parent
            text: "+"
            color: "#e2e8f0"
            font.pixelSize: 15
            font.bold: true
        }
    }

    down.indicator: Rectangle {
        x: 3
        y: 3
        width: 30
        height: parent.height - 6
        radius: 9
        color: spin.down.pressed ? "#4538bdf8" : (spin.down.hovered ? "#33ffffff" : "#1affffff")
        Text {
            anchors.centerIn: parent
            text: "−"
            color: "#e2e8f0"
            font.pixelSize: 15
            font.bold: true
        }
    }

    background: Rectangle {
        radius: 12
        color: "#440f172a"
        border.color: "#33ffffff"
        border.width: 1
    }
}
