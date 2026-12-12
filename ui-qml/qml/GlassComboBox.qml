import QtQuick
import QtQuick.Controls

ComboBox {
    id: combo
    implicitHeight: 36
    implicitWidth: 140

    contentItem: Text {
        leftPadding: 12
        rightPadding: combo.indicator.width + 12
        text: combo.displayText
        color: "#f8fafc"
        font.pixelSize: 13
        verticalAlignment: Text.AlignVCenter
        elide: Text.ElideRight
    }

    indicator: Canvas {
        x: combo.width - width - 10
        y: (combo.height - height) / 2
        width: 12
        height: 8
        onPaint: {
            var ctx = getContext("2d")
            ctx.reset()
            ctx.strokeStyle = "#94a3b8"
            ctx.lineWidth = 2
            ctx.lineCap = "round"
            ctx.lineJoin = "round"
            ctx.beginPath()
            ctx.moveTo(2, 2)
            ctx.lineTo(6, 6)
            ctx.lineTo(10, 2)
            ctx.stroke()
        }
    }

    background: Rectangle {
        radius: 12
        color: combo.hovered || combo.pressed ? "#551e293b" : "#440f172a"
        border.color: combo.pressed ? "#8038bdf8" : "#33ffffff"
        border.width: 1
        Behavior on color { ColorAnimation { duration: 140 } }
    }

    delegate: ItemDelegate {
        width: combo.width
        height: 34
        contentItem: Text {
            text: modelData !== undefined ? (combo.textRole ? modelData[combo.textRole] : modelData) : ""
            color: highlighted ? "#7dd3fc" : "#e2e8f0"
            font.pixelSize: 13
            verticalAlignment: Text.AlignVCenter
        }
        background: Rectangle {
            radius: 9
            color: highlighted ? "#3338bdf8" : "transparent"
        }
    }

    popup: Popup {
        y: combo.height + 4
        width: combo.width
        implicitHeight: contentItem.implicitHeight + 8
        padding: 4
        contentItem: ListView {
            clip: true
            implicitHeight: contentHeight
            model: combo.popup.visible ? combo.delegateModel : null
            currentIndex: combo.highlightedIndex
            ScrollIndicator.vertical: ScrollIndicator {}
        }
        background: Rectangle {
            radius: 14
            color: "#e6111827"
            border.color: "#44ffffff"
            border.width: 1
        }
    }
}
