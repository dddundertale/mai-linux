import QtQuick
import QtQuick.Effects

Item {
    id: panel
    property Item blurSource: null
    property real radius: 20
    property color tintColor: "#580f172a"
    property color borderColor: "#38ffffff"
    property real borderWidth: 1

    property rect _srcRect: Qt.rect(0, 0, width, height)

    function updateRect() {
        if (!blurSource || width <= 0 || height <= 0) return
        var pt = panel.mapToItem(blurSource, 0, 0)
        _srcRect = Qt.rect(pt.x, pt.y, width, height)
    }

    onXChanged: updateRect()
    onYChanged: updateRect()
    onWidthChanged: updateRect()
    onHeightChanged: updateRect()
    onVisibleChanged: if (visible) Qt.callLater(updateRect)
    Component.onCompleted: Qt.callLater(updateRect)

    // Periodically sync if parent container animates (e.g. drawer slide or card hover scale)
    Connections {
        target: panel.parent
        ignoreUnknownSignals: true
        function onXChanged() { panel.updateRect() }
        function onYChanged() { panel.updateRect() }
        function onWidthChanged() { panel.updateRect() }
        function onHeightChanged() { panel.updateRect() }
    }

    Rectangle {
        id: maskShape
        anchors.fill: parent
        radius: panel.radius
        visible: false
        layer.enabled: true
    }

    Item {
        id: glassBody
        anchors.fill: parent
        layer.enabled: true
        layer.effect: MultiEffect {
            maskEnabled: true
            maskSource: maskShape
            maskThresholdMin: 0.5
            maskSpreadAtMin: 1.0
        }

        ShaderEffectSource {
            anchors.fill: parent
            sourceItem: panel.blurSource
            sourceRect: panel._srcRect
            live: panel.visible
            visible: panel.blurSource !== null && panel.visible
        }

        Rectangle {
            anchors.fill: parent
            color: panel.tintColor
            Behavior on color { ColorAnimation { duration: 160 } }
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: panel.radius
        color: "transparent"
        border.color: panel.borderColor
        border.width: panel.borderWidth
        Behavior on border.color { ColorAnimation { duration: 160 } }
    }
}
