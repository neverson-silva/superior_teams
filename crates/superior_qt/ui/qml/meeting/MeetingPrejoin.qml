import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtMultimedia
import QtCore
import "../"

Window {
    id: root
    width: 1120
    height: 728
    minimumWidth: 820
    minimumHeight: 620
    title: (root.catalog["meeting.prejoinWindowTitle"] || "Ingresso na reunião · {title}").replace("{title}", root.meetingTitle)
    color: designTheme.surface1
    modality: Qt.ApplicationModal

    property bool dark: true
    property string themeVariant: "dark"
    required property var catalog
    property string meetingTitle: "Reunião instantânea"
    property string joinUrl: ""
    property var meetingData: ({})
    property bool preparingMeeting: false
    property string joinIssue: ""
    property bool cameraOn: false
    property bool mediaPreferencesReady: false
    property string cameraState: "off"
    property string cameraIssue: ""
    property bool microphoneOn: false
    property string audioMode: "computer"
    property string backgroundChoice: "none"
    property bool audioTestActive: false
    property string cameraDeviceLabel: ""
    property var selectedCameraDevice: null
    property var selectedMicrophoneDevice: null
    property var selectedSpeakerDevice: null
    property bool effectsOpen: false

    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    palette.window: designTheme.surface1
    palette.windowText: designTheme.appText
    palette.base: designTheme.surface1
    palette.alternateBase: designTheme.surface2
    palette.text: designTheme.appText
    palette.button: designTheme.surface2
    palette.buttonText: designTheme.appText
    palette.highlight: designTheme.brand
    palette.highlightedText: designTheme.textOnAccent

    readonly property color ink: designTheme.appText
    readonly property color muted: designTheme.muted
    readonly property color line: designTheme.line
    readonly property color brand: designTheme.brand
    readonly property color brandLight: designTheme.brandBright

    signal joinRequested(bool cameraEnabled, bool microphoneEnabled, string selectedAudioMode)
    signal cancelled()

    Settings {
        id: mediaPreferences
        category: "MeetingMedia"
        property bool cameraEnabled: false
        property bool microphoneEnabled: false
    }

    function tr(key, fallback) { return catalog && catalog[key] ? catalog[key] : fallback }
    function toggleCamera() {
        cameraOn = !cameraOn
        cameraIssue = ""
        cameraState = cameraOn ? "requesting" : "off"
    }
    function setAudioMode(mode) { audioMode = mode }

    MediaDevices {
        id: mediaDevices
        onVideoInputsChanged: {
            if (!root.selectedCameraDevice || !mediaDevices.videoInputs.some((device) => device.id === root.selectedCameraDevice.id))
                root.selectedCameraDevice = mediaDevices.defaultVideoInput
        }
    }
    Camera {
        id: localCamera
        cameraDevice: root.selectedCameraDevice || mediaDevices.defaultVideoInput
        active: root.cameraOn && root.visible
        onActiveChanged: {
            if (active) root.cameraState = "requesting"
            else if (!root.cameraOn) root.cameraState = "off"
        }
        onErrorOccurred: function(error, errorString) {
            if (error !== Camera.NoError) {
                root.cameraState = "error"
                root.cameraIssue = errorString
            }
        }
    }
    AudioInput {
        id: localMicrophone
        device: root.selectedMicrophoneDevice || mediaDevices.defaultAudioInput
        muted: (!root.microphoneOn && !root.audioTestActive) || root.audioMode !== "computer"
    }
    AudioOutput {
        id: localSpeaker
        device: root.selectedSpeakerDevice || mediaDevices.defaultAudioOutput
    }
    CaptureSession {
        camera: localCamera
        audioInput: localMicrophone
        audioOutput: localSpeaker
        videoOutput: cameraPreviewOutput
    }

    opacity: visible ? 1 : 0

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Item { Layout.fillWidth: true; Layout.preferredHeight: Math.max(48, root.height * 0.12) }
        Image {
            Layout.alignment: Qt.AlignHCenter
            Layout.preferredWidth: 48
            Layout.preferredHeight: 48
            source: "../assets/microsoft-teams-startup.png"
            sourceSize.width: 96
            sourceSize.height: 96
            fillMode: Image.PreserveAspectFit
        }
        Item { Layout.fillWidth: true; Layout.preferredHeight: root.height * 0.037 }
        ColumnLayout {
            Layout.alignment: Qt.AlignHCenter
            spacing: 10
            Text {
                Layout.alignment: Qt.AlignHCenter
                text: root.tr("meeting.prejoinHeading", "Prévia da reunião")
                color: root.ink
                font.pixelSize: 20
                font.weight: Font.Medium
            }
            TextField {
                Layout.alignment: Qt.AlignHCenter
                Layout.preferredWidth: Math.min(root.width * 0.46, 360)
                Layout.preferredHeight: 40
                text: root.meetingTitle
                readOnly: true
                leftPadding: 16
                color: root.ink
                font.pixelSize: 16
                background: Rectangle {
                    color: designTheme.surface2
                    radius: 6
                    border.color: designTheme.cameraPreviewBorder
                    Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom; height: 2; color: "transparent" }
                }
            }
        }
        Item { Layout.fillWidth: true; Layout.preferredHeight: root.height * 0.021 }

        RowLayout {
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignTop
            Layout.leftMargin: root.width * 0.065
            Layout.rightMargin: root.width * 0.065
            spacing: 16

            ColumnLayout {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignTop
                Layout.preferredWidth: 1.06
                Layout.maximumHeight: cameraCard.implicitHeight
                spacing: 0

                Rectangle {
                    id: cameraCard
                    Layout.fillWidth: true
                    Layout.preferredHeight: (width - 2) * 0.5625 + 52
                    Layout.minimumHeight: 260
                    implicitHeight: (width - 2) * 0.5625 + 52
                    color: designTheme.surface1
                    radius: 6
                    border.color: designTheme.cameraPreviewBorder
                    clip: true

                    ColumnLayout {
                        anchors.fill: parent
                        anchors.margins: 1
                        spacing: 0
                        Item {
                            id: cameraViewport
                            Layout.fillWidth: true
                            Layout.preferredHeight: width * 0.5625
                            Rectangle {
                                anchors.fill: parent
                                color: designTheme.surface2
                            }
                            VideoOutput {
                                id: cameraPreviewOutput
                                anchors.fill: parent
                                visible: root.cameraOn && root.cameraState !== "error"
                                fillMode: VideoOutput.PreserveAspectCrop
                            }
                            Column {
                                anchors.centerIn: parent
                                spacing: 12
                                visible: root.cameraOn && root.cameraState === "error"
                                FluentIcon { anchors.horizontalCenter: parent.horizontalCenter; name: "VideoOffRegular"; tone: "muted"; iconSize: 28 }
                                Text { anchors.horizontalCenter: parent.horizontalCenter; text: root.cameraIssue || root.tr("meeting.cameraPermissionIssue", "Não foi possível acessar a câmera."); color: root.muted; font.pixelSize: 14; wrapMode: Text.WordWrap; width: cameraViewport.width * 0.8; horizontalAlignment: Text.AlignHCenter }
                            }
                            Column {
                                anchors.centerIn: parent
                                spacing: 12
                                visible: !root.cameraOn
                                FluentIcon { anchors.horizontalCenter: parent.horizontalCenter; name: "VideoOffRegular"; tone: "muted"; iconSize: 28 }
                                Text { anchors.horizontalCenter: parent.horizontalCenter; text: root.tr("meeting.cameraOffTitle", "Sua câmera está desativada"); color: root.muted; font.pixelSize: 16 }
                            }
                            RowLayout {
                                anchors.horizontalCenter: parent.horizontalCenter
                                anchors.top: parent.top
                                anchors.topMargin: 12
                                visible: root.cameraOn && root.cameraState === "requesting"
                                spacing: 8
                                BusyIndicator { running: true; implicitWidth: 16; implicitHeight: 16 }
                                Text { text: root.tr("meeting.connectingCamera", "Conectando à câmera…"); color: root.ink; font.pixelSize: 12 }
                            }
                            Rectangle {
                                anchors.left: parent.left; anchors.bottom: parent.bottom; anchors.margins: 12
                                width: 28; height: 28; radius: 14; color: Qt.rgba(0, 0, 0, 0.52); visible: root.cameraOn && root.cameraState === "ready"
                                FluentIcon { anchors.centerIn: parent; name: "CameraRegular"; tone: "light"; iconSize: 16 }
                            }
                        }
                        Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.line }
                        Rectangle {
                            Layout.fillWidth: true
                            Layout.preferredHeight: 49
                            color: designTheme.surface1
                            border.color: root.line
                            border.width: 0
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 12
                                anchors.rightMargin: 12
                                spacing: 8
                                FluentIcon { name: "CameraRegular"; tone: "light"; iconSize: 20 }
                                ToolButton {
                                    Layout.preferredWidth: 18; Layout.preferredHeight: 32; padding: 0
                                    background: Rectangle { color: "transparent" }
                                    contentItem: FluentIcon { name: "ChevronDownRegular"; tone: "muted"; iconSize: 14 }
                                    Accessible.name: root.tr("meeting.cameraLabel", "Câmera")
                                    onClicked: cameraMenu.open()
                                }
                                Rectangle {
                                    Layout.preferredWidth: 40; Layout.preferredHeight: 20; radius: 10
                                    color: root.cameraOn ? root.brand : designTheme.deviceToggleBackground
                                    border.color: root.cameraOn ? root.brand : designTheme.cameraPreviewBorder
                                    Rectangle {
                                        width: 16; height: 16; y: 2; radius: 8
                                        x: root.cameraOn ? parent.width - width - 2 : 2
                                        color: root.cameraOn ? designTheme.cameraDisabledBackground : root.muted
                                        Behavior on x { NumberAnimation { duration: 140 } }
                                    }
                                    MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.toggleCamera() }
                                }
                                Rectangle { Layout.preferredWidth: 1; Layout.preferredHeight: 28; Layout.leftMargin: 8; Layout.rightMargin: 8; color: root.line }
                                Button {
                                    Layout.preferredHeight: 36
                                    text: root.tr("meeting.effectsAndAvatars", "Efeitos e avatares")
                                    onClicked: effectsPanel.open()
                                    background: Rectangle { color: parent.hovered ? designTheme.lineSoft : "transparent"; radius: 4 }
                                    contentItem: RowLayout {
                                        spacing: 8
                                        FluentIcon { name: "SparkleRegular"; tone: "muted"; iconSize: 16 }
                                        Text { text: parent.parent.text; color: root.ink; font.pixelSize: 14; font.weight: Font.Medium; elide: Text.ElideRight }
                                    }
                                }
                                Item { Layout.fillWidth: true }
                                Text {
                                    visible: root.backgroundChoice !== "none"
                                    text: root.backgroundChoice === "blur" ? root.tr("meeting.backgroundSelectedBlur", "Desfoque") : root.tr("meeting.backgroundCustom", "Personalizado")
                                    color: root.muted; font.pixelSize: 11; elide: Text.ElideRight
                                }
                            }
                        }
                    }
                }
            }

            ColumnLayout {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignTop
                Layout.preferredWidth: 0.94
                Layout.maximumHeight: audioOptions.implicitHeight
                spacing: 8

                ColumnLayout {
                    id: audioOptions
                    Layout.fillWidth: true
                    spacing: 8

                    Rectangle {
                        Layout.fillWidth: true
                        Layout.preferredHeight: 188
                        radius: 6
                        color: designTheme.surface1
                        border.color: root.audioMode === "computer" ? root.brand : designTheme.cameraPreviewBorder
                        ColumnLayout {
                            anchors.fill: parent
                            anchors.margins: 1
                            spacing: 0
                            Button {
                                Layout.fillWidth: true; Layout.preferredHeight: 52
                                onClicked: root.setAudioMode("computer")
                                background: Rectangle { color: root.audioMode === "computer" ? designTheme.surface2 : "transparent"; radius: 5 }
                                contentItem: RowLayout {
                                    anchors.fill: parent; anchors.leftMargin: 16; spacing: 12
                                    Item { Layout.preferredWidth: 20; Layout.preferredHeight: 20
                                        Rectangle { anchors.fill: parent; radius: 10; color: "transparent"; border.color: root.audioMode === "computer" ? root.brandLight : root.muted; border.width: 1
                                            Rectangle { anchors.centerIn: parent; width: 10; height: 10; radius: 5; color: root.brandLight; visible: root.audioMode === "computer" }
                                        }
                                    }
                                    Text { text: root.tr("meeting.computerAudio", "Áudio do computador"); color: root.ink; font.pixelSize: 14; font.weight: Font.DemiBold }
                                    Item { Layout.fillWidth: true }
                                }
                            }
                            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.line }
                            ColumnLayout {
                                Layout.fillWidth: true; Layout.fillHeight: true
                                Layout.leftMargin: 12; Layout.rightMargin: 12; Layout.topMargin: 4; Layout.bottomMargin: 4
                                spacing: 0
                                RowLayout {
                                    Layout.fillWidth: true; Layout.preferredHeight: 40; spacing: 16
                                    FluentIcon { name: "MicRegular"; tone: "muted"; iconSize: 20 }
                                    Text { Layout.fillWidth: true; text: (root.selectedMicrophoneDevice ? root.selectedMicrophoneDevice.description : mediaDevices.defaultAudioInput.description) || root.tr("meeting.defaultMicrophone", "Microfone padrão"); color: root.ink; font.pixelSize: 14; elide: Text.ElideRight }
                                    ToolButton { Layout.preferredWidth: 18; Layout.preferredHeight: 30; padding: 0; text: "⌄"; palette.buttonText: root.muted; onClicked: microphoneMenu.open() }
                                    Rectangle {
                                        Layout.preferredWidth: 40; Layout.preferredHeight: 20; radius: 10
                                        color: root.microphoneOn ? root.brand : designTheme.deviceToggleBackground
                                        border.color: root.microphoneOn ? root.brand : designTheme.cameraPreviewBorder
                                        Rectangle { width: 16; height: 16; y: 2; radius: 8; x: root.microphoneOn ? parent.width - width - 2 : 2; color: root.microphoneOn ? designTheme.cameraDisabledBackground : root.muted; Behavior on x { NumberAnimation { duration: 140 } } }
                                        MouseArea { anchors.fill: parent; cursorShape: Qt.PointingHandCursor; onClicked: root.microphoneOn = !root.microphoneOn }
                                    }
                                }
                                RowLayout {
                                    Layout.fillWidth: true; Layout.preferredHeight: 40; spacing: 16
                                    FluentIcon { name: "Speaker2Regular"; tone: "muted"; iconSize: 20 }
                                    Text { Layout.fillWidth: true; text: (root.selectedSpeakerDevice ? root.selectedSpeakerDevice.description : mediaDevices.defaultAudioOutput.description) || root.tr("meeting.defaultSpeaker", "Alto-falante padrão"); color: root.ink; font.pixelSize: 14; elide: Text.ElideRight }
                                    ToolButton { Layout.preferredWidth: 18; Layout.preferredHeight: 30; padding: 0; text: "⌄"; palette.buttonText: root.muted; onClicked: speakerMenu.open() }
                                }
                                RowLayout {
                                    Layout.fillWidth: true; Layout.preferredHeight: 32
                                    Item { Layout.fillWidth: true }
                                    Button {
                                        text: root.audioTestActive ? root.tr("meeting.cancelAudioTest", "Cancelar teste de áudio") : root.tr("meeting.testAudio", "Testar o microfone e alto-falante")
                                        padding: 2
                                        background: Rectangle { color: "transparent" }
                                        contentItem: Text { text: parent.text; color: root.brandLight; font.pixelSize: 12; horizontalAlignment: Text.AlignRight; verticalAlignment: Text.AlignVCenter; font.underline: parent.hovered }
                                        onClicked: {
                                            if (root.audioTestActive) speakerTest.stop()
                                            else speakerTest.play()
                                        }
                                    }
                                }
                            }
                        }
                    }

                    Repeater {
                        model: [
                            { id: "phone", key: "meeting.phoneAudio" },
                            { id: "room", key: "meeting.roomAudio" },
                            { id: "none", key: "meeting.noAudio" }
                        ]
                        delegate: Rectangle {
                            required property var modelData
                            Layout.fillWidth: true; Layout.preferredHeight: 46; radius: 6
                            color: root.audioMode === modelData.id ? designTheme.surface2 : designTheme.surface1
                            border.color: root.audioMode === modelData.id ? root.brand : designTheme.cameraPreviewBorder
                            opacity: modelData.id === "none" ? 1 : 0.62
                            RowLayout {
                                anchors.fill: parent; anchors.leftMargin: 16; spacing: 12
                                Item { Layout.preferredWidth: 20; Layout.preferredHeight: 20
                                    Rectangle { anchors.fill: parent; radius: 10; color: "transparent"; border.color: root.audioMode === modelData.id ? root.brandLight : designTheme.muted2; border.width: 1
                                        Rectangle { anchors.centerIn: parent; width: 10; height: 10; radius: 5; color: root.brandLight; visible: root.audioMode === modelData.id }
                                    }
                                }
                                Text { text: root.tr(modelData.key, modelData.id === "none" ? "Não usar áudio" : "Áudio indisponível"); color: modelData.id === "none" ? root.ink : root.muted; font.pixelSize: 14; font.weight: Font.DemiBold }
                                Item { Layout.fillWidth: true }
                            }
                            MouseArea { anchors.fill: parent; enabled: modelData.id === "none"; cursorShape: enabled ? Qt.PointingHandCursor : Qt.ArrowCursor; onClicked: root.setAudioMode("none") }
                        }
                    }
                }
            }
        }

        Item { Layout.fillWidth: true; Layout.fillHeight: true; Layout.minimumHeight: 0 }

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: root.width * 0.065
            Layout.rightMargin: root.width * 0.065
            Layout.topMargin: 3
            spacing: 8
            Item { Layout.fillWidth: true }
            Button {
                Layout.preferredHeight: 36; padding: 16
                text: root.tr("meeting.cancel", "Cancelar")
                onClicked: { root.cancelled(); root.close() }
                background: Rectangle { color: parent.hovered ? designTheme.lineSoft : "transparent"; radius: 6; border.color: designTheme.cameraPreviewBorder }
                contentItem: Text { text: parent.text; color: root.ink; font.pixelSize: 14; font.weight: Font.Medium; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
            }
            Button {
                Layout.preferredWidth: 140; Layout.preferredHeight: 36; padding: 16
                enabled: !root.preparingMeeting && root.joinUrl.length > 0
                text: root.preparingMeeting ? root.tr("meeting.preparing", "Preparando reunião…") : root.tr("meeting.join", "Ingressar agora")
                onClicked: root.joinRequested(root.cameraOn, root.microphoneOn, root.audioMode)
                background: Rectangle { color: parent.down ? designTheme.brandPressed : parent.hovered ? designTheme.brandHover : root.brand; radius: 6; border.color: root.brand }
                contentItem: Text { text: parent.text; color: designTheme.textOnAccent; font.pixelSize: 14; font.weight: Font.DemiBold; horizontalAlignment: Text.AlignHCenter; verticalAlignment: Text.AlignVCenter }
            }
        }
        Text {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: 8
            visible: root.joinIssue.length > 0
            text: root.joinIssue
            color: designTheme.danger
            font.pixelSize: 12
            wrapMode: Text.WordWrap
            horizontalAlignment: Text.AlignHCenter
            Layout.maximumWidth: root.width * 0.76
        }
        Text { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 40; Layout.bottomMargin: 28; text: root.tr("meeting.helpLink", "Precisa de ajuda?"); color: root.brandLight; font.pixelSize: 12; font.underline: true }
    }

    Popup {
        id: cameraMenu
        x: 12; y: root.height - 120; width: 220; padding: 6
        background: Rectangle { color: designTheme.surface1; radius: 8; border.color: root.line }
        ColumnLayout {
            width: parent.width; spacing: 2
            Repeater {
                model: mediaDevices.videoInputs
                delegate: Button {
                    required property var modelData
                    Layout.fillWidth: true; text: modelData.description
                    background: Rectangle { color: parent.hovered ? designTheme.surface2 : "transparent"; radius: 4 }
                    contentItem: Text { text: parent.text; color: root.ink; font.pixelSize: 13; horizontalAlignment: Text.AlignLeft; verticalAlignment: Text.AlignVCenter; leftPadding: 10 }
                    onClicked: { root.selectedCameraDevice = modelData; root.cameraDeviceLabel = modelData.description; cameraMenu.close(); if (root.cameraOn) root.cameraState = "requesting" }
                }
            }
        }
    }

    Popup {
        id: microphoneMenu
        x: 170; y: root.height - 410; width: 280; padding: 6
        background: Rectangle { color: designTheme.surface1; radius: 8; border.color: root.line }
        ColumnLayout {
            width: parent.width; spacing: 2
            Repeater {
                model: mediaDevices.audioInputs
                delegate: Button {
                    required property var modelData
                    Layout.fillWidth: true; text: modelData.description
                    background: Rectangle { color: parent.hovered ? designTheme.surface2 : "transparent"; radius: 4 }
                    contentItem: Text { text: parent.text; color: root.ink; font.pixelSize: 13; horizontalAlignment: Text.AlignLeft; verticalAlignment: Text.AlignVCenter; leftPadding: 10; elide: Text.ElideRight }
                    onClicked: { root.selectedMicrophoneDevice = modelData; microphoneMenu.close() }
                }
            }
        }
    }
    Popup {
        id: speakerMenu
        x: 170; y: root.height - 350; width: 280; padding: 6
        background: Rectangle { color: designTheme.surface1; radius: 8; border.color: root.line }
        ColumnLayout {
            width: parent.width; spacing: 2
            Repeater {
                model: mediaDevices.audioOutputs
                delegate: Button {
                    required property var modelData
                    Layout.fillWidth: true; text: modelData.description
                    background: Rectangle { color: parent.hovered ? designTheme.surface2 : "transparent"; radius: 4 }
                    contentItem: Text { text: parent.text; color: root.ink; font.pixelSize: 13; horizontalAlignment: Text.AlignLeft; verticalAlignment: Text.AlignVCenter; leftPadding: 10; elide: Text.ElideRight }
                    onClicked: { root.selectedSpeakerDevice = modelData; speakerMenu.close() }
                }
            }
        }
    }

    MeetingEffectsPanel {
        id: effectsPanel
        theme: designTheme
        catalog: root.catalog
        selectedBackground: root.backgroundChoice
        onBackgroundSelected: function(choice) { root.backgroundChoice = choice }
    }

    MediaPlayer {
        id: speakerTest
        source: "../assets/meeting-test-tone.wav"
        audioOutput: localSpeaker
        loops: 2
        onPlayingChanged: root.audioTestActive = playing
    }
    Connections {
        target: cameraPreviewOutput.videoSink
        function onVideoFrameChanged(frame) { if (root.cameraOn) root.cameraState = "ready" }
    }
    Component.onCompleted: {
        selectedCameraDevice = mediaDevices.defaultVideoInput
        selectedMicrophoneDevice = mediaDevices.defaultAudioInput
        selectedSpeakerDevice = mediaDevices.defaultAudioOutput
        cameraOn = mediaPreferences.cameraEnabled
        microphoneOn = mediaPreferences.microphoneEnabled
        mediaPreferencesReady = true
    }
    onCameraOnChanged: if (mediaPreferencesReady) mediaPreferences.cameraEnabled = cameraOn
    onMicrophoneOnChanged: if (mediaPreferencesReady) mediaPreferences.microphoneEnabled = microphoneOn
    onClosing: speakerTest.stop()
}
