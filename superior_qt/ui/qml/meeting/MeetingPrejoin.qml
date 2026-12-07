import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Window {
    id: root
    width: 1120; height: 760; minimumWidth: 820; minimumHeight: 620
    title: root.catalog["meeting.prejoinWindowTitle"].replace("{title}", root.meetingTitle)
    color: root.surface
    palette.window: designTheme.appBg
    palette.windowText: designTheme.appText
    palette.base: designTheme.surface1
    palette.alternateBase: designTheme.surface2
    palette.text: designTheme.appText
    palette.button: designTheme.surface2
    palette.buttonText: designTheme.appText
    palette.highlight: designTheme.brand
    palette.highlightedText: designTheme.textOnAccent
    palette.placeholderText: designTheme.muted
    modality: Qt.ApplicationModal
    property bool dark: true
    property string themeVariant: "dark"
    required property var catalog
    Theme { id: designTheme; dark: root.dark; variant: root.themeVariant }
    property color surface: designTheme.surface1
    property color canvas: designTheme.appBg
    property color raised: designTheme.surface2
    property color ink: designTheme.appText
    property color muted: designTheme.muted
    property color line: designTheme.line
    property color brand: designTheme.brand
    property color brandLight: designTheme.brandBright
    property color good: designTheme.good
    property string meetingTitle: "Reunião de equipe"
    property bool cameraOn: false
    property string cameraState: "off"
    property bool microphoneOn: true
    property string audioMode: "computer"
    property string backgroundChoice: "none"
    property bool audioTestActive: false
    property real audioTestLevel: 0.38
    property string deviceIssue: ""
    property bool effectsOpen: false
    opacity: 0
    signal joinRequested(bool cameraEnabled, bool microphoneEnabled, string selectedAudioMode)
    signal cancelled()

    function toggleCamera() {
        cameraOn = !cameraOn
        deviceIssue = ""
        cameraState = cameraOn ? "requesting" : "off"
        if (cameraOn) cameraStart.restart()
    }

    onVisibleChanged: if (visible) { opacity = 0; prejoinEnter.restart() }
    NumberAnimation {
        id: prejoinEnter
        target: root; property: "opacity"; from: 0; to: 1; duration: 180; easing.type: Easing.OutCubic
    }

    ColumnLayout {
        anchors.fill: parent; spacing: 0
        Item { Layout.fillWidth: true; Layout.preferredHeight: 42 }
        Image { Layout.alignment: Qt.AlignHCenter; Layout.preferredWidth: 48; Layout.preferredHeight: 48; source: "../assets/microsoft-teams-startup.png"; sourceSize.width: 96; sourceSize.height: 96; fillMode: Image.PreserveAspectFit }
        ColumnLayout { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 12; spacing: 9
            Text { Layout.alignment: Qt.AlignHCenter; text: root.catalog["meeting.meetingReady"]; color: root.ink; font.pixelSize: 20; font.weight: Font.Medium }
            TextField { id: meetingName; Layout.alignment: Qt.AlignHCenter; Layout.preferredWidth: Math.min(root.width * .46, 360); text: root.meetingTitle; readOnly: true; horizontalAlignment: TextInput.AlignHCenter; color: root.ink; font.pixelSize: 16; background: Rectangle { color: root.raised; radius: 6; border.color: root.line } }
        }
        RowLayout { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 10; spacing: -8
            Repeater { model: [ { initials: "NB", color: "#008f6b" }, { initials: "RF", color: "#168bd2" }, { initials: "RO", color: "#00a887" }, { initials: "CS", color: "#7858ba" } ]
                delegate: Rectangle { required property var modelData; width: 28; height: 28; radius: 14; color: modelData.color; border.color: root.surface; border.width: 2; Text { anchors.centerIn: parent; text: modelData.initials; color: "white"; font.pixelSize: 9; font.bold: true } }
            }
        }
        Item { Layout.fillWidth: true; Layout.preferredHeight: 24 }

        RowLayout {
            Layout.alignment: Qt.AlignHCenter; Layout.fillWidth: true; Layout.fillHeight: true
            Layout.leftMargin: root.width * .065; Layout.rightMargin: root.width * .065; spacing: 16
            ColumnLayout { Layout.fillWidth: true; Layout.fillHeight: true; Layout.preferredWidth: 1.06; spacing: 0
                Rectangle { Layout.fillWidth: true; Layout.fillHeight: true; Layout.minimumHeight: 180; color: root.raised; border.color: root.line; radius: 7; clip: true
                    Rectangle { anchors.fill: parent; visible: root.cameraOn; gradient: Gradient {
                        GradientStop { position: 0; color: designTheme.meetingPreviewStart }
                        GradientStop { position: 1; color: designTheme.meetingPreviewEnd }
                    } }
                    Column { anchors.centerIn: parent; spacing: 12; visible: root.cameraOn && root.cameraState === "ready"
                        Rectangle { anchors.horizontalCenter: parent.horizontalCenter; width: 92; height: 92; radius: 46; color: "#008f6b"; Text { anchors.centerIn: parent; text: "NB"; color: "white"; font.pixelSize: 27; font.bold: true } }
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: root.catalog["meeting.previewLabel"]; color: root.ink; font.pixelSize: 12 }
                    }
                    Column { anchors.centerIn: parent; spacing: 10; visible: !root.cameraOn
                        FluentIcon { anchors.horizontalCenter: parent.horizontalCenter; name: "VideoOffRegular"; tone: designTheme.highContrast ? "brand" : root.dark ? "muted" : "light"; iconSize: 30 }
                        Text { anchors.horizontalCenter: parent.horizontalCenter; text: root.catalog["meeting.cameraOffTitle"]; color: root.muted; font.pixelSize: 15 }
                    }
                    RowLayout { anchors.horizontalCenter: parent.horizontalCenter; anchors.top: parent.top; anchors.topMargin: 12; visible: root.cameraOn && root.cameraState === "requesting"; spacing: 7
                        BusyIndicator { running: true; implicitWidth: 17; implicitHeight: 17 }
                        Text { text: root.catalog["meeting.connectingCamera"]; color: root.ink; font.pixelSize: 10 }
                    }
                    Rectangle { anchors.left: parent.left; anchors.bottom: parent.bottom; anchors.margins: 12; width: 30; height: 30; radius: 15; color: "#008f6b"; visible: root.cameraOn; Text { anchors.centerIn: parent; text: "NB"; color: "white"; font.pixelSize: 9 } }
                }
                RowLayout { Layout.fillWidth: true; Layout.preferredHeight: 48; spacing: 8
                    ToolButton { icon.source: "../assets/fluent/CameraRegular-" + (root.cameraOn ? "brand" : "muted") + ".svg"; icon.width: 20; icon.height: 20; onClicked: root.toggleCamera(); ToolTip.visible: hovered; ToolTip.text: root.cameraOn ? root.catalog["meeting.cameraOff"] : root.catalog["meeting.cameraOn"] }
                    ComboBox { Layout.preferredWidth: 150; model: [root.catalog["meeting.systemDefault"], root.catalog["meeting.cameraLabel"] + " 1", root.catalog["meeting.cameraLabel"] + " 2"]; enabled: root.cameraOn; font.pixelSize: 10 }
                    Rectangle { width: 1; height: 26; color: root.line }
                    Button { text: "✦  " + root.catalog["meeting.effectsAndAvatars"]; onClicked: effectsPanel.open() }
                    Item { Layout.fillWidth: true }
                    Text { visible: root.backgroundChoice !== "none"; text: root.backgroundChoice === "blur" ? root.catalog["meeting.backgroundSelectedBlur"] : root.backgroundChoice === "custom" ? root.catalog["meeting.backgroundCustom"] : root.backgroundChoice; color: root.muted; font.pixelSize: 10 }
                }
            }
            ColumnLayout { Layout.fillWidth: true; Layout.fillHeight: true; Layout.preferredWidth: .94; spacing: 8
                Text { text: root.catalog["meeting.audioModes"]; color: root.ink; font.pixelSize: 13; font.weight: Font.DemiBold; Layout.bottomMargin: 2 }
                Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 180; radius: 7; color: root.raised; border.color: root.line
                    ColumnLayout { anchors.fill: parent; anchors.margins: 12; spacing: 9
                        RadioButton { text: root.catalog["meeting.computerAudio"]; checked: root.audioMode === "computer"; onClicked: root.audioMode = "computer"; palette.text: root.ink; font.pixelSize: 11 }
                        RowLayout { Layout.fillWidth: true; spacing: 8
                            FluentIcon { name: "MicRegular"; tone: designTheme.highContrast ? "brand" : root.dark ? "muted" : "light"; iconSize: 19 }
                            ComboBox { Layout.fillWidth: true; model: [root.catalog["meeting.systemDefault"], root.catalog["meeting.microphoneLabel"] + " 1", root.catalog["meeting.microphoneLabel"] + " 2"]; enabled: root.audioMode === "computer"; font.pixelSize: 10 }
                            Switch { checked: root.microphoneOn; onToggled: root.microphoneOn = checked }
                        }
                        RowLayout { Layout.fillWidth: true; spacing: 8
                            FluentIcon { name: "Speaker2Regular"; tone: designTheme.highContrast ? "brand" : root.dark ? "muted" : "light"; iconSize: 19 }
                            ComboBox { Layout.fillWidth: true; model: [root.catalog["meeting.systemDefault"], root.catalog["meeting.speakerLabel"] + " 2"]; enabled: root.audioMode === "computer"; font.pixelSize: 10 }
                        }
                        RowLayout { Layout.fillWidth: true
                            Item { Layout.fillWidth: true }
                            Rectangle { visible: root.audioTestActive; width: 64; height: 4; radius: 2; color: root.line
                                Rectangle { width: parent.width * root.audioTestLevel; height: parent.height; radius: 2; color: root.brandLight; Behavior on width { NumberAnimation { duration: 80 } } }
                            }
                            Button { text: root.audioTestActive ? root.catalog["meeting.testingAudio"] : root.catalog["meeting.testAudio"]; enabled: !root.audioTestActive; onClicked: { root.audioTestActive = true; audioTest.start() } }
                        }
                    }
                }
                RadioButton { text: root.catalog["meeting.phoneAudio"]; enabled: false; palette.text: root.muted; font.pixelSize: 11 }
                RadioButton { text: root.catalog["meeting.roomAudio"]; enabled: false; palette.text: root.muted; font.pixelSize: 11 }
                Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 56; radius: 7; color: root.raised; border.color: root.line
                    RadioButton { anchors.fill: parent; anchors.leftMargin: 9; text: root.catalog["meeting.noAudio"]; checked: root.audioMode === "none"; onClicked: root.audioMode = "none"; palette.text: root.ink; font.pixelSize: 11 }
                }
                Text { text: root.catalog["meeting.previewNotice"]; color: root.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true; Layout.topMargin: 4 }
                Rectangle { visible: root.deviceIssue.length > 0; Layout.fillWidth: true; implicitHeight: issueLabel.implicitHeight + 18; radius: 6; color: designTheme.dangerSubtle; border.color: designTheme.dangerBorder
                    Text { id: issueLabel; anchors.fill: parent; anchors.margins: 8; text: root.deviceIssue; color: designTheme.danger; font.pixelSize: 9; wrapMode: Text.Wrap; verticalAlignment: Text.AlignVCenter }
                }
                Item { Layout.fillHeight: true }
            }
        }
        RowLayout { Layout.alignment: Qt.AlignHCenter; Layout.fillWidth: true; Layout.leftMargin: root.width * .065; Layout.rightMargin: root.width * .065; Layout.topMargin: 12; spacing: 8
            Item { Layout.fillWidth: true }
            Button { text: root.catalog["meeting.cancel"]; onClicked: { root.cancelled(); root.close() } }
            Button { text: root.catalog["meeting.join"]; highlighted: true; onClicked: { root.joinRequested(root.cameraOn, root.microphoneOn, root.audioMode); root.close() } }
        }
        Text { Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 10; Layout.bottomMargin: 10; text: "Ajuda para reuniões"; color: root.brandLight; font.pixelSize: 10; font.underline: true }
    }

    MeetingEffectsPanel {
        id: effectsPanel
        theme: designTheme
        catalog: root.catalog
        selectedBackground: root.backgroundChoice
        onBackgroundSelected: function(choice) { root.backgroundChoice = choice }
    }
    Timer { id: audioTest; interval: 2400; onTriggered: root.audioTestActive = false }
    Timer { id: cameraStart; interval: 550; onTriggered: if (root.cameraOn) root.cameraState = "ready" }
    NumberAnimation on audioTestLevel { from: 0.18; to: 0.92; duration: 700; loops: Animation.Infinite; easing.type: Easing.InOutSine; running: root.audioTestActive }
}
