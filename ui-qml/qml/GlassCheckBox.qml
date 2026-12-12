import QtQuick
import QtQuick.Controls

CheckBox {
    id: chk
    property color accentColor: "#38bdf8"
    implicitHeight: 32

    indicator: Rectangle {
        implicitWidth: 42
        implicitHeight: 24
        x: chk.leftPadding
        y: parent.height / 2 - height / 2
        radius: 12
        color: chk.checked ? Qt.rgba(chk.accentColor.r, chk.accentColor.g, chk.accentColor.b, 0.34) : "#440f172a"
        border.color: chk.checked ? chk.accentColor : "#44ffffff"
        border.width: 1
        Behavior on color { ColorAnimation { duration: 150 } }
        Behavior on border.color { ColorAnimation { duration: 150 } }

        Rectangle {
            x: chk.checked ? parent.width - width - 3 : 3
            y: (parent.height - height) / 2
            width: 18
            height: 18
            radius: 9
            color: chk.checked ? chk.accentColor : "#cbd5e1"
            Behavior on x { NumberAnimation { duration: 160; easing.type: Easing.OutCubic } }
        }
    }

    contentItem: Text {
        text: chk.text
        color: chk.checked ? "#f8fafc" : "#cbd5e1"
        font.pixelSize: 13
        verticalAlignment: Text.AlignVCenter
        leftPadding: chk.indicator.width + chk.spacing
    }
}
