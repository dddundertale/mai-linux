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
    title: "mai-linux"
    color: "#090d16"

    // Built-in tabs: "launch", "versions", "settings"; or "plugin:<id>"
    property string currentTab: "launch"
    property bool drawerOpen: false
    property string themeId: "default"
    property var themes: []
    property var activeTheme: null
    property string customBgPath: ""
    property string customLogoPath: ""
    property string resolvedBgUrl: customBgPath ? backend.fileToUrl(customBgPath) : (activeTheme ? activeTheme.bgUrl : "")
    property string resolvedLogoUrl: customLogoPath ? backend.fileToUrl(customLogoPath) : (activeTheme ? activeTheme.logoUrl : "")
    property color themeAccent: activeTheme ? activeTheme.accent : "#38bdf8"
    property color themeAccentSoft: activeTheme ? activeTheme.accentSoft : "#3838bdf8"
    property color themeAccentBorder: activeTheme ? activeTheme.accentBorder : "#8038bdf8"
    property color themeAccentText: activeTheme ? activeTheme.accentText : "#7dd3fc"
    property bool themeParallax: activeTheme ? !!activeTheme.parallax : false
    property bool themeSnow: activeTheme ? !!activeTheme.snow : false
    property real pointerNormX: 0.0
    property real pointerNormY: 0.0
    property var profiles: []
    property var validProfiles: []
    property string selectedProfileId: ""
    property var detailProfile: null
    property var streamingAssets: []
    property bool segatoolsOpen: false
    property var segatoolsSections: []
    property var segatoolsEdits: ({})
    property string versionStatusMsg: ""
    property var protonVersions: []
    property string currentProton: ""
    property bool gameRunning: false
    property string runningProfile: ""
    property var plugins: []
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

    signal pluginEvent(string name, var payload)

    function rpc(cmd, argsObj, cb) {
        var rid = backend.callRpc(cmd, JSON.stringify(argsObj || {}))
        if (rid > 0 && cb) {
            var map = pendingCallbacks
            map[rid] = cb
            pendingCallbacks = map
        }
    }

    function reloadPlugins() {
        try {
            plugins = JSON.parse(backend.getPluginsJson()) || []
        } catch (e) {
            plugins = []
        }
    }

    function refreshState() {
        rpc("launcher_state", {}, function(ok, data, err) {
            if (!ok || !data) return
            profiles = data.profiles || []
            validProfiles = profiles.filter(function(p) { return !!p.exists })
            if (validProfiles.length > 0) {
                var existsCur = validProfiles.some(function(p) { return p.id === selectedProfileId })
                if (!existsCur) selectedProfileId = validProfiles[0].id
            } else {
                selectedProfileId = ""
            }
            protonVersions = data.proton_versions || []
            currentProton = data.current_proton || ""
            gameRunning = !!data.running
            runningProfile = data.running_profile || ""
        })
    }

    function chooseGameDir() {
        var dir = backend.pickDirectory()
        if (!dir) return
        rpc("launcher_add_dir", { path: dir }, function(ok, data, err) {
            if (ok) {
                refreshState()
            } else {
                logBuffer += "[错误] " + err + "\n"
            }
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

    function appendLog(line) {
        if (!line) return
        var next = logBuffer + line + "\n"
        if (next.length > 18000) {
            next = next.slice(next.length - 14000)
            var nl = next.indexOf("\n")
            if (nl > 0) next = next.slice(nl + 1)
        }
        logBuffer = next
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
                appendLog(p.line || "")
            } else if (name === "launcher_stopped") {
                refreshState()
            } else {
                pluginEvent(name, p)
            }
        }
    }

    function reloadThemes() {
        try {
            themes = JSON.parse(backend.getThemesJson()) || []
        } catch (e) {
            themes = []
        }
        syncActiveTheme()
    }

    function syncActiveTheme() {
        if (themeId === "default") {
            activeTheme = null
            return
        }
        for (var i = 0; i < themes.length; i++) {
            if (themes[i].id === themeId) {
                activeTheme = themes[i]
                return
            }
        }
        activeTheme = null
    }

    property bool settingsLoaded: false

    function loadUiSettings() {
        try {
            var s = JSON.parse(backend.getUiSettingsJson())
            if (s.theme) themeId = s.theme
            if (s.customBgPath) customBgPath = s.customBgPath
            if (s.customLogoPath) customLogoPath = s.customLogoPath
            if (s.optMode === "cab" || s.optMode === "debug") optMode = s.optMode
            if (typeof s.optMonitor === "number" && s.optMonitor >= 1 && s.optMonitor <= 8) optMonitor = s.optMonitor
            if (typeof s.optBorderless === "boolean") optBorderless = s.optBorderless
            if (typeof s.optVirtualAime === "boolean") optVirtualAime = s.optVirtualAime
            if (typeof s.optDummyTouch === "boolean") optDummyTouch = s.optDummyTouch
            if (typeof s.optWayland === "boolean") optWayland = s.optWayland
            if (typeof s.optProtonLog === "boolean") optProtonLog = s.optProtonLog
            if (typeof s.optExtraArgs === "string") optExtraArgs = s.optExtraArgs
            if (typeof s.selectedProfileId === "string" && s.selectedProfileId) selectedProfileId = s.selectedProfileId
        } catch (e) {}
        syncActiveTheme()
        settingsLoaded = true
    }

    function saveUiSettings() {
        if (!settingsLoaded) return
        backend.saveUiSettingsJson(JSON.stringify({
            theme: themeId,
            customBgPath: customBgPath,
            customLogoPath: customLogoPath,
            optMode: optMode,
            optMonitor: optMonitor,
            optBorderless: optBorderless,
            optVirtualAime: optVirtualAime,
            optDummyTouch: optDummyTouch,
            optWayland: optWayland,
            optProtonLog: optProtonLog,
            optExtraArgs: optExtraArgs,
            selectedProfileId: selectedProfileId
        }))
    }

    function setTheme(id) {
        themeId = id
        customBgPath = ""
        customLogoPath = ""
        syncActiveTheme()
        saveUiSettings()
        if (chevronIcon) chevronIcon.requestPaint()
    }

    function openVersionDetail(prof) {
        detailProfile = prof
        segatoolsOpen = false
        streamingAssets = []
        versionStatusMsg = ""
        if (!prof || !prof.exists) return
        rpc("launcher_list_streaming_assets", { profile: prof.id }, function(ok, data, err) {
            if (ok && data) streamingAssets = data
            else versionStatusMsg = "读取 StreamingAssets 失败: " + err
        })
    }

    function openSegatoolsEditor() {
        if (!detailProfile) return
        segatoolsEdits = ({})
        segatoolsSections = []
        versionStatusMsg = ""
        rpc("launcher_read_segatools", { profile: detailProfile.id }, function(ok, data, err) {
            if (ok && data) {
                segatoolsSections = data
                segatoolsOpen = true
            } else {
                versionStatusMsg = "读取 segatools.ini 失败: " + err
            }
        })
    }

    function setSegatoolsVal(section, key, val) {
        var next = Object.assign({}, segatoolsEdits)
        next[section + "|" + key] = String(val)
        segatoolsEdits = next
    }

    function saveSegatoolsEditor() {
        if (!detailProfile) return
        var updates = []
        for (var k in segatoolsEdits) {
            var idx = k.indexOf("|")
            if (idx > 0) {
                updates.push({
                    section: k.slice(0, idx),
                    key: k.slice(idx + 1),
                    value: segatoolsEdits[k]
                })
            }
        }
        if (updates.length === 0) {
            versionStatusMsg = "未做任何修改"
            return
        }
        rpc("launcher_write_segatools", { profile: detailProfile.id, updates: updates }, function(ok, data, err) {
            if (ok) {
                versionStatusMsg = "已保存 " + updates.length + " 项修改到 segatools.ini"
                segatoolsEdits = ({})
                openSegatoolsEditor()
                refreshState()
            } else {
                versionStatusMsg = "保存失败: " + err
            }
        })
    }

    function switchTab(tab) {
        if (currentTab === tab) return
        if (tab !== "launch") drawerOpen = false
        if (tab !== "versions") {
            detailProfile = null
            segatoolsOpen = false
        }
        currentTab = tab
    }

    Component.onCompleted: {
        reloadThemes()
        loadUiSettings()
        reloadPlugins()
        refreshState()
    }

    // Non-blocking pointer tracker for opposite-direction background parallax
    HoverHandler {
        target: root.contentItem
        onPointChanged: {
            if (root.width > 0 && root.height > 0) {
                pointerNormX = (point.position.x / root.width) * 2.0 - 1.0
                pointerNormY = (point.position.y / root.height) * 2.0 - 1.0
            }
        }
    }

    // Dynamic ambient background layer
    Item {
        id: bgLayer
        anchors.fill: parent
        clip: true

        // Default theme background (unchanged)
        Item {
            anchors.fill: parent
            visible: resolvedBgUrl === ""

            Rectangle {
                anchors.fill: parent
                gradient: Gradient {
                    GradientStop { position: 0.0; color: "#0b1120" }
                    GradientStop { position: 0.55; color: "#111c38" }
                    GradientStop { position: 1.0; color: "#1a1033" }
                }
            }

            Rectangle {
                width: 480; height: 480; radius: 240
                color: "#38bdf8"
                opacity: 0.36
                x: 120; y: 50
                SequentialAnimation on x {
                    loops: Animation.Infinite
                    NumberAnimation { to: 280; duration: 7000; easing.type: Easing.InOutSine }
                    NumberAnimation { to: 120; duration: 7000; easing.type: Easing.InOutSine }
                }
            }
            Rectangle {
                width: 540; height: 540; radius: 270
                color: "#a855f7"
                opacity: 0.34
                x: root.width - 540; y: root.height - 480
                SequentialAnimation on y {
                    loops: Animation.Infinite
                    NumberAnimation { to: root.height - 580; duration: 8500; easing.type: Easing.InOutSine }
                    NumberAnimation { to: root.height - 480; duration: 8500; easing.type: Easing.InOutSine }
                }
            }
            Rectangle {
                width: 360; height: 360; radius: 180
                color: "#f472b6"
                opacity: 0.24
                x: root.width * 0.42; y: 120
            }
        }

        // Custom theme background (subtle opposite-direction parallax + dark scrim)
        Item {
            anchors.fill: parent
            visible: resolvedBgUrl !== ""

            Image {
                width: parent.width + 44
                height: parent.height + 44
                x: -22 - (themeParallax ? pointerNormX * 16 : 0)
                y: -22 - (themeParallax ? pointerNormY * 12 : 0)
                source: resolvedBgUrl
                fillMode: Image.PreserveAspectCrop
                smooth: true
                mipmap: true
                Behavior on x { NumberAnimation { duration: 240; easing.type: Easing.OutCubic } }
                Behavior on y { NumberAnimation { duration: 240; easing.type: Easing.OutCubic } }
            }
            Rectangle {
                anchors.fill: parent
                color: "#580c0a09"
            }
        }
    }

    MultiEffect {
        id: blurredBg
        anchors.fill: bgLayer
        source: bgLayer
        blurEnabled: true
        blurMax: 32
        blur: 0.85
        visible: false
    }

    // GPU-native snowfall overlay (outside bgLayer so blurredBg doesn't re-blur every frame)
    Item {
        id: snowLayer
        anchors.fill: parent
        visible: themeSnow
        clip: true

        Repeater {
            model: 30
            delegate: Rectangle {
                property real seed1: ((index * 73 + 19) % 100) / 100.0
                property real seed2: ((index * 41 + 7) % 100) / 100.0
                property real baseX: seed1 * root.width
                property real sway: 12 + seed2 * 22
                property int fallMs: 9000 + Math.round(seed2 * 9000)
                width: 3 + (index % 4)
                height: width
                radius: width / 2
                color: "#fffaf5"
                opacity: 0.24 + seed1 * 0.42
                x: baseX
                y: -10

                SequentialAnimation on y {
                    running: snowLayer.visible && root.visible
                    loops: Animation.Infinite
                    PauseAnimation { duration: (index * 370) % 6000 }
                    NumberAnimation {
                        from: -10
                        to: root.height + 10
                        duration: fallMs
                    }
                }

                SequentialAnimation on x {
                    running: snowLayer.visible && root.visible
                    loops: Animation.Infinite
                    NumberAnimation { to: baseX + sway; duration: 3200 + (index % 5) * 500; easing.type: Easing.InOutSine }
                    NumberAnimation { to: baseX - sway; duration: 3200 + (index % 5) * 500; easing.type: Easing.InOutSine }
                }
            }
        }
    }

    // Left slim sidebar: circular logo, 启动游戏, 版本设置, 应用设置, [loaded plugins...], bottom 退出
    GlassPanel {
        id: sidebar
        anchors { left: parent.left; top: parent.top; bottom: parent.bottom; margins: 14 }
        width: 82
        radius: 20
        blurSource: blurredBg
        tintColor: "#700f172a"
        borderColor: "#38ffffff"

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 10
            spacing: 10

            // Top Circular App Logo
            Item {
                Layout.alignment: Qt.AlignHCenter
                width: 48; height: 48

                Rectangle {
                    anchors.fill: parent
                    radius: 24
                    visible: resolvedLogoUrl === ""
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

                Item {
                    anchors.fill: parent
                    visible: resolvedLogoUrl !== ""

                    Rectangle {
                        id: topLogoMask
                        anchors.fill: parent
                        anchors.margins: 2
                        radius: 22
                        visible: false
                        layer.enabled: true
                    }

                    Image {
                        anchors.fill: parent
                        anchors.margins: 2
                        source: resolvedLogoUrl
                        fillMode: Image.PreserveAspectCrop
                        smooth: true
                        mipmap: true
                        layer.enabled: true
                        layer.effect: MultiEffect {
                            maskEnabled: true
                            maskSource: topLogoMask
                            maskThresholdMin: 0.5
                            maskSpreadAtMin: 1.0
                        }
                    }

                    Rectangle {
                        anchors.fill: parent
                        radius: 24
                        color: "transparent"
                        border.color: themeAccent
                        border.width: 2
                    }
                }
            }

            Repeater {
                model: [
                    { label: "启动游戏", tab: "launch" },
                    { label: "版本设置", tab: "versions" },
                    { label: "应用设置", tab: "settings" }
                ]
                delegate: Rectangle {
                    Layout.fillWidth: true
                    height: 44
                    radius: 12
                    color: currentTab === modelData.tab ? themeAccentSoft : (navMa.containsMouse ? "#1affffff" : "transparent")
                    border.color: currentTab === modelData.tab ? themeAccentBorder : "transparent"
                    border.width: 1
                    scale: navMa.pressed ? 0.95 : 1.0
                    Behavior on color { ColorAnimation { duration: 160 } }
                    Behavior on border.color { ColorAnimation { duration: 160 } }
                    Behavior on scale { NumberAnimation { duration: 110; easing.type: Easing.OutCubic } }

                    Text {
                        anchors.centerIn: parent
                        text: modelData.label
                        color: currentTab === modelData.tab ? themeAccentText : "#cbd5e1"
                        font.pixelSize: 12
                        font.bold: currentTab === modelData.tab
                    }
                    MouseArea {
                        id: navMa
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: switchTab(modelData.tab)
                    }
                }
            }

            // Dynamic Plugin Tabs (e.g. Noron plugin loaded from plugins/)
            Rectangle {
                Layout.fillWidth: true
                height: 1
                color: "#22ffffff"
                visible: plugins.length > 0
            }

            Repeater {
                model: plugins
                delegate: Rectangle {
                    property string pTab: "plugin:" + modelData.id
                    Layout.fillWidth: true
                    height: 44
                    radius: 12
                    color: currentTab === pTab ? "#38a855f7" : (pMa.containsMouse ? "#1affffff" : "transparent")
                    border.color: currentTab === pTab ? "#80c084fc" : "transparent"
                    border.width: 1
                    Behavior on color { ColorAnimation { duration: 150 } }

                    Text {
                        anchors.centerIn: parent
                        text: modelData.name
                        color: currentTab === pTab ? "#e9d5ff" : "#cbd5e1"
                        font.pixelSize: 12
                        font.bold: currentTab === pTab
                        elide: Text.ElideRight
                        width: parent.width - 8
                        horizontalAlignment: Text.AlignHCenter
                    }
                    MouseArea {
                        id: pMa
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: switchTab(pTab)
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

    // Main Content Area
    Item {
        id: mainArea
        anchors {
            left: sidebar.right; right: parent.right
            top: parent.top
            bottom: bottomDrawer.visible ? bottomDrawer.top : parent.bottom
            margins: 18
        }

        // TAB: 启动游戏 (Home)
        Item {
            id: launchPage
            width: parent.width
            height: parent.height
            property bool active: currentTab === "launch"
            visible: opacity > 0.01
            opacity: active ? 1.0 : 0.0
            y: active ? 0 : 14
            Behavior on opacity { NumberAnimation { duration: 210; easing.type: Easing.OutCubic } }
            Behavior on y { NumberAnimation { duration: 240; easing.type: Easing.OutCubic } }

            // Empty State (matches user sketch: centered "+" button + 选择游戏目录)
            Item {
                anchors.fill: parent
                visible: validProfiles.length === 0

                GlassPanel {
                    anchors.centerIn: parent
                    width: 440
                    height: 230
                    radius: 26
                    blurSource: blurredBg
                    tintColor: emptyMa.containsMouse ? "#5e1e293b" : "#4a0f172a"
                    borderColor: emptyMa.containsMouse ? "#8038bdf8" : "#33ffffff"

                    ColumnLayout {
                        anchors.centerIn: parent
                        spacing: 16

                        Rectangle {
                            Layout.alignment: Qt.AlignHCenter
                            width: 64; height: 64; radius: 16
                            color: "#22ffffff"
                            border.color: "#55ffffff"
                            Text {
                                anchors.centerIn: parent
                                text: "+"
                                color: "#f8fafc"
                                font.pixelSize: 34
                            }
                        }
                        Text {
                            Layout.alignment: Qt.AlignHCenter
                            text: "选择游戏目录"
                            color: "#f8fafc"
                            font.pixelSize: 18
                            font.bold: true
                        }
                        Text {
                            Layout.alignment: Qt.AlignHCenter
                            text: "请将sinmai, amdeamon及相关文件放在Package目录下并打开"
                            color: "#94a3b8"
                            font.pixelSize: 12
                        }
                    }

                    MouseArea {
                        id: emptyMa
                        anchors.fill: parent
                        hoverEnabled: true
                        cursorShape: Qt.PointingHandCursor
                        onClicked: chooseGameDir()
                    }
                }
            }

            // Populated State: Open showcase + bottom-docked frosted-glass launch bar
            ColumnLayout {
                anchors.fill: parent
                spacing: 12
                visible: validProfiles.length > 0

                // Keep upper & center viewport completely open so the background shines unobstructed
                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                }

                // Bottom-docked frosted-glass launch bar (version pills on left + primary launch button on right)
                GlassPanel {
                    Layout.fillWidth: true
                    height: 98
                    radius: 22
                    blurSource: blurredBg
                    tintColor: "#660f172a"
                    borderColor: "#38ffffff"

                    RowLayout {
                        anchors.fill: parent
                        anchors.leftMargin: 16
                        anchors.rightMargin: 16
                        spacing: 14

                        Flickable {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            contentWidth: verRow.width
                            contentHeight: height
                            clip: true
                            boundsBehavior: Flickable.StopAtBounds

                            Row {
                                id: verRow
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: 12

                                Repeater {
                                    model: validProfiles
                                    delegate: Rectangle {
                                        property bool isSelected: selectedProfileId === modelData.id
                                        property bool isThisRunning: gameRunning && runningProfile === modelData.id
                                        property string logoUrl: backend.resolveGameLogo(modelData.game_id || modelData.id, modelData.version || "")
                                        width: 224
                                        height: 68
                                        radius: 16
                                        color: isSelected ? themeAccentSoft : (verMa.containsMouse ? "#28ffffff" : "#33090d16")
                                        border.color: isThisRunning ? "#ef4444" : (isSelected ? themeAccent : "#26ffffff")
                                        border.width: isSelected || isThisRunning ? 1.8 : 1
                                        scale: verMa.pressed ? 0.97 : (verMa.containsMouse ? 1.02 : 1.0)
                                        Behavior on color { ColorAnimation { duration: 150 } }
                                        Behavior on border.color { ColorAnimation { duration: 150 } }
                                        Behavior on scale { NumberAnimation { duration: 140; easing.type: Easing.OutCubic } }

                                        RowLayout {
                                            anchors.fill: parent
                                            anchors.leftMargin: 10
                                            anchors.rightMargin: 12
                                            spacing: 10

                                            Item {
                                                width: 82
                                                height: 50
                                                Image {
                                                    anchors.fill: parent
                                                    source: logoUrl
                                                    fillMode: Image.PreserveAspectFit
                                                    smooth: true
                                                    mipmap: true
                                                    visible: logoUrl !== ""
                                                }
                                                Text {
                                                    anchors.centerIn: parent
                                                    visible: logoUrl === ""
                                                    text: modelData.id.toUpperCase()
                                                    color: "#f8fafc"
                                                    font.pixelSize: 16
                                                    font.bold: true
                                                }
                                            }

                                            ColumnLayout {
                                                Layout.fillWidth: true
                                                spacing: 2
                                                Text {
                                                    text: modelData.id.toUpperCase()
                                                    color: isSelected ? "#ffffff" : "#e2e8f0"
                                                    font.pixelSize: 15
                                                    font.bold: true
                                                }
                                                Text {
                                                    text: isThisRunning ? "运行中" : (modelData.display_version || (modelData.version ? ("Ver." + modelData.version) : "已就绪"))
                                                    color: isThisRunning ? "#fca5a5" : (isSelected ? themeAccentText : "#94a3b8")
                                                    font.pixelSize: 12
                                                }
                                            }
                                        }

                                        MouseArea {
                                            id: verMa
                                            anchors.fill: parent
                                            hoverEnabled: true
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: { selectedProfileId = modelData.id; saveUiSettings() }
                                            onDoubleClicked: {
                                                selectedProfileId = modelData.id
                                                saveUiSettings()
                                                launchGame(modelData.id)
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Primary Glowing Launch / Stop Button
                        Item {
                            width: 174
                            height: 60
                            scale: launchBtnMa.pressed ? 0.96 : (launchBtnMa.containsMouse ? 1.03 : 1.0)
                            Behavior on scale { NumberAnimation { duration: 150; easing.type: Easing.OutCubic } }

                            Rectangle {
                                anchors.fill: launchBtnRect
                                anchors.margins: -3
                                radius: launchBtnRect.radius + 3
                                color: "transparent"
                                border.color: gameRunning ? "#ef4444" : themeAccent
                                border.width: 2
                                opacity: launchBtnMa.containsMouse || gameRunning ? 0.75 : 0.30
                                Behavior on opacity { NumberAnimation { duration: 160 } }
                            }

                            Rectangle {
                                id: launchBtnRect
                                anchors.fill: parent
                                radius: 16
                                gradient: Gradient {
                                    orientation: Gradient.Horizontal
                                    GradientStop { position: 0.0; color: gameRunning ? "#ef4444" : themeAccent }
                                    GradientStop { position: 1.0; color: gameRunning ? "#b91c1c" : (themeId === "default" ? "#6366f1" : "#f97316") }
                                }

                                Text {
                                    anchors.centerIn: parent
                                    text: gameRunning ? "强制停止" : "启动游戏"
                                    color: gameRunning ? "#ffffff" : "#0b1120"
                                    font.pixelSize: 16
                                    font.bold: true
                                    font.letterSpacing: 1
                                }
                            }

                            MouseArea {
                                id: launchBtnMa
                                anchors.fill: parent
                                hoverEnabled: true
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    var target = selectedProfileId || (validProfiles.length > 0 ? validProfiles[0].id : "")
                                    if (target) launchGame(target)
                                }
                            }
                        }
                    }
                }
            }
        }

        // TAB: 版本设置
        GlassPanel {
            id: versionsPage
            width: parent.width
            height: parent.height
            radius: 22
            blurSource: blurredBg
            tintColor: "#540f172a"
            borderColor: "#33ffffff"
            property bool active: currentTab === "versions"
            visible: opacity > 0.01
            opacity: active ? 1.0 : 0.0
            y: active ? 0 : 14
            Behavior on opacity { NumberAnimation { duration: 210; easing.type: Easing.OutCubic } }
            Behavior on y { NumberAnimation { duration: 240; easing.type: Easing.OutCubic } }

            // Level 1: Version List
            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 22
                spacing: 14
                visible: detailProfile === null

                RowLayout {
                    Layout.fillWidth: true
                    Text { text: "版本设置"; color: "#f8fafc"; font.pixelSize: 20; font.bold: true }
                    Item { Layout.fillWidth: true }
                    GlassButton { text: "+ 选择游戏目录"; accentColor: themeAccent; onClicked: chooseGameDir() }
                    GlassButton { text: "刷新"; accentColor: themeAccent; onClicked: refreshState() }
                }

                ListView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 10
                    clip: true
                    model: profiles
                    delegate: Rectangle {
                        property string logoUrl: backend.resolveGameLogo(modelData.game_id || modelData.id, modelData.version || "")
                        width: ListView.view.width
                        height: 76
                        radius: 16
                        color: vItemMa.containsMouse ? "#481e293b" : "#33090d16"
                        border.color: vItemMa.containsMouse ? themeAccentBorder : (modelData.exists ? "#33ffffff" : "#44ef4444")
                        Behavior on color { ColorAnimation { duration: 140 } }

                        RowLayout {
                            anchors.fill: parent
                            anchors.margins: 14
                            spacing: 14

                            Item {
                                width: 84; height: 48
                                Image {
                                    anchors.fill: parent
                                    source: logoUrl
                                    fillMode: Image.PreserveAspectFit
                                    smooth: true
                                    mipmap: true
                                    visible: logoUrl !== ""
                                }
                                Text {
                                    anchors.centerIn: parent
                                    visible: logoUrl === ""
                                    text: modelData.id.toUpperCase()
                                    color: "#f8fafc"
                                    font.bold: true
                                }
                            }

                            ColumnLayout {
                                Layout.fillWidth: true
                                spacing: 3
                                RowLayout {
                                    spacing: 8
                                    Text {
                                        text: modelData.id.toUpperCase()
                                        color: modelData.exists ? "#f8fafc" : "#fca5a5"
                                        font.pixelSize: 15
                                        font.bold: true
                                    }
                                    Text {
                                        visible: !!modelData.display_version
                                        text: modelData.display_version || ""
                                        color: themeAccentText
                                        font.pixelSize: 12
                                        font.bold: true
                                    }
                                }
                                Text {
                                    text: modelData.path
                                    color: "#94a3b8"
                                    font.pixelSize: 12
                                    elide: Text.ElideMiddle
                                    Layout.fillWidth: true
                                }
                            }

                            Text {
                                text: modelData.exists ? "详细设置 ›" : "目录无效"
                                color: modelData.exists ? themeAccentText : "#fca5a5"
                                font.pixelSize: 13
                                font.bold: true
                            }
                        }

                        MouseArea {
                            id: vItemMa
                            anchors.fill: parent
                            hoverEnabled: true
                            cursorShape: Qt.PointingHandCursor
                            onClicked: openVersionDetail(modelData)
                        }
                    }
                }
            }

            // Level 2A: Version Detail View (StreamingAssets + Open Folder + Edit segatools)
            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 22
                spacing: 12
                visible: detailProfile !== null && !segatoolsOpen

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 10
                    GlassButton { text: "← 返回"; accentColor: themeAccent; onClicked: { detailProfile = null; versionStatusMsg = "" } }
                    Text {
                        text: detailProfile ? (detailProfile.id.toUpperCase() + (detailProfile.display_version ? ("  ·  " + detailProfile.display_version) : "")) : ""
                        color: "#f8fafc"
                        font.pixelSize: 18
                        font.bold: true
                    }
                    Item { Layout.fillWidth: true }
                    GlassButton {
                        text: "打开游戏文件夹"
                        accentColor: themeAccent
                        onClicked: if (detailProfile) backend.openFolder(detailProfile.path)
                    }
                    GlassButton {
                        text: "编辑 segatools.ini"
                        accentColor: themeAccent
                        onClicked: openSegatoolsEditor()
                    }
                    GlassButton {
                        text: "还原临时配置"
                        accentColor: themeAccent
                        onClicked: if (detailProfile) rpc("launcher_restore", { profile: detailProfile.id }, function(ok, n) {
                            versionStatusMsg = ok ? ("已还原 " + n + " 个临时配置") : "还原失败"
                            refreshState()
                        })
                    }
                }

                RowLayout {
                    Layout.fillWidth: true
                    Text {
                        text: detailProfile ? ("StreamingAssets 内容:  " + detailProfile.path + "/Sinmai_Data/StreamingAssets") : ""
                        color: "#94a3b8"
                        font.pixelSize: 12
                        elide: Text.ElideMiddle
                        Layout.fillWidth: true
                    }
                    Text {
                        visible: versionStatusMsg !== ""
                        text: versionStatusMsg
                        color: themeAccentText
                        font.pixelSize: 12
                    }
                }

                ListView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 8
                    clip: true
                    model: streamingAssets
                    delegate: Rectangle {
                        width: ListView.view.width
                        height: 50
                        radius: 12
                        color: "#33090d16"
                        border.color: "#22ffffff"

                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 14
                            anchors.rightMargin: 12
                            spacing: 10

                            Rectangle {
                                width: 44; height: 22; radius: 8
                                color: modelData.is_dir ? themeAccentSoft : "#22ffffff"
                                Text {
                                    anchors.centerIn: parent
                                    text: modelData.is_dir ? "目录" : "文件"
                                    color: modelData.is_dir ? themeAccentText : "#cbd5e1"
                                    font.pixelSize: 11
                                    font.bold: true
                                }
                            }

                            Text {
                                text: modelData.name
                                color: "#f8fafc"
                                font.pixelSize: 13
                                font.bold: modelData.is_dir
                            }

                            Rectangle {
                                visible: !!modelData.version
                                height: 22
                                width: verTagTxt.implicitWidth + 14
                                radius: 8
                                color: "#3322c55e"
                                Text {
                                    id: verTagTxt
                                    anchors.centerIn: parent
                                    text: "Data " + modelData.version
                                    color: "#4ade80"
                                    font.pixelSize: 11
                                    font.bold: true
                                }
                            }

                            Item { Layout.fillWidth: true }

                            Text {
                                visible: modelData.is_dir
                                text: modelData.item_count + " 项"
                                color: "#94a3b8"
                                font.pixelSize: 12
                            }

                            GlassButton {
                                text: "打开"
                                implicitWidth: 64
                                implicitHeight: 28
                                accentColor: themeAccent
                                onClicked: backend.openFolder(modelData.path)
                            }
                        }
                    }
                }
            }

            // Level 2B: Graphical segatools.ini Editor
            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 22
                spacing: 12
                visible: detailProfile !== null && segatoolsOpen

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 10
                    GlassButton { text: "← 返回详情"; accentColor: themeAccent; onClicked: { segatoolsOpen = false; versionStatusMsg = "" } }
                    Text {
                        text: detailProfile ? (detailProfile.id.toUpperCase() + "  ·  segatools.ini") : "segatools.ini"
                        color: "#f8fafc"
                        font.pixelSize: 18
                        font.bold: true
                    }
                    Item { Layout.fillWidth: true }
                    Text {
                        visible: versionStatusMsg !== ""
                        text: versionStatusMsg
                        color: themeAccentText
                        font.pixelSize: 12
                    }
                    GlassButton {
                        text: "保存修改"
                        accentColor: themeAccent
                        onClicked: saveSegatoolsEditor()
                    }
                }

                ScrollView {
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    clip: true
                    ScrollBar.horizontal.policy: ScrollBar.AlwaysOff

                    ColumnLayout {
                        width: versionsPage.width - 56
                        spacing: 12

                        Repeater {
                            model: segatoolsSections
                            delegate: Rectangle {
                                property string secName: modelData.section
                                Layout.fillWidth: true
                                implicitHeight: secCol.implicitHeight + 24
                                radius: 14
                                color: "#33090d16"
                                border.color: "#26ffffff"

                                ColumnLayout {
                                    id: secCol
                                    anchors { left: parent.left; right: parent.right; top: parent.top; margins: 12 }
                                    spacing: 8

                                    Text {
                                        text: "[" + secName + "]"
                                        color: themeAccentText
                                        font.pixelSize: 14
                                        font.bold: true
                                    }

                                    Repeater {
                                        model: modelData.entries
                                        delegate: RowLayout {
                                            Layout.fillWidth: true
                                            spacing: 12
                                            property bool isBoolLike: (modelData.key.toLowerCase() === "enable" || modelData.key.toLowerCase().indexOf("enable") === 0) && (modelData.value === "0" || modelData.value === "1")

                                            ColumnLayout {
                                                Layout.preferredWidth: 230
                                                spacing: 2
                                                Text {
                                                    text: modelData.key
                                                    color: "#f8fafc"
                                                    font.pixelSize: 13
                                                    font.bold: true
                                                }
                                                Text {
                                                    visible: !!modelData.comment
                                                    text: modelData.comment
                                                    color: "#94a3b8"
                                                    font.pixelSize: 11
                                                    wrapMode: Text.Wrap
                                                    Layout.fillWidth: true
                                                }
                                            }

                                            GlassCheckBox {
                                                visible: isBoolLike
                                                accentColor: themeAccent
                                                text: checked ? "开启 (1)" : "关闭 (0)"
                                                checked: modelData.value === "1"
                                                onToggled: setSegatoolsVal(secName, modelData.key, checked ? "1" : "0")
                                            }

                                            TextField {
                                                visible: !isBoolLike
                                                Layout.fillWidth: true
                                                implicitHeight: 34
                                                text: modelData.value
                                                color: "#f8fafc"
                                                font.pixelSize: 13
                                                background: Rectangle {
                                                    radius: 10
                                                    color: "#440f172a"
                                                    border.color: parent.activeFocus ? themeAccent : "#33ffffff"
                                                }
                                                onTextEdited: setSegatoolsVal(secName, modelData.key, text)
                                            }

                                            Item { Layout.fillWidth: true; visible: isBoolLike }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // TAB: 应用设置 (主题外观 + 插件管理 + 运行日志)
        GlassPanel {
            id: settingsPage
            width: parent.width
            height: parent.height
            radius: 22
            blurSource: blurredBg
            tintColor: "#540f172a"
            borderColor: "#33ffffff"
            property bool active: currentTab === "settings"
            visible: opacity > 0.01
            opacity: active ? 1.0 : 0.0
            y: active ? 0 : 14
            Behavior on opacity { NumberAnimation { duration: 210; easing.type: Easing.OutCubic } }
            Behavior on y { NumberAnimation { duration: 240; easing.type: Easing.OutCubic } }

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 20
                spacing: 12

                RowLayout {
                    Layout.fillWidth: true
                    Text { text: "应用设置与插件"; color: "#f8fafc"; font.pixelSize: 20; font.bold: true }
                    Item { Layout.fillWidth: true }
                    GlassButton { text: "重新扫描插件"; accentColor: themeAccent; onClicked: reloadPlugins() }
                    GlassButton { text: "清空日志"; accentColor: themeAccent; onClicked: logBuffer = "" }
                }

                // Theme Switcher
                Rectangle {
                    Layout.fillWidth: true
                    height: 62
                    radius: 14
                    color: "#33090d16"
                    border.color: "#26ffffff"

                    RowLayout {
                        anchors.fill: parent
                        anchors.margins: 12
                        spacing: 10
                        Text { text: "主题:"; color: "#cbd5e1"; font.pixelSize: 13; font.bold: true }

                        GlassButton {
                            text: "默认主题"
                            accentColor: "#38bdf8"
                            opacity: themeId === "default" ? 1.0 : 0.65
                            onClicked: setTheme("default")
                        }
                        Repeater {
                            model: themes
                            delegate: GlassButton {
                                text: modelData.name
                                accentColor: modelData.accent || "#fdba74"
                                opacity: themeId === modelData.id ? 1.0 : 0.65
                                onClicked: setTheme(modelData.id)
                            }
                        }

                        Item { Layout.fillWidth: true }

                        GlassButton {
                            text: "刷新主题"
                            accentColor: themeAccent
                            onClicked: reloadThemes()
                        }
                        GlassButton {
                            text: "更换背景图"
                            accentColor: themeAccent
                            visible: themeId !== "default"
                            onClicked: {
                                var p = backend.pickImageFile("选择主题背景图")
                                if (p) { customBgPath = p; saveUiSettings() }
                            }
                        }
                        GlassButton {
                            text: "更换左上角 Logo"
                            accentColor: themeAccent
                            visible: themeId !== "default"
                            onClicked: {
                                var p = backend.pickImageFile("选择左上角 Logo")
                                if (p) { customLogoPath = p; saveUiSettings() }
                            }
                        }
                    }
                }

                Text {
                    text: plugins.length > 0
                        ? ("已加载插件 (" + plugins.length + "): " + plugins.map(function(p) { return p.name + " v" + p.version }).join("、"))
                        : "当前未安装插件（可将 Noron 等插件放入 plugins/ 目录，该目录已在 .gitignore 中忽略）"
                    color: "#94a3b8"
                    font.pixelSize: 13
                    wrapMode: Text.Wrap
                    Layout.fillWidth: true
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

        // Dynamic Plugin Page Loader
        Loader {
            id: pluginLoader
            width: parent.width
            height: parent.height
            property bool active: currentTab.indexOf("plugin:") === 0
            visible: opacity > 0.01
            opacity: active ? 1.0 : 0.0
            y: active ? 0 : 14
            Behavior on opacity { NumberAnimation { duration: 210; easing.type: Easing.OutCubic } }
            Behavior on y { NumberAnimation { duration: 240; easing.type: Easing.OutCubic } }
            source: {
                if (currentTab.indexOf("plugin:") !== 0) return ""
                var targetId = currentTab.slice(7)
                for (var i = 0; i < plugins.length; i++) {
                    if (plugins[i].id === targetId) return plugins[i].qmlUrl
                }
                return ""
            }
            onLoaded: {
                if (item && item.hasOwnProperty("hostWindow")) {
                    item.hostWindow = root
                }
                if (item && item.hasOwnProperty("blurSource")) {
                    item.blurSource = blurredBg
                }
            }
        }
    }

    // Bottom Collapsible Advanced Launch Settings Drawer (launch page only, collapsed by default)
    GlassPanel {
        id: bottomDrawer
        visible: currentTab === "launch"
        anchors { left: sidebar.right; right: parent.right; bottom: parent.bottom; leftMargin: 18; rightMargin: 18; bottomMargin: 12 }
        height: drawerOpen ? 196 : 40
        radius: 18
        blurSource: blurredBg
        tintColor: "#700f172a"
        borderColor: "#38ffffff"
        clip: true
        Behavior on height { NumberAnimation { duration: 260; easing.type: Easing.OutCubic } }

        ColumnLayout {
            anchors.fill: parent
            anchors.margins: 8
            spacing: 10

            Item {
                Layout.fillWidth: true
                height: 24
                RowLayout {
                    anchors.centerIn: parent
                    spacing: 6
                    Canvas {
                        id: chevronIcon
                        width: 14
                        height: 12
                        Layout.alignment: Qt.AlignVCenter
                        rotation: drawerOpen ? 180 : 0
                        Behavior on rotation { NumberAnimation { duration: 220; easing.type: Easing.OutCubic } }
                        onPaint: {
                            var ctx = getContext("2d")
                            ctx.reset()
                            ctx.strokeStyle = themeAccentText.toString()
                            ctx.lineWidth = 2.0
                            ctx.lineCap = "round"
                            ctx.lineJoin = "round"
                            ctx.beginPath()
                            ctx.moveTo(2.5, 8.2)
                            ctx.lineTo(7.0, 3.8)
                            ctx.lineTo(11.5, 8.2)
                            ctx.stroke()
                        }
                    }
                    Text {
                        Layout.alignment: Qt.AlignVCenter
                        text: "高级启动设置"
                        color: "#cbd5e1"
                        font.pixelSize: 12
                        verticalAlignment: Text.AlignVCenter
                    }
                }
                MouseArea {
                    anchors.fill: parent
                    cursorShape: Qt.PointingHandCursor
                    onClicked: drawerOpen = !drawerOpen
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                Layout.leftMargin: 16
                Layout.rightMargin: 16
                Layout.topMargin: 4
                spacing: 14
                visible: drawerOpen

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 20

                    RowLayout {
                        spacing: 8
                        Text { text: "模式:"; color: "#94a3b8"; font.pixelSize: 13 }
                        GlassComboBox {
                            implicitWidth: 112
                            model: ["cab", "debug"]
                            currentIndex: optMode === "debug" ? 1 : 0
                            onActivated: { optMode = currentText; saveUiSettings() }
                        }
                    }
                    RowLayout {
                        spacing: 8
                        Text { text: "显示器:"; color: "#94a3b8"; font.pixelSize: 13 }
                        GlassSpinBox {
                            implicitWidth: 108
                            from: 1; to: 8; value: optMonitor
                            onValueModified: { optMonitor = value; saveUiSettings() }
                        }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 8
                        Text { text: "Proton:"; color: "#94a3b8"; font.pixelSize: 13 }
                        GlassComboBox {
                            Layout.fillWidth: true
                            model: protonVersions
                            textRole: "name"
                            currentIndex: {
                                for (var i = 0; i < protonVersions.length; i++) {
                                    if (protonVersions[i].selected) return i
                                }
                                return 0
                            }
                            onActivated: function(idx) {
                                if (protonVersions[idx]) {
                                    rpc("launcher_set_proton", { path: protonVersions[idx].path }, function() { refreshState() })
                                }
                            }
                        }
                    }
                }

                GridLayout {
                    Layout.fillWidth: true
                    columns: 4
                    uniformCellWidths: true
                    columnSpacing: 16
                    GlassCheckBox { text: "无边框"; accentColor: themeAccent; checked: optBorderless; onToggled: { optBorderless = checked; saveUiSettings() } }
                    GlassCheckBox { text: "虚拟读卡器"; accentColor: themeAccent; checked: optVirtualAime; onToggled: { optVirtualAime = checked; saveUiSettings() } }
                    GlassCheckBox { text: "虚拟触摸"; accentColor: themeAccent; checked: optDummyTouch; onToggled: { optDummyTouch = checked; saveUiSettings() } }
                    GlassCheckBox { text: "Wayland"; accentColor: themeAccent; checked: optWayland; onToggled: { optWayland = checked; saveUiSettings() } }
                }
            }
        }
    }
}
