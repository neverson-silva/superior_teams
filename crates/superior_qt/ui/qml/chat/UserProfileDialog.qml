import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import ".."

Popup {
    id: root
    required property var theme
    required property var catalog
    property var profile: null
    property bool profileLoading: false
    property string profileIssue: ""
    property string initialView: "overview"
    property string activeTab: "overview"
    property bool organizationOpen: false
    property real backdropOpacity: 0
    property real contentOffset: 10

    signal conversationRequested(string chatTitle)
    signal retryRequested()

    modal: true
    focus: true
    padding: 0
    closePolicy: Popup.CloseOnPressOutside | Popup.CloseOnEscape
    width: Math.min(720, Math.max(0, (parent ? parent.width : 960) * 0.76))
    height: Math.min(520, Math.max(0, (parent ? parent.height : 720) * 0.82))

    function tr(key, fallback) {
        return catalog && catalog[key] ? catalog[key] : fallback
    }
    function presenceKey() {
        if (!profile) return "offline"
        if (profile.presence === "available" || profile.presence === "online") return "online"
        if (profile.presence === "busy") return "busy"
        if (profile.presence === "dnd") return "dnd"
        if (profile.presence === "away") return "away"
        return "offline"
    }
    function presenceLabel() {
        const key = "presence.status." + presenceKey()
        return catalog && catalog[key] ? catalog[key] : presenceKey()
    }
    function contactValue(value) {
        if (profileLoading) return tr("profile-hover.loadingContact", "Carregando…")
        return value && String(value).trim().length ? String(value) : tr("profile-hover.noContactData", "Não informado")
    }
    function openChatAction() {
        const title = profile && profile.chatTitle ? profile.chatTitle : profile ? profile.displayName : ""
        if (title.length) conversationRequested(title)
        close()
    }
    function selectView(view) {
        organizationOpen = view === "organization"
        activeTab = view === "profile" ? "profile" : "overview"
    }

    parent: Overlay.overlay
    anchors.centerIn: parent
    Overlay.modal: Rectangle {
        color: root.theme.overlayModal
        opacity: root.backdropOpacity
        Behavior on opacity {
            NumberAnimation {
                duration: 160
                easing.type: Easing.BezierSpline
                easing.bezierCurve: [0, 0, 0.58, 1, 1, 1]
            }
        }
    }
    background: Item {}

    onAboutToShow: {
        opacity = 0
        scale = 0.985
        contentOffset = 10
        backdropOpacity = 1
        organizationOpen = initialView === "organization"
        activeTab = initialView === "profile" ? "profile" : "overview"
    }
    onAboutToHide: backdropOpacity = 0
    onClosed: {
        opacity = 1
        scale = 1
        organizationOpen = false
        activeTab = "overview"
    }

    enter: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 220; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.16, 1, 0.3, 1, 1, 1] }
            NumberAnimation { property: "scale"; from: 0.985; to: 1; duration: 220; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.16, 1, 0.3, 1, 1, 1] }
            NumberAnimation { target: root; property: "contentOffset"; from: 10; to: 0; duration: 220; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.16, 1, 0.3, 1, 1, 1] }
        }
    }
    exit: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 1; to: 0; duration: 160; easing.type: Easing.InCubic }
            NumberAnimation { property: "scale"; from: 1; to: 0.985; duration: 160; easing.type: Easing.InCubic }
            NumberAnimation { target: root; property: "contentOffset"; from: 0; to: 10; duration: 160; easing.type: Easing.InCubic }
        }
    }

    contentItem: Rectangle {
        id: dialogSurface
        color: root.theme.profileDialogBackground
        border.width: 1
        border.color: root.theme.line
        radius: 8
        clip: true
        transform: Translate { y: root.contentOffset }

        ColumnLayout {
            anchors.fill: parent
            spacing: 0

            Item {
                Layout.fillWidth: true
                Layout.preferredHeight: 150

                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 24
                    anchors.rightMargin: 52
                    anchors.topMargin: 20
                    anchors.bottomMargin: 16
                    spacing: 24

                    Item {
                        Layout.preferredWidth: 88
                        Layout.preferredHeight: 88
                        Layout.alignment: Qt.AlignTop
                        Rectangle {
                            anchors.fill: parent
                            radius: width / 2
                            color: root.profile ? root.profile.tint : root.theme.surface3
                            visible: !root.profile || !root.profile.photo || profileAvatar.status !== Image.Ready
                            Text {
                                anchors.centerIn: parent
                                visible: !root.profile || !root.profile.photo || profileAvatar.status !== Image.Ready
                                text: root.profile ? root.profile.initials : "?"
                                color: "white"
                                font.pixelSize: 22
                                font.weight: Font.DemiBold
                            }
                        }
                        Image {
                            id: profileAvatar
                            anchors.fill: parent
                            visible: !!root.profile && !!root.profile.photo
                            source: visible ? Qt.resolvedUrl(root.profile.photo) : ""
                            sourceSize.width: 176
                            sourceSize.height: 176
                            fillMode: Image.PreserveAspectCrop
                            asynchronous: true
                            layer.enabled: visible
                            layer.smooth: true
                            layer.textureSize: Qt.size(Math.ceil(width * Screen.devicePixelRatio), Math.ceil(height * Screen.devicePixelRatio))
                            layer.samplerName: "source"
                            layer.effect: CircularAvatarEffect {}
                        }
                        Rectangle {
                            visible: !!root.profile && !!root.profile.presence
                            width: root.theme.chatPresenceProfileBadgeSize + root.theme.chatPresenceBadgeBorderWidth * 2
                            height: width; radius: width / 2
                            anchors.right: parent.right; anchors.bottom: parent.bottom
                            color: root.theme.profileDialogBackground
                            PresenceBadge {
                                anchors.centerIn: parent
                                theme: root.theme
                                presence: root.profile ? root.profile.presence : "unknown"
                                diameter: root.theme.chatPresenceProfileBadgeSize
                                ringColor: root.theme.profileDialogBackground
                            }
                        }
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.minimumWidth: 0
                        Layout.alignment: Qt.AlignTop
                        spacing: 0
                        Item { Layout.preferredHeight: 2 }
                        Text {
                            Layout.fillWidth: true
                            text: root.profile ? root.profile.displayName : root.tr("profile-hover.unknownUser", "Pessoa desconhecida")
                            color: root.theme.appText
                            font.family: root.theme.chatFontFamily
                            font.pixelSize: 22
                            font.weight: Font.Bold
                            elide: Text.ElideRight
                        }
                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 8
                            text: root.profile ? (root.profile.department || root.profile.jobTitle || "") : ""
                            color: root.theme.muted
                            font.family: root.theme.chatFontFamily
                            font.pixelSize: 14
                            elide: Text.ElideRight
                        }
                        RowLayout {
                            Layout.topMargin: 8
                            spacing: 12
                            Repeater {
                                model: [
                                    { key: "profile-hover.chat", fallback: "Conversar", icon: "ChatRegular", action: "chat" },
                                    { key: "profile-hover.org", fallback: "Organograma", icon: "OrganizationRegular", action: "organization" },
                                    { key: "profile-hover.videoUnavailable", fallback: "Chamada de vídeo indisponível", icon: "VideoRegular", action: "disabled" },
                                    { key: "profile-hover.audioUnavailable", fallback: "Chamada de áudio indisponível", icon: "CallRegular", action: "disabled" },
                                    { key: "profile-hover.linkedin", fallback: "LinkedIn indisponível", icon: "", action: "linkedin" }
                                ]
                                delegate: ToolButton {
                                    id: profileActionButton
                                    required property var modelData
                                    Layout.preferredWidth: 28
                                    Layout.preferredHeight: 28
                                    enabled: modelData.action === "chat" || modelData.action === "organization"
                                    opacity: enabled ? 1 : 0.6
                                    padding: 0
                                    background: Rectangle { radius: 3; color: profileActionButton.hovered && profileActionButton.enabled ? root.theme.surface2 : "transparent" }
                                    contentItem: Item {
                                        FluentIcon {
                                            anchors.centerIn: parent
                                            visible: modelData.action !== "linkedin"
                                            name: modelData.icon
                                            tone: root.theme.dark ? "muted" : "light"
                                            iconSize: 16
                                        }
                                        Rectangle {
                                            anchors.centerIn: parent
                                            visible: modelData.action === "linkedin"
                                            width: 14; height: 14; radius: 1
                                            color: root.theme.linkedinBrand
                                            Text { anchors.centerIn: parent; text: "in"; color: "white"; font.pixelSize: 9; font.bold: true }
                                        }
                                    }
                                    ToolTip.text: root.tr(modelData.key, modelData.fallback)
                                    ToolTip.visible: hovered
                                    onClicked: {
                                        if (modelData.action === "chat") root.openChatAction()
                                        else if (modelData.action === "organization") root.selectView("organization")
                                    }
                                }
                            }
                        }
                    }
                }

                ToolButton {
                    id: closeButton
                    anchors.top: parent.top
                    anchors.right: parent.right
                    anchors.topMargin: 12
                    anchors.rightMargin: 12
                    width: 28; height: 28
                    padding: 0
                    background: Rectangle { radius: 4; color: closeButton.hovered ? root.theme.surface2 : "transparent" }
                    contentItem: FluentIcon { anchors.centerIn: parent; name: "DismissRegular"; tone: root.theme.dark ? "muted" : "light"; iconSize: 16 }
                    ToolTip.text: root.tr("profile-hover.close", "Fechar")
                    ToolTip.visible: hovered
                    onClicked: root.close()
                }
                Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom; height: 1; color: root.theme.line }
            }

            Row {
                Layout.fillWidth: true
                Layout.preferredHeight: 45
                Layout.leftMargin: 24
                spacing: 24
                Repeater {
                    model: [
                        { id: "overview", label: root.tr("profile-hover.overview", "Visão geral") },
                        { id: "profile", label: root.tr("profile-hover.profile", "Perfil") }
                    ]
                    delegate: Item {
                        required property var modelData
                        width: tabLabel.implicitWidth + 8
                        height: 45
                        Text {
                            id: tabLabel
                            anchors.centerIn: parent
                            text: modelData.label
                            color: !root.organizationOpen && root.activeTab === modelData.id ? root.theme.brandBright : root.theme.appText
                            font.family: root.theme.chatFontFamily
                            font.pixelSize: 15
                            font.weight: Font.Medium
                        }
                        Rectangle {
                            visible: !root.organizationOpen && root.activeTab === modelData.id
                            anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom
                            height: 2; radius: 1; color: root.theme.brandBright
                        }
                        MouseArea {
                            anchors.fill: parent
                            cursorShape: Qt.PointingHandCursor
                            onClicked: { root.activeTab = modelData.id; root.organizationOpen = false }
                        }
                    }
                }
            }
            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.theme.line }

            ScrollView {
                id: profileBody
                Layout.fillWidth: true
                Layout.fillHeight: true
                clip: true
                contentWidth: availableWidth
                ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded; width: 6 }

                ColumnLayout {
                    x: 24
                    width: Math.max(0, profileBody.availableWidth - 48)
                    spacing: 20

                    RowLayout {
                        visible: !!root.profileIssue
                        Layout.fillWidth: true
                        spacing: 12
                        Text {
                            Layout.fillWidth: true
                            text: root.profileIssue
                            color: root.theme.danger
                            font.pixelSize: 13
                            wrapMode: Text.Wrap
                        }
                        Button {
                            visible: !!root.profileIssue
                            text: root.tr("profile-hover.retry", "Tentar novamente")
                            onClicked: root.retryRequested()
                        }
                    }

                    ColumnLayout {
                        visible: root.organizationOpen
                        Layout.fillWidth: true
                        spacing: 12
                        RowLayout {
                            Layout.fillWidth: true
                            Text { text: root.tr("profile-hover.orgChart", "Organograma"); color: root.theme.appText; font.pixelSize: 16; font.weight: Font.DemiBold; Layout.fillWidth: true }
                            Button { text: root.tr("profile-hover.backToProfile", "Voltar ao perfil"); flat: true; onClicked: root.organizationOpen = false }
                        }
                        Text { Layout.fillWidth: true; text: root.tr("profile-hover.noOrg", "O Teams não disponibilizou informações de organograma para esta pessoa."); color: root.theme.muted; font.pixelSize: 14; wrapMode: Text.Wrap }
                    }

                    ColumnLayout {
                        visible: !root.organizationOpen && root.activeTab === "overview"
                        Layout.fillWidth: true
                        spacing: 20

                        Rectangle {
                            Layout.fillWidth: true
                            implicitHeight: presenceContent.implicitHeight + 24
                            radius: 6
                            color: "transparent"
                            border.color: root.theme.line
                            RowLayout {
                                id: presenceContent
                                anchors.fill: parent
                                anchors.leftMargin: 12; anchors.rightMargin: 12
                                anchors.topMargin: 12; anchors.bottomMargin: 12
                                spacing: 12
                                Item {
                                    Layout.preferredWidth: 16; Layout.preferredHeight: 16
                                    PresenceBadge {
                                        anchors.fill: parent
                                        theme: root.theme
                                        presence: root.profile ? root.profile.presence : "unknown"
                                        diameter: 16
                                        ringColor: root.theme.surface1
                                    }
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 2
                                    Text { Layout.fillWidth: true; text: root.profile && root.profile.dialogPresenceText ? root.profile.dialogPresenceText : root.presenceLabel(); color: root.theme.appText; font.pixelSize: 14; font.weight: Font.DemiBold; wrapMode: Text.Wrap }
                                    Text { Layout.fillWidth: true; text: root.tr("profile-hover.currentPresence", "Presença atual do Teams"); color: root.theme.muted; font.pixelSize: 12; wrapMode: Text.Wrap }
                                }
                            }
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 16
                            Text { text: root.tr("profile-hover.contactTitle", "Informações de contato"); color: root.theme.appText; font.pixelSize: 16; font.weight: Font.DemiBold }
                            GridLayout {
                                Layout.fillWidth: true
                                columns: profileBody.availableWidth < 600 ? 1 : 3
                                columnSpacing: 24
                                rowSpacing: 20
                                Repeater {
                                    model: [
                                        { label: root.tr("profile-hover.email", "Email"), value: root.profile ? root.contactValue(root.profile.email) : root.tr("profile-hover.noContactData", "Não informado"), icon: "MailRegular", link: true },
                                        { label: root.tr("profile-hover.chat", "Conversar"), value: root.profile ? root.contactValue(root.profile.userPrincipalName || root.profile.email) : root.tr("profile-hover.noContactData", "Não informado"), icon: "ChatRegular", link: false },
                                        { label: root.tr("profile-hover.department", "Departamento"), value: root.profile ? root.contactValue(root.profile.department) : root.tr("profile-hover.noContactData", "Não informado"), icon: "BriefcaseRegular", link: false }
                                    ]
                                    delegate: RowLayout {
                                        required property var modelData
                                        Layout.fillWidth: true
                                        Layout.minimumWidth: 0
                                        Layout.alignment: Qt.AlignTop
                                        spacing: 16
                                        FluentIcon { Layout.topMargin: 4; name: modelData.icon; tone: root.theme.dark ? "muted" : "light"; iconSize: 16 }
                                        ColumnLayout {
                                            Layout.fillWidth: true
                                            Layout.minimumWidth: 0
                                            spacing: 2
                                            Text { Layout.fillWidth: true; text: modelData.label; color: root.theme.muted; font.pixelSize: 12 }
                                            Text { Layout.fillWidth: true; text: modelData.value; color: modelData.link ? root.theme.linkColor : root.theme.appText; font.pixelSize: 14; wrapMode: Text.WrapAnywhere }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    ColumnLayout {
                        visible: !root.organizationOpen && root.activeTab === "profile"
                        Layout.fillWidth: true
                        spacing: 16
                        Text { text: root.tr("profile-hover.profile", "Perfil"); color: root.theme.appText; font.pixelSize: 16; font.weight: Font.DemiBold }
                        GridLayout {
                            Layout.fillWidth: true
                            columns: width < 520 ? 1 : 2
                            columnSpacing: 32
                            rowSpacing: 24
                            Repeater {
                                model: [
                                    { label: root.tr("profile-hover.jobTitle", "Cargo"), value: root.profile ? root.contactValue(root.profile.jobTitle) : root.tr("profile-hover.noContactData", "Não informado"), icon: "BriefcaseRegular" },
                                    { label: root.tr("profile-hover.department", "Departamento"), value: root.profile ? root.contactValue(root.profile.department) : root.tr("profile-hover.noContactData", "Não informado"), icon: "BriefcaseRegular" },
                                    { label: root.tr("profile-hover.email", "Email"), value: root.profile ? root.contactValue(root.profile.email) : root.tr("profile-hover.noContactData", "Não informado"), icon: "MailRegular" }
                                ]
                                delegate: RowLayout {
                                    required property var modelData
                                    Layout.fillWidth: true
                                    Layout.minimumWidth: 0
                                    Layout.alignment: Qt.AlignTop
                                    spacing: 16
                                    FluentIcon { Layout.topMargin: 4; name: modelData.icon; tone: root.theme.dark ? "muted" : "light"; iconSize: 16 }
                                    ColumnLayout {
                                        Layout.fillWidth: true
                                        Layout.minimumWidth: 0
                                        spacing: 2
                                        Text { Layout.fillWidth: true; text: modelData.label; color: root.theme.muted; font.pixelSize: 12 }
                                        Text { Layout.fillWidth: true; text: modelData.value; color: root.theme.appText; font.pixelSize: 14; wrapMode: Text.WrapAnywhere }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
