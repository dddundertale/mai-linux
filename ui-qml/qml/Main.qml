import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Effects

ApplicationWindow {
    id: root
    width: 1120
    height: 700
    minimumWidth: 920
    minimumHeight: 600
    visible: true
    title: "mai-linux 启动器"
    color: "#090d16"

    property int currentTab: 0 // 0: Home, 1: Noron, 2: Hardware & Logs
    property bool drawerOpen: false
    property var profiles: []
    property var protonVersions: []
    property string currentProton: ""
    property bool gameRunning: false
    property string runningProfile: ""
    property bool noronConnected: false
    property var pressedKeys: []
    property var touchingZones: []
    property string touchSerialText: "触摸串口: 未连接"
    property string logBuffer: ""
    property var pendingCallbacks: ({})

    // Launch options (advanced drawer)
    property string optMode: "cab"
    property int optMonitor: 2
    property bool optBorderless: false
    property bool optVirtualAime: false
    property bool optDummyTouch: false
    property bool optWayland: false
    property bool optProtonLog: false
    property string optExtraArgs: ""

    function rpc(cmd, argsObj, cb) {
        var rid = backend.callRpc(cmd, JSON.stringify(argsObj || {}))
        if (rid > 0 && cb) {
            var map = pendingCallbacks
            map[rid] = cb
            pendingCallbacks = map
        }
    }

    function refreshState() {
        rpc("launcher_state", {}, function(ok, data, err) {
            if (!ok || !data) return
            profiles = data.profiles || []
            protonVersions = data.proton_versions || []
            currentProton = data.current_proton || ""
            gameRunning = !!data.running
            runningProfile = data.running_profile || ""
        })
    }

    function launchGame(profileId) {
        if (gameRunning) {
            rpc("launcher_kill", {}, function() { refreshState() })
            return
        }
        rpc("launcher_launch", {
            profile: profileId,
            mode: optMode,
            borderless: optBorderless,
            virtual_aime: optVirtualAime,
            dummy_touch: optDummyTouch,
            wayland: optWayland,
            proton_log: optProtonLog,
            no_aquamai_patch: false,
            monitor: optMonitor,
            extra_args: optExtraArgs
        }, function(ok, data, err) {
            if (!ok) logBuffer += "[错误] " + err + "\n"
            refreshState()
        })
    }

    Connections {
        target: backend
        function onRpcResponse(rid, ok, dataJson, err) {
            var cb = pendingCallbacks[rid]
            if (cb) {
                var map = pendingCallbacks
                delete map[rid]
                pendingCallbacks = map
                var parsed = null
                try { parsed = JSON.parse(dataJson) } catch (e) {}
                cb(ok, parsed, err)
            }
        }
        function onEventReceived(name, payloadJson) {
            var p = {}
            try { p = JSON.parse(payloadJson) } catch (e) {}
            if (name === "launcher_log") {
                logBuffer += (p.line || "") + "\n"
            } else if (name === "launcher_stopped") {
                refreshState()
            } else if (name === "noron_keys") {
                pressedKeys = p.keys || []
            } else if (name === "noron_touch") {
                touchingZones = p.zones || []
            } else if (name === "noron_touch_status") {
                touchSerialText = p.connected
                    ? ("触摸串口: 已连接 (" + (p.port || "") + ")")
                    : ("触摸串口: 未连接" + (p.error ? " (" + p.error + ")" : ""))
            } else if (name === "noron_error") {
                noronConnected = false
                logBuffer += "[Noron 断开] " + (p.message || "") + "\n"
            }
        }
    }

    Component.onCompleted: refreshState()

    // Dynamic ambient background layer (source for real-time frosted glass)
    Item {
        id: bgLayer
        anchors.fill: parent

        Rectangle {
            anchors.fill: parent
            gradient: Gradient {
                GradientStop { position: 0.0; color: "#0b1120" }
                GradientStop { position: 0.55; color: "#111c38" }
                GradientStop { position: 1.0; color: "#1a1033" }
            }
        }

        // Animated glowing orbs behind frosted glass
        Rectangle {
            id: orb1
            width: 460; height: 460; radius: 230
            color: "#38bdf8"
            opacity: 0.22
            x: 140; y: 60
            SequentialAnimation on x {
                loops: Animation.Infinite
                NumberAnimation { to: 260; duration: 7000; easing.type: Easing.InOutSine }
                NumberAnimation { to: 140; duration: 7000; easing.type: Easing.InOutSine }
            }
        }
        Rectangle {
            id: orb2
            width: 520; height: 520; radius: 260
            color: "#a855f7"
            opacity: 0.20
            x: root.width - 540; y: root.height - 460
            SequentialAnimation on y {
                loops: Animation.Infinite
                NumberAnimation { to: root.height - 560; duration: 8500; easing.type: Easing.InOutSine }
                NumberAnimation { to: root.height - 460; duration: 8500; easing.type: Easing.InOutSine }
            }
        }
    }

    // Real-time GPU blur over bgLayer
    MultiEffect {
        id: blurredBg
        anchors.fill: bgLayer
        source: bgLayer
        blurEnabled: true
        blurMax: 64
        blur: 0.85
        visible: false
    }

    // Left slim sidebar
    Rectangle {
        id: sidebar
        anchors { left: parent.left; top: parent.top; bottom: parent.bottom; margins: 14 }
        width: 72
        radius: 20
        color: "#80111827"
        border.color: "#33ffffff"
        border.width: 1

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 10
            spacing: 12

            // Circular App Emblem
            Rectangle {
                Layout.alignment: Qt.AlignHCenter
                width: 46; height: 46; radius: 23
                gradient: Gradient {
                    GradientStop { position: 0.0; color: "#38bdf8" }
                    GradientStop { position: 1.0; color: "#818cf8" }
                }
                Text {
                    anchors.centerIn: parent
                    text: "M"
                    color: "#090d16"
                    font.pixelSize: 20
                    font.bold: true
                }
            }

            Repeater {
                model: [
                    { label: "主页", idx: 0 },
                    { label: "Noron", idx: 1 },
                    { label: "日志", idx: 2 }
                ]
                delegate: Rectangle {
                    Layout.fillWidth: true
                    height: 46
                    radius: 12
                    color: currentTab === modelData.idx ? "#3838bdf8" : (navMa.containsMouse ? "#1affffff" : "transparent")
                    border.color: currentTab === modelData.idx ? "#8038bdf8" : "transparent"
                    border.width: 1
                    Behavior on color { ColorAnimation { duration: 150 } }

                    Text {
                        anchors.centerIn: parent
                        text: modelData.label
                        color: currentTab === modelData.idx ? "#7dd3fc" : "#cbd5e1"
                        font.pixelSize: 12
                        font.bold: currentTab === modelData.idx
                    }
                    MouseArea {
                        id: navMa
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: currentTab = modelData.idx
                    }
                }
            }

            Item { Layout.fillHeight: true }

            Rectangle {
                Layout.fillWidth: true
                height: 40; radius: 12
                color: quitMa.containsMouse ? "#33ef4444" : "#1affffff"
                Text {
                    anchors.centerIn: parent
                    text: "退出"
                    color: "#fca5a5"
                    font.pixelSize: 12
                }
                MouseArea {
                    id: quitMa
                    anchors.fill: parent
                    hoverEnabled: true
                    cursorShape: Qt.PointingHandCursor
                    onClicked: Qt.quit()
                }
            }
        }
    }

    // Main content area
    Item {
        id: mainArea
        anchors {
            left: sidebar.right; right: parent.right
            top: parent.top; bottom: bottomDrawer.top
            margins: 18
        }

        // TAB 0: Home - Two big frosted glass game cards (SDEZ / SDGB)
        RowLayout {
            anchors.fill: parent
            spacing: 22
            visible: currentTab === 0

            Repeater {
                model: [
                    { id: "sdez", title: "SDEZ", subtitle: "maimai DX 国际/日版", accent: "#38bdf8" },
                    { id: "sdgb", title: "SDGB", subtitle: "舞萌 DX 国服", accent: "#f472b6" }
                ]
                delegate: Item {
                    id: cardWrap
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    property bool hovered: cardMa.containsMouse
                    property bool isThisRunning: gameRunning && runningProfile === modelData.id

                    scale: hovered ? 1.018 : 1.0
                    Behavior on scale { NumberAnimation { duration: 220; easing.type: Easing.OutCubic } }

                    // Outer glow behind card
                    Rectangle {
                        anchors.fill: glassCard
                        anchors.margins: -3
                        radius: glassCard.radius + 3
                        color: "transparent"
                        border.color: isThisRunning ? "#ef4444" : modelData.accent
                        border.width: hovered || isThisRunning ? 2 : 0
                        opacity: hovered || isThisRunning ? 0.65 : 0.0
                        Behavior on opacity { NumberAnimation { duration: 200 } }
                    }

                    Rectangle {
                        id: glassCard
                        anchors.fill: parent
                        radius: 26
                        color: hovered ? "#551e293b" : "#400f172a"
                        border.color: hovered ? "#66ffffff" : "#26ffffff"
                        border.width: 1
                        Behavior on color { ColorAnimation { duration: 180 } }

                        ColumnLayout {
                            anchors.centerIn: parent
                            spacing: 24
                            width: parent.width * 0.78

                            // Circular Game Logo with glow
                            Rectangle {
                                Layout.alignment: Qt.AlignHCenter
                                width: 144; height: 144; radius: 72
                                color: "#22ffffff"
                                border.color: modelData.accent
                                border.width: 2.5

                                Rectangle {
                                    anchors.centerIn: parent
                                    width: 124; height: 124; radius: 62
                                    gradient: Gradient {
                                        GradientStop { position: 0.0; color: modelData.accent }
                                        GradientStop { position: 1.0; color: "#1e293b" }
                                    }
                                    Text {
                                        anchors.centerIn: parent
                                        text: modelData.title
                                        color: "#ffffff"
                                        font.pixelSize: 28
                                        font.bold: true
                                        font.letterSpacing: 2
                                    }
                                }
                            }

                            // Card text box
                            Rectangle {
                                Layout.fillWidth: true
                                height: 92
                                radius: 16
                                color: "#33090d16"
                                border.color: "#22ffffff"

                                ColumnLayout {
                                    anchors.centerIn: parent
                                    spacing: 6
                                    Text {
                                        Layout.alignment: Qt.AlignHCenter
                                        text: modelData.subtitle
                                        color: "#f8fafc"
                                        font.pixelSize: 18
                                        font.bold: true
                                    }
                                    Text {
                                        Layout.alignment: Qt.AlignHCenter
                                        text: isThisRunning ? "运行中 — 点击强制停止" : ("点击启动 (" + optMode.toUpperCase() + " / 显示器 " + optMonitor + ")")
                                        color: isThisRunning ? "#fca5a5" : "#94a3b8"
                                        font.pixelSize: 13
                                    }
                                }
                            }
                        }

                        MouseArea {
                            id: cardMa
                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: launchGame(modelData.id)
                        }
                    }
                }
            }
        }

        // TAB 1: Noron quick status & outer button monitor
        Rectangle {
            anchors.fill: parent
            radius: 22
            color: "#480f172a"
            border.color: "#26ffffff"
            visible: currentTab === 1

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 22
                spacing: 16

                RowLayout {
                    Layout.fillWidth: true
                    Text {
                        text: "ADX3 / Noron 调试面板"
                        color: "#f8fafc"
                        font.pixelSize: 20
                        font.bold: true
                    }
                    Item { Layout.fillWidth: true }
                    Button {
                        text: noronConnected ? "断开设备" : "连接 ADX3"
                        onClicked: {
                            if (noronConnected) {
                                rpc("noron_disconnect", {}, function() { noronConnected = false })
                            } else {
                                rpc("noron_connect", {}, function(ok, data, err) {
                                    if (ok) noronConnected = true
                                    else logBuffer += "[Noron 连接失败] " + err + "\n"
                                })
                            }
                        }
                    }
                }

                Text {
                    text: touchSerialText
                    color: "#cbd5e1"
                    font.pixelSize: 13
                }

                Text {
                    text: "外键实时状态 (1 ~ 8):"
                    color: "#94a3b8"
                    font.pixelSize: 13
                }

                Row {
                    spacing: 10
                    Repeater {
                        model: ["BTN1","BTN2","BTN3","BTN4","BTN5","BTN6","BTN7","BTN8"]
                        delegate: Rectangle {
                            property bool active: pressedKeys.indexOf(modelData) !== -1
                            width: 54; height: 40; radius: 10
                            color: active ? "#ffbb5b" : "#331e293b"
                            border.color: active ? "#f59e0b" : "#33ffffff"
                            Behavior on color { ColorAnimation { duration: 70 } }
                            Text {
                                anchors.centerIn: parent
                                text: modelData.replace("BTN", "")
                                color: active ? "#090d16" : "#e2e8f0"
                                font.bold: true
                            }
                        }
                    }
                }

                Text {
                    text: "触摸区域: " + (touchingZones.length ? touchingZones.join(", ").toUpperCase() : "(无)")
                    color: "#7dd3fc"
                    font.pixelSize: 14
                }

                Item { Layout.fillHeight: true }
            }
        }

        // TAB 2: Logs
        Rectangle {
            anchors.fill: parent
            radius: 22
            color: "#480f172a"
            border.color: "#26ffffff"
            visible: currentTab === 2

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 18
                spacing: 10

                RowLayout {
                    Layout.fillWidth: true
                    Text { text: "运行日志"; color: "#f8fafc"; font.pixelSize: 18; font.bold: true }
                    Item { Layout.fillWidth: true }
                    Button { text: "清空日志"; onClicked: logBuffer = "" }
                }

                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    TextArea {
                        readOnly: true
                        text: logBuffer
                        color: "#cbd5e1"
                        font.family: "monospace"
                        font.pixelSize: 12
                        background: Rectangle { color: "#66090d16"; radius: 12 }
                    }
                }
            }
        }
    }

    // Bottom collapsible Advanced Settings drawer (collapsed by default)
    Rectangle {
        id: bottomDrawer
        anchors { left: sidebar.right; right: parent.right; bottom: parent.bottom; leftMargin: 18; rightMargin: 18; bottomMargin: 12 }
        height: drawerOpen ? 200 : 40
        radius: 18
        color: "#66111827"
        border.color: "#33ffffff"
        clip: true
        Behavior on height { NumberAnimation { duration: 260; easing.type: Easing.OutCubic } }

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 8
            spacing: 10

            // Handle bar with centered ^ toggle
            Item {
                Layout.fillWidth: true
                height: 24

                Row {
                    anchors.centerIn: parent
                    spacing: 8
                    Text {
                        text: drawerOpen ? "∨" : "∧"
                        color: "#7dd3fc"
                        font.pixelSize: 16
                        font.bold: true
                    }
                    Text {
                        text: "高级启动设置"
                        color: "#cbd5e1"
                        font.pixelSize: 12
                    }
                }

                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: drawerOpen = !drawerOpen
                }
            }

            // Drawer content
            GridLayout {
                Layout.fillWidth: true
                Layout.leftMargin: 12
                Layout.rightMargin: 12
                columns: 4
                columnSpacing: 16
                rowSpacing: 10
                visible: drawerOpen

                RowLayout {
                    Text { text: "模式:"; color: "#94a3b8" }
                    ComboBox {
                        model: ["cab", "debug"]
                        onCurrentTextChanged: optMode = currentText
                    }
                }
                RowLayout {
                    Text { text: "显示器:"; color: "#94a3b8" }
                    SpinBox {
                        from: 1; to: 8; value: optMonitor
                        onValueChanged: optMonitor = value
                    }
                }
                RowLayout {
                    Layout.columnSpan: 2
                    Layout.fillWidth: true
                    Text { text: "Proton:"; color: "#94a3b8" }
                    ComboBox {
                        Layout.fillWidth: true
                        model: protonVersions
                        textRole: "name"
                        onActivated: function(idx) {
                            if (protonVersions[idx]) {
                                rpc("launcher_set_proton", { path: protonVersions[idx].path }, function() { refreshState() })
                            }
                        }
                    }
                }

                CheckBox { text: "无边框"; checked: optBorderless; onToggled: optBorderless = checked }
                CheckBox { text: "虚拟读卡器"; checked: optVirtualAime; onToggled: optVirtualAime = checked }
                CheckBox { text: "虚拟触摸"; checked: optDummyTouch; onToggled: optDummyTouch = checked }
                CheckBox { text: "Wayland"; checked: optWayland; onToggled: optWayland = checked }
            }
        }
    }
}
