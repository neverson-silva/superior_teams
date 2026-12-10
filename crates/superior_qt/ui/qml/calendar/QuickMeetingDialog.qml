import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Dialog {
    id: root

    required property var theme
    required property var catalog
    property string titleDraft: ""
    property bool linkVisible: false
    property bool linkCopied: false
    property bool pending: false
    property bool sharePending: false
    property string joinUrl: ""
    property string shareIssue: ""
    signal startRequested(string title)
    signal shareLinkRequested(string title)

    function setShareResult(url, issue) {
        joinUrl = url || ""
        shareIssue = issue || ""
        sharePending = false
        linkVisible = true
        linkCopied = false
    }

    modal: true
    width: Math.min(600, parent ? parent.width - 32 : 568)
    anchors.centerIn: parent
    padding: 0
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside

    onOpened: {
        titleDraft = root.catalog["meeting.instantTitle"] || "Reunião instantânea"
        linkVisible = false
        linkCopied = false
        pending = false
        sharePending = false
        joinUrl = ""
        shareIssue = ""
        titleInput.forceActiveFocus()
    }

    background: Rectangle {
        color: "#292929"
        radius: 9
        border.color: "#414141"
        border.width: 1
    }

    contentItem: ColumnLayout {
        spacing: 0
        Item { Layout.fillWidth: true; Layout.preferredHeight: 20 }

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 25
            Layout.rightMargin: 16
            Layout.preferredHeight: 32
            spacing: 12
            Text {
                Layout.fillWidth: true
                text: root.catalog["meeting.quickMeetingTitle"] || root.catalog["calendar-screen.startNow"] || "Reunir agora"
                color: root.theme.appText
                font.pixelSize: 20
                font.weight: Font.DemiBold
                font.letterSpacing: -0.3
                elide: Text.ElideRight
                verticalAlignment: Text.AlignVCenter
            }
            ToolButton {
                Layout.preferredWidth: 32
                Layout.preferredHeight: 32
                enabled: !root.pending
                padding: 0
                background: Rectangle { radius: 6; color: parent.hovered ? root.theme.surface3 : "transparent"; border.color: root.theme.line }
                contentItem: FluentIcon { name: "DismissRegular"; tone: root.theme.dark ? "light" : "dark"; iconSize: 18 }
                ToolTip.text: root.catalog["meeting.quickMeetingClose"] || "Fechar"
                ToolTip.visible: hovered
                onClicked: root.close()
            }
        }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 25
            Layout.rightMargin: 25
            Layout.topMargin: 24
            spacing: 6
            Text {
                text: root.catalog["meeting.quickMeetingName"] || "Nome da reunião"
                color: root.theme.appText
                font.pixelSize: 14
                Layout.fillWidth: true
            }
            TextField {
                id: titleInput
                Layout.fillWidth: true
                Layout.preferredHeight: 32
                text: root.titleDraft
                maximumLength: 120
                enabled: !root.pending
                color: root.theme.appText
                font.pixelSize: 14
                leftPadding: 8
                rightPadding: 8
                background: Rectangle {
                    color: "#292929"
                    radius: 4
                    border.color: titleInput.activeFocus ? root.theme.appText : "#686868"
                    border.width: 1
                }
                onTextChanged: {
                    if (root.titleDraft !== text) {
                        root.titleDraft = text
                        root.linkVisible = false
                        root.linkCopied = false
                    }
                }
                Keys.onReturnPressed: if (root.titleDraft.trim().length > 0 && !root.pending) root.startRequested(root.titleDraft.trim())
            }
        }

        Rectangle {
            visible: root.linkVisible
            Layout.fillWidth: true
            Layout.leftMargin: 25
            Layout.rightMargin: 25
            Layout.topMargin: 8
            Layout.preferredHeight: 38
            radius: 6
            color: root.theme.surface1
            border.color: root.theme.line
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 8
                anchors.rightMargin: 8
                spacing: 8
                FluentIcon { name: "LinkRegular"; tone: "muted"; iconSize: 14 }
                Text {
                    Layout.fillWidth: true
                    text: root.shareIssue || (root.sharePending ? (root.catalog["meeting.quickMeetingCreatingLink"] || "Criando link…") : root.joinUrl)
                    color: root.shareIssue ? root.theme.danger : root.theme.muted
                    font.pixelSize: 12
                    elide: Text.ElideMiddle
                }
                Button {
                    Layout.preferredHeight: 28
                    padding: 8
                    enabled: root.joinUrl.length > 0 && !root.sharePending
                    text: root.linkCopied ? (root.catalog["meeting.quickMeetingLinkCopied"] || "Link copiado") : (root.catalog["meeting.quickMeetingCopyLink"] || "Copiar link")
                    icon.source: ""
                    onClicked: {
                        copyBuffer.text = root.joinUrl
                        copyBuffer.selectAll()
                        copyBuffer.copy()
                        copyBuffer.deselect()
                        root.linkCopied = true
                    }
                    background: Rectangle { color: parent.hovered ? root.theme.surface3 : "transparent"; radius: 4; border.color: root.theme.line }
                    contentItem: RowLayout {
                        spacing: 5
                        FluentIcon { name: root.linkCopied ? "CheckmarkRegular" : "ClipboardRegular"; tone: root.linkCopied ? "brand" : (root.theme.dark ? "light" : "dark"); iconSize: 13 }
                        Text { text: parent.parent.text; color: root.theme.appText; font.pixelSize: 12; font.weight: Font.Medium }
                    }
                }
            }
        }

        Item { Layout.fillWidth: true; Layout.preferredHeight: 20 }

        TextEdit {
            id: copyBuffer
            x: 0; y: 0; width: 1; height: 1
            opacity: 0
            enabled: true
            readOnly: true
            selectByMouse: false
            text: ""
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.leftMargin: 25
            Layout.rightMargin: 25
            Layout.bottomMargin: 34
            spacing: 8
            Item { Layout.fillWidth: true }
            Button {
                Layout.preferredWidth: 160
                Layout.preferredHeight: 32
                enabled: root.titleDraft.trim().length > 0 && !root.pending
                text: root.catalog["meeting.quickMeetingStart"] || "Iniciar reunião"
                onClicked: root.startRequested(root.titleDraft.trim())
                background: Rectangle { radius: 6; color: parent.enabled ? parent.down ? root.theme.brand : parent.hovered ? root.theme.brandHover : root.theme.brand : Qt.alpha(root.theme.brand, 0.6); border.color: root.theme.brand }
                contentItem: RowLayout {
                    spacing: 6
                    Item { Layout.fillWidth: true }
                    FluentIcon { name: "VideoRegular"; tone: "light"; iconSize: 16 }
                    Text { text: parent.parent.text; color: root.theme.textOnAccent; font.pixelSize: 14; font.weight: Font.DemiBold }
                    Item { Layout.fillWidth: true }
                }
            }
            Button {
                Layout.preferredWidth: Math.min(266, Math.max(180, root.width - 200))
                Layout.preferredHeight: 32
                enabled: root.titleDraft.trim().length > 0 && !root.pending
                text: root.catalog["meeting.quickMeetingGetLink"] || "Obter link de compartilhamento"
                onClicked: {
                    if (root.sharePending) return
                    root.joinUrl = ""
                    root.shareIssue = ""
                    root.linkVisible = true
                    root.linkCopied = false
                    root.sharePending = true
                    root.shareLinkRequested(root.titleDraft.trim())
                }
                background: Rectangle { radius: 6; color: parent.hovered ? root.theme.surface3 : "transparent"; border.color: "#686868" }
                contentItem: RowLayout {
                    spacing: 6
                    Item { Layout.fillWidth: true }
                    FluentIcon { name: "LinkRegular"; tone: root.theme.dark ? "light" : "dark"; iconSize: 18 }
                    Text { text: parent.parent.text; color: root.theme.appText; font.pixelSize: 14; font.weight: Font.DemiBold; elide: Text.ElideRight }
                    Item { Layout.fillWidth: true }
                }
            }
        }
    }
}
