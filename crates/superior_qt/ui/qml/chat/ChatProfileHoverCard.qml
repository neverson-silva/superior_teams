import QtQuick
import QtQuick.Effects
import QtQuick.Controls
import QtQuick.Layouts
import ".."

Popup {
    id: root
    required property var theme
    required property var catalog
    property var profile: null
    property string quickMessageStatus: ""
    property bool organizationView: false
    property bool moreDetailsVisible: false
    readonly property bool hovered: cardHover.hovered

    signal conversationRequested(string chatTitle)
    signal profileDetailsRequested(var profile, string view)
    signal dismissRequested()

    width: 340
    height: 447
    padding: 0
    modal: false
    focus: false
    closePolicy: Popup.CloseOnPressOutside | Popup.CloseOnEscape

    function tr(key, fallback) {
        return catalog && catalog[key] ? catalog[key] : fallback
    }
    function presenceLabel() {
        if (!profile) return tr("profile-hover.presenceUnavailable", "Presença indisponível")
        const key = profile.presence === "online" ? "online"
            : profile.presence === "busy" ? "busy"
            : profile.presence === "dnd" ? "dnd"
            : profile.presence === "away" ? "away" : "offline"
        const statusKey = "presence.status." + key
        return catalog && catalog[statusKey] ? catalog[statusKey] : key
    }
    function iconTone() { return theme.highContrast ? "brand" : theme.dark ? "muted" : "light" }
    function openProfileDetails(view) {
        const person = profile
        close()
        profileDetailsRequested(person, view)
    }

    background: Rectangle {
        radius: 6
        color: root.theme.profileDialogBackground
        border.width: 1
        border.color: root.theme.profileDialogBorder
        layer.enabled: true
        layer.effect: MultiEffect {
            shadowEnabled: true
            shadowColor: root.theme.profileDialogShadow
            shadowBlur: root.theme.profileDialogShadowBlur
            shadowVerticalOffset: root.theme.profileDialogShadowOffset
            autoPaddingEnabled: true
        }
        HoverHandler { id: cardHover }
    }
    enter: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 250; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.2, 0.65, 0.3, 1] }
            NumberAnimation { target: cardOffset; property: "y"; from: 12; to: 0; duration: 250; easing.type: Easing.BezierSpline; easing.bezierCurve: [0.2, 0.65, 0.3, 1] }
        }
    }
    exit: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 1; to: 0; duration: 130; easing.type: Easing.InQuad }
            NumberAnimation { target: cardOffset; property: "y"; from: 0; to: 3; duration: 130; easing.type: Easing.InQuad }
        }
    }
    onClosed: {
        quickMessage.clear()
        quickMessageStatus = ""
        organizationView = false
        moreDetailsVisible = false
        dismissRequested()
    }

    contentItem: ColumnLayout {
        transform: Translate { id: cardOffset; y: 0 }
        spacing: 0

        Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 151
            color: "transparent"
            border.width: 0

            ColumnLayout {
                anchors.fill: parent
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 88
                    Layout.leftMargin: 24
                    Layout.rightMargin: 16
                    Layout.topMargin: 12
                    spacing: 20

                    Item {
                        Layout.preferredWidth: 72
                        Layout.preferredHeight: 72
                        Rectangle {
                            anchors.fill: parent
                            radius: width / 2
                            color: root.profile ? root.profile.tint : root.theme.surface3
                            visible: !root.profile || !root.profile.photo || avatarImage.status !== Image.Ready
                            Text {
                                anchors.centerIn: parent
                                visible: !root.profile || !root.profile.photo || avatarImage.status !== Image.Ready
                                text: root.profile ? root.profile.initials : ""
                                color: "white"
                                font.pixelSize: 20
                                font.weight: Font.DemiBold
                            }
                        }
                        Image {
                            id: avatarImage
                            anchors.fill: parent
                            visible: !!root.profile && !!root.profile.photo
                            source: visible ? Qt.resolvedUrl(root.profile.photo) : ""
                            sourceSize.width: 144
                            sourceSize.height: 144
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
                        spacing: 4
                        Text {
                            Layout.fillWidth: true
                            text: root.profile ? root.profile.displayName : ""
                            color: root.theme.chatRowUnread
                            font.pixelSize: 14
                            font.weight: Font.DemiBold
                            elide: Text.ElideRight
                            ToolTip.text: text
                            ToolTip.visible: nameHover.hovered
                            HoverHandler { id: nameHover }
                        }
                        Text {
                            Layout.fillWidth: true
                            text: root.profile ? (root.profile.department || root.profile.jobTitle) : ""
                            color: root.theme.muted
                            font.pixelSize: 12
                            elide: Text.ElideRight
                        }
                    }
                }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 45
                    Layout.leftMargin: 24
                    Layout.rightMargin: 16
                    spacing: 6
                    Repeater {
                        model: [
                            { key: "profile-hover.chat", fallback: "Conversar", icon: "ChatRegular", action: "chat" },
                            { key: "profile-hover.org", fallback: "Ver perfil e organograma", icon: "OrganizationRegular", action: "org" },
                            { key: "profile-hover.videoUnavailable", fallback: "Chamada de vídeo indisponível", icon: "VideoRegular", action: "disabled" },
                            { key: "profile-hover.audioUnavailable", fallback: "Chamada de áudio indisponível", icon: "CallRegular", action: "disabled" },
                            { key: "profile-hover.linkedin", fallback: "LinkedIn indisponível", icon: "", action: "linkedin" }
                        ]
                        delegate: ToolButton {
                            required property var modelData
                            Layout.preferredWidth: 32
                            Layout.preferredHeight: 32
                            enabled: modelData.action === "chat" || modelData.action === "org"
                            opacity: enabled ? 1 : 0.55
                            background: Rectangle {
                                radius: 3
                                color: parent.hovered && parent.enabled ? root.theme.brandWash : "transparent"
                            }
                            contentItem: Item {
                                FluentIcon {
                                    anchors.centerIn: parent
                                    visible: modelData.action !== "linkedin"
                                    name: modelData.icon
                                    tone: root.iconTone()
                                    iconSize: 17
                                }
                                Rectangle {
                                    anchors.centerIn: parent
                                    visible: modelData.action === "linkedin"
                                    width: 16; height: 16; radius: 2
                                    color: root.theme.linkedinBrand
                                    Text { anchors.centerIn: parent; text: "in"; color: "white"; font.pixelSize: 10; font.bold: true }
                                }
                            }
                            ToolTip.text: root.tr(modelData.key, modelData.fallback)
                            ToolTip.visible: hovered
                            onClicked: {
                                if (modelData.action === "chat" && root.profile) root.conversationRequested(root.profile.chatTitle)
                                else if (modelData.action === "org") root.openProfileDetails("organization")
                            }
                        }
                    }
                }
            }
            Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom; height: 1; color: root.theme.line }
        }

        ScrollView {
            id: body
            Layout.fillWidth: true
            Layout.fillHeight: true
            clip: true
            contentWidth: availableWidth
            ScrollBar.vertical: ScrollBar { policy: ScrollBar.AsNeeded; width: 6 }

            Column {
                width: body.availableWidth - 28
                x: 14
                spacing: 0

                // React's profile card body uses p-3.5 before its quick message form.
                Item { width: 1; height: 14 }

                Column {
                    visible: root.organizationView
                    width: parent.width
                    spacing: 10
                    Button {
                        flat: true
                        text: "‹ " + root.tr("profile-hover.backToProfile", "Voltar ao perfil")
                        contentItem: Text { text: parent.text; color: root.theme.brandBright; font.pixelSize: 11 }
                        background: Item {}
                        onClicked: root.organizationView = false
                    }
                    Text { text: root.tr("profile-hover.orgChart", "Organograma"); color: root.theme.chatRowUnread; font.pixelSize: 14; font.weight: Font.DemiBold }
                    Rectangle {
                        width: parent.width
                        height: 54
                        radius: 4
                        color: root.theme.surface2
                        RowLayout {
                            anchors.fill: parent
                            anchors.leftMargin: 10
                            spacing: 9
                            Rectangle {
                                width: 34; height: 34; radius: 17
                                color: root.profile ? root.profile.tint : root.theme.surface3
                                Text { anchors.centerIn: parent; text: root.profile ? root.profile.initials : ""; color: "white"; font.pixelSize: 11; font.bold: true }
                            }
                            Column {
                                Layout.fillWidth: true
                                Text { text: root.profile ? root.profile.displayName : ""; color: root.theme.chatRowUnread; font.pixelSize: 11; font.weight: Font.DemiBold; width: parent.width; elide: Text.ElideRight }
                                Text { text: root.tr("profile-hover.thisPerson", "Esta pessoa"); color: root.theme.muted; font.pixelSize: 10 }
                            }
                        }
                    }
                    Text { width: parent.width; text: root.tr("profile-hover.noOrg", "O Teams não disponibilizou informações de organograma para esta pessoa."); color: root.theme.muted; font.pixelSize: 11; wrapMode: Text.Wrap }
                }

                RowLayout {
                    visible: !root.organizationView
                    width: parent.width
                    spacing: 8
                    TextField {
                        id: quickMessage
                        Layout.fillWidth: true
                        Layout.preferredHeight: 32
                        placeholderText: root.tr("profile-hover.quickMessage", "Enviar uma mensagem rápida")
                        color: root.theme.appText
                        placeholderTextColor: root.theme.muted
                        font.pixelSize: 12
                        selectByMouse: true
                        onTextEdited: root.quickMessageStatus = ""
                        background: Rectangle { radius: 3; color: root.theme.profileQuickMessageBackground; border.color: root.theme.line }
                        Keys.onReturnPressed: root.sendQuickMessage()
                    }
                    ToolButton {
                        id: quickSendButton
                        Layout.preferredWidth: 32
                        Layout.preferredHeight: 32
                        enabled: quickMessage.text.trim().length > 0
                        background: Item {}
                        contentItem: FluentIcon { anchors.centerIn: parent; name: "SendRegular"; tone: root.iconTone(); iconSize: 17 }
                        HoverHandler { cursorShape: quickSendButton.enabled ? Qt.PointingHandCursor : Qt.ArrowCursor }
                        ToolTip.text: root.tr("profile-hover.sendQuickMessage", "Enviar mensagem")
                        ToolTip.visible: hovered
                        onClicked: root.sendQuickMessage()
                    }
                }
                Text {
                    visible: !root.organizationView && root.quickMessageStatus.length > 0
                    width: parent.width
                    text: root.quickMessageStatus
                    color: root.theme.good
                    font.pixelSize: 10
                    topPadding: 5
                }
                Item { visible: !root.organizationView; width: 1; height: 12 }

                Rectangle {
                    visible: !root.organizationView
                    width: parent.width
                    implicitHeight: availabilityColumn.implicitHeight + 2
                    color: "transparent"
                    border.color: root.theme.chatRowHoverBorder
                    radius: 2
                    Column {
                        id: availabilityColumn
                        anchors.left: parent.left; anchors.right: parent.right
                        anchors.leftMargin: 10; anchors.rightMargin: 10
                        RowLayout {
                            width: parent.width
                            spacing: 10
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
                            Column {
                                Layout.fillWidth: true
                                topPadding: 10; bottomPadding: 10
                                spacing: 2
                                Text {
                                    text: root.profile && root.profile.presenceText ? root.profile.presenceText : root.presenceLabel()
                                    color: root.theme.chatRowUnread; font.pixelSize: 12; font.weight: Font.DemiBold
                                    wrapMode: Text.Wrap; width: parent.width
                                }
                                Text {
                                    visible: !!root.profile && !!root.profile.busyUntilText
                                    text: root.profile ? root.profile.busyUntilText : ""
                                    color: root.theme.muted; font.pixelSize: 12; wrapMode: Text.Wrap; width: parent.width
                                }
                                Text {
                                    visible: !!root.profile && !!root.profile.workingHoursText
                                    text: root.profile ? root.profile.workingHoursText : ""
                                    color: root.theme.muted; font.pixelSize: 12; wrapMode: Text.Wrap; width: parent.width
                                }
                                Text {
                                    visible: (!root.profile || (!root.profile.busyUntilText && !root.profile.workingHoursText)) && !!root.profile && root.profile.presence !== "offline"
                                    text: root.tr("profile-hover.currentPresence", "Presença atual do Teams")
                                    color: root.theme.muted; font.pixelSize: 12; wrapMode: Text.Wrap; width: parent.width
                                }
                            }
                        }
                        Rectangle { width: parent.width; height: 1; color: root.theme.line }
                        RowLayout {
                            width: parent.width
                            spacing: 10
                            FluentIcon { name: "ClockRegular"; tone: root.iconTone(); iconSize: 16 }
                            Text {
                                Layout.fillWidth: true
                                text: root.profile && root.profile.localTimeLabel
                                    ? root.profile.localTimeLabel
                                    : root.tr("profile-hover.localTime", "{time} · Seu horário local").replace("{time}", root.profile ? root.profile.localTime : "09:41")
                                color: root.theme.appText
                                font.pixelSize: 12
                                topPadding: 9; bottomPadding: 9
                            }
                        }
                    }
                }

                Item { visible: !root.organizationView; width: 1; height: 12 }
                Column {
                    visible: !root.organizationView
                    x: 6
                    width: parent.width - 12
                    spacing: 5
                    Button {
                        flat: true
                        text: root.tr("profile-hover.profile", "Perfil") + "  ›"
                        leftPadding: 0; rightPadding: 2; topPadding: 0; bottomPadding: 0
                        contentItem: Text { text: parent.text; color: root.theme.chatRowUnread; font.pixelSize: 12; font.weight: Font.DemiBold; verticalAlignment: Text.AlignVCenter }
                        background: Item {}
                        onClicked: root.openProfileDetails("profile")
                    }
                    RowLayout {
                        visible: !!root.profile && !!root.profile.email
                        width: parent.width - 12
                        spacing: 10
                        FluentIcon { name: "MailRegular"; tone: root.iconTone(); iconSize: 16 }
                        Text { Layout.fillWidth: true; text: root.profile ? root.profile.email : ""; color: root.theme.brandBright; font.pixelSize: 11; wrapMode: Text.WrapAnywhere }
                    }
                    RowLayout {
                        visible: !!root.profile && !!root.profile.department && !!root.profile.jobTitle && root.profile.department !== root.profile.jobTitle
                        width: parent.width - 12
                        spacing: 10
                        FluentIcon { name: "BriefcaseRegular"; tone: root.iconTone(); iconSize: 16 }
                        Text { Layout.fillWidth: true; text: root.profile ? root.profile.jobTitle : ""; color: root.theme.muted; font.pixelSize: 12; wrapMode: Text.Wrap }
                    }
                    Button {
                        flat: true
                        text: root.tr("profile-hover.showMore", "Mostrar mais")
                        contentItem: Text { text: parent.text; color: root.theme.brandBright; font.pixelSize: 12; font.weight: Font.Medium; verticalAlignment: Text.AlignVCenter }
                        background: Item {}
                        onClicked: root.openProfileDetails("overview")
                    }
                }
                Item { visible: !root.organizationView; width: 1; height: 12 }
                Rectangle { visible: !root.organizationView; width: parent.width; height: 1; color: root.theme.line }
                Item { visible: !root.organizationView; width: 1; height: 12 }
                RowLayout {
                    visible: !root.organizationView
                    x: 6
                    width: parent.width - 12
                    spacing: 8
                    Rectangle { Layout.preferredWidth: 16; Layout.preferredHeight: 16; radius: 2; color: root.theme.linkedinBrand; Text { anchors.centerIn: parent; text: "in"; color: "white"; font.pixelSize: 10; font.bold: true } }
                    Text { text: root.tr("profile-hover.linkedinTitle", "LinkedIn"); color: root.theme.chatRowUnread; font.pixelSize: 12; font.weight: Font.DemiBold }
                    Item { Layout.fillWidth: true }
                }
                Text { visible: !root.organizationView; x: 6; width: parent.width - 12; text: root.tr("profile-hover.notProvided", "Não informado"); color: root.theme.muted; font.pixelSize: 12; topPadding: 4; bottomPadding: 4 }
            }
        }
    }

    function sendQuickMessage() {
        if (!quickMessage.text.trim().length) return
        quickMessage.clear()
        quickMessageStatus = root.tr("profile-hover.quickMessageSent", "Mensagem enviada")
    }
}
