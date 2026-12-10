import QtQuick
import QtQuick.Controls
import QtQuick.Layouts

Dialog {
    id: root

    required property var theme
    required property var catalog
    required property var members
    required property string conversationTitle
    required property bool groupConversation
    required property string localeCode

    function localized(pt, en, es, fr) {
        const language = root.localeCode.split("-")[0]
        if (language === "en") return en
        if (language === "es") return es
        if (language === "fr") return fr
        return pt
    }
    function localizedLabel(value) {
        return String(value || "").replace(/⟪i18n:([^⟫]+)⟫/g, function(token, key) {
            return root.catalog[key] || token
        })
    }

    title: root.catalog["chat-members.participants"] || "Participantes"
    modal: true
    standardButtons: Dialog.Close
    anchors.centerIn: parent
    width: 420

    contentItem: ColumnLayout {
        spacing: 10
        Text {
            text: root.conversationTitle + " · " + root.members.count + " " + (root.catalog["chat-members.participantsCount"] || root.localized("participantes", "participants", "participantes", "participants"))
            color: root.theme.muted
            font.pixelSize: 10
            elide: Text.ElideRight
            Layout.fillWidth: true
        }
        ListView {
            Layout.fillWidth: true
            Layout.preferredHeight: Math.min(contentHeight, 280)
            clip: true
            spacing: 3
            model: root.members
            delegate: RowLayout {
                required property int index
                required property string displayName
                required property string role
                required property string initials
                required property string tint
                width: ListView.view.width
                height: 45
                spacing: 9
                Rectangle {
                    width: 32; height: 32; radius: 16; color: tint
                    Text { anchors.centerIn: parent; text: initials; color: "white"; font.pixelSize: 9; font.bold: true }
                }
                ColumnLayout {
                    Layout.fillWidth: true; spacing: 2
                    Text { text: root.localizedLabel(displayName); color: root.theme.appText; font.pixelSize: 10; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                    Text { text: root.localizedLabel(role); color: root.theme.muted; font.pixelSize: 9 }
                }
                ToolButton {
                    visible: root.groupConversation
                    text: "−"
                    ToolTip.text: (root.catalog["chat-members.removeFromGroup"] || root.localized("Remover {name} do grupo", "Remove {name} from the group", "Quitar a {name} del grupo", "Retirer {name} du groupe")).replace("{name}", displayName)
                    ToolTip.visible: hovered
                    onClicked: root.members.remove(index)
                }
            }
        }
        RowLayout {
            visible: root.groupConversation
            Layout.fillWidth: true
            spacing: 7
            TextField {
                id: addMemberName
                Layout.fillWidth: true
                placeholderText: root.catalog["chat-members.searchPlaceholder"] || root.localized("Buscar por nome ou e-mail", "Search by name or email", "Buscar por nombre o correo electrónico", "Rechercher par nom ou adresse e-mail")
                font.pixelSize: 10
            }
            Button {
                text: root.catalog["chat-members.addParticipant"] || "Adicionar"
                enabled: addMemberName.text.trim().length > 0
                onClicked: {
                    const name = addMemberName.text.trim()
                    root.members.append({ displayName: name, role: root.catalog["chat-members.participant"] || root.localized("Participante", "Participant", "Participante", "Participant"), initials: name.split(/\\s+/).map((part) => part[0]).slice(0, 2).join("").toUpperCase(), tint: "#7772b4" })
                    addMemberName.clear()
                }
            }
        }
        Text {
            visible: !root.groupConversation
            text: root.localized("A lista de participantes desta conversa é somente leitura.", "This conversation's participant list is read-only.", "La lista de participantes de esta conversación es de solo lectura.", "La liste des participants de cette conversation est en lecture seule.")
            color: root.theme.muted
            font.pixelSize: 9
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
    }
}
