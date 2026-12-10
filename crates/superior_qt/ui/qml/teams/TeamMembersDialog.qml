import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Dialog {
    id: root

    required property var app
    required property var theme
    required property var catalog
    required property var members
    required property var directoryPeople
    required property string teamName
    required property int memberCount
    required property bool archived
    property string mode: "team"
    property string channelName: ""
    property string membershipType: "standard"
    property string memberQuery: ""
    property string directoryQuery: ""
    property string removeTarget: ""
    property string ownerTarget: ""
    property string guestInviteTarget: ""
    property string localNotice: ""
    property bool showLinkedTeams: false

    signal addRequested(var person)
    signal inviteRequested(string email)

    function tr(key, fallback) { return root.catalog[key] || fallback }
    function localText(pt, en, es, fr) {
        const language = root.app.currentLocale().split("-")[0]
        if (language === "en") return en
        if (language === "es") return es
        if (language === "fr") return fr
        return pt
    }
    function canManage() { return root.mode === "team" ? !root.archived : root.membershipType !== "standard" && !root.archived }
    function allowManualUpn() { return root.mode === "team" || root.membershipType === "shared" }
    function dialogTitle() { return root.mode === "team" ? root.tr("team-members.teamMembers", "Membros da equipe") : root.tr("team-members.channelMembers", "Membros do canal") }
    function dialogSubtitle() { return root.mode === "team" ? root.teamName : root.channelName }
    function inScope(member) {
        if (member.teamName !== root.teamName) return false
        if (root.mode === "team" || root.membershipType === "standard") return true
        return member.channelName === root.channelName
    }
    function memberMatches(member) {
        const query = root.memberQuery.trim().toLocaleLowerCase()
        return inScope(member) && (!query.length || member.displayName.toLocaleLowerCase().includes(query))
    }
    function visibleMemberCount() {
        let count = 0
        for (let i = 0; i < root.members.count; ++i) if (memberMatches(root.members.get(i))) ++count
        return count
    }
    function alreadyMember(displayName) {
        for (let i = 0; i < root.members.count; ++i) {
            const item = root.members.get(i)
            if (inScope(item) && item.displayName.toLocaleLowerCase() === displayName.toLocaleLowerCase()) return true
        }
        return false
    }
    function roleLabel(role) {
        if (role === "Proprietário" || role === "owner") return root.tr("team-members.owner", "Proprietário")
        if (role === "Guest" || role === "guest") return root.tr("team-members.guestRole", "Convidado")
        return root.tr("team-members.memberRole", "Membro")
    }
    function addPerson(person) {
        if (!person || alreadyMember(person.displayName)) {
            root.localNotice = root.tr("team-members.alreadyMember", "Já é membro")
            return
        }
        if (root.mode === "team") root.addRequested(person)
        else root.members.append({ teamName: root.teamName, channelName: root.channelName, displayName: person.displayName, role: "Membro", initials: person.initials, tint: person.tint })
        root.directoryQuery = ""
        root.localNotice = ""
    }
    function addManualUpn() {
        const upn = root.directoryQuery.trim()
        if (!/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(upn)) return
        const displayName = upn.split("@")[0]
        addPerson({ displayName: displayName, initials: displayName.split(/[._-]/).map((part) => part[0]).slice(0, 2).join("").toUpperCase(), tint: "#7772b4" })
        root.localNotice = root.localText("Adicionado à demonstração local.", "Added to the local demo.", "Añadido a la demostración local.", "Ajouté à la démo locale.")
    }
    function inviteGuest() {
        if (!root.directoryQuery.includes("@")) return
        const email = root.directoryQuery.trim()
        root.inviteRequested(email)
        root.directoryQuery = ""
        root.guestInviteTarget = ""
        root.localNotice = root.localText("Convite simulado localmente.", "Invite simulated locally.", "Invitación simulada localmente.", "Invitation simulée localement.")
    }
    function removeMemberAt(index) {
        root.members.remove(index)
        root.removeTarget = ""
        root.localNotice = root.localText("Acesso removido nesta demonstração.", "Access removed in this demo.", "Acceso eliminado en esta demostración.", "Accès supprimé dans cette démo.")
    }
    function promoteMemberAt(index) {
        for (let i = 0; i < root.members.count; ++i) {
            const item = root.members.get(i)
            if (inScope(item) && (item.role === "Proprietário" || item.role === "owner")) root.members.setProperty(i, "role", "Membro")
        }
        root.members.setProperty(index, "role", "Proprietário")
        root.ownerTarget = ""
        root.localNotice = root.localText("Proprietário atualizado nesta demonstração local.", "Owner updated in the local demo.", "Propietario actualizado en la demostración local.", "Propriétaire mis à jour dans la démo locale.")
    }
    function closeAndReset() {
        root.memberQuery = ""
        root.directoryQuery = ""
        root.removeTarget = ""
        root.ownerTarget = ""
        root.guestInviteTarget = ""
        root.localNotice = ""
        root.close()
    }

    title: dialogTitle()
    modal: true
    standardButtons: Dialog.NoButton
    anchors.centerIn: parent
    width: 540
    height: 640

    contentItem: ColumnLayout {
        spacing: 0
        RowLayout {
            Layout.fillWidth: true; Layout.bottomMargin: 10; spacing: 10
            Rectangle { width: 36; height: 36; radius: 18; color: root.theme.brandWash; Text { anchors.centerIn: parent; text: "♙"; color: root.theme.brandBright; font.pixelSize: 16 } }
            ColumnLayout {
                Layout.fillWidth: true; spacing: 2
                Text { text: root.dialogTitle(); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
                Text { text: root.dialogSubtitle(); color: root.theme.muted; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
            }
            ToolButton { text: "×"; ToolTip.text: root.tr("team-members.close", "Fechar"); onClicked: root.closeAndReset() }
        }

        TextField {
            Layout.fillWidth: true
            Layout.bottomMargin: 9
            placeholderText: root.tr("team-members.searchMember", "Buscar membro")
            text: root.memberQuery
            onTextChanged: root.memberQuery = text
        }

        Text {
            visible: root.mode === "channel" && root.membershipType === "standard"
            Layout.fillWidth: true; Layout.bottomMargin: 8
            text: root.tr("team-members.standardNotice", "As pessoas deste canal padrão são os membros da equipe. Gerencie a participação pela lista de membros da equipe.")
            color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap
        }

        Rectangle {
            visible: root.mode === "channel" && root.membershipType === "shared"
            Layout.fillWidth: true; Layout.bottomMargin: 9
            implicitHeight: sharedInfo.implicitHeight + 16
            radius: 6; color: root.theme.surface0; border.color: root.theme.line
            ColumnLayout {
                id: sharedInfo
                anchors.fill: parent; anchors.margins: 8; spacing: 5
                RowLayout {
                    Layout.fillWidth: true
                    FluentIcon { name: "BuildingRegular"; tone: "muted"; iconSize: 13 }
                    Text { text: root.tr("team-members.linkedTeams", "Equipes vinculadas"); color: root.theme.appText; font.pixelSize: 10; font.weight: Font.DemiBold; Layout.fillWidth: true }
                    ToolButton { text: root.showLinkedTeams ? "⌄" : "›"; onClicked: root.showLinkedTeams = !root.showLinkedTeams }
                }
                Text { visible: root.showLinkedTeams; text: root.tr("team-members.noLinkedTeams", "Nenhuma equipe vinculada foi retornada."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
                Text { visible: root.showLinkedTeams; text: root.tr("team-members.sharedAccessNote", "O acesso por equipes vinculadas pode permanecer após remover uma associação direta."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
            }
        }

        Rectangle {
            visible: root.canManage()
            Layout.fillWidth: true; Layout.bottomMargin: 9
            implicitHeight: managementColumn.implicitHeight + 18
            radius: 6; color: root.theme.surface0; border.color: root.theme.line
            ColumnLayout {
                id: managementColumn
                anchors.fill: parent; anchors.margins: 9; spacing: 7
                Text { text: root.mode === "team" ? root.tr("team-members.addToTeam", "Adicionar à equipe") : root.tr("team-members.addToChannel", "Adicionar ao canal"); color: root.theme.appText; font.pixelSize: 10; font.weight: Font.DemiBold }
                TextField {
                    Layout.fillWidth: true
                    placeholderText: root.mode === "team" ? root.tr("team-members.searchTeam", "Buscar pessoas para adicionar à equipe") : root.tr("team-members.searchChannel", "Buscar pessoas para adicionar ao canal")
                    text: root.directoryQuery
                    onTextChanged: { root.directoryQuery = text; root.guestInviteTarget = "" }
                }
                ListView {
                    visible: root.directoryQuery.trim().length >= 2
                    Layout.fillWidth: true
                    Layout.preferredHeight: Math.min(contentHeight, 100)
                    clip: true; spacing: 1
                    model: root.directoryPeople
                    delegate: RowLayout {
                        required property string displayName
                        required property string initials
                        required property string tint
                        property bool matches: displayName.toLocaleLowerCase().includes(root.directoryQuery.trim().toLocaleLowerCase())
                        visible: matches; height: matches ? 29 : 0; width: ListView.view.width; spacing: 5
                        Text { text: displayName; color: root.theme.appText; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                        Button {
                            text: root.alreadyMember(displayName) ? root.tr("team-members.alreadyMember", "Já é membro") : root.tr("team-members.add", "Adicionar")
                            enabled: !root.alreadyMember(displayName)
                            onClicked: root.addPerson({ displayName: displayName, initials: initials, tint: tint })
                        }
                    }
                }
                Text { visible: root.directoryQuery.trim().length >= 2 && root.directoryPeople.count === 0; text: root.tr("team-members.noPersonFound", "Nenhuma pessoa encontrada."); color: root.theme.muted; font.pixelSize: 9 }
                Text {
                    visible: root.allowManualUpn() && /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(root.directoryQuery.trim())
                    text: root.tr("team-members.manualTeam", "Adicionar um membro existente pelo UPN.")
                    color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true
                }
                RowLayout {
                    visible: root.allowManualUpn() && /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(root.directoryQuery.trim())
                    Layout.fillWidth: true; spacing: 5
                    Button { text: root.tr("team-members.addByUpn", "Adicionar pelo UPN"); onClicked: root.addManualUpn() }
                    Button { visible: root.mode === "team"; text: root.guestInviteTarget === root.directoryQuery ? root.tr("team-members.confirmInvite", "Confirmar convite") : root.tr("team-members.inviteExternal", "Convidar pessoa externa"); onClicked: root.guestInviteTarget === root.directoryQuery ? root.inviteGuest() : root.guestInviteTarget = root.directoryQuery }
                }
                Text { visible: root.guestInviteTarget.length > 0; text: root.tr("team-members.inviteWarning", "Um convite será simulado para {email}.").replace("{email}", root.guestInviteTarget); color: root.theme.warning; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
                Text { text: root.tr("team-members.memberPermissionNote", "As permissões para gerenciar membros e papéis dependem do consentimento do administrador."); color: root.theme.muted; font.pixelSize: 8; wrapMode: Text.Wrap; Layout.fillWidth: true }
                Text { visible: root.mode === "channel" && root.membershipType === "shared"; text: root.tr("team-members.manualChannel", "Adicionar ao canal compartilhado pelo UPN, inclusive de outro tenant."); color: root.theme.muted; font.pixelSize: 8; wrapMode: Text.Wrap; Layout.fillWidth: true }
            }
        }

        ListView {
            Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 1
            model: root.members
            delegate: RowLayout {
                required property int index
                required property string teamName
                required property string displayName
                required property string role
                required property string initials
                required property string tint
                property bool belongs: index >= 0 && root.inScope(root.members.get(index))
                property bool matches: belongs && (!root.memberQuery.trim().length || displayName.toLocaleLowerCase().includes(root.memberQuery.trim().toLocaleLowerCase()))
                visible: matches; height: matches ? 46 : 0; width: ListView.view.width; spacing: 7
                Rectangle { width: 32; height: 32; radius: 16; color: tint; Text { anchors.centerIn: parent; text: initials; color: "white"; font.pixelSize: 9; font.bold: true } }
                ColumnLayout {
                    Layout.fillWidth: true; spacing: 1
                    Text { text: displayName; color: root.theme.appText; font.pixelSize: 9; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                    Text { text: root.roleLabel(role); color: root.theme.muted; font.pixelSize: 8 }
                }
                RowLayout {
                    spacing: 3
                    ToolButton {
                        visible: root.canManage() && role !== "Proprietário" && role !== "owner"
                        icon.source: "../assets/fluent/" + (root.ownerTarget === displayName ? "CheckmarkRegular-brand.svg" : "PeopleTeamRegular-muted.svg")
                        icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly
                        ToolTip.text: root.tr("team-members.makeOwner", "Tornar {name} proprietário").replace("{name}", displayName)
                        onClicked: { if (root.ownerTarget === displayName) root.promoteMemberAt(index); else { root.ownerTarget = displayName; root.removeTarget = "" } }
                    }
                    ToolButton {
                        visible: root.canManage() && role !== "Proprietário" && role !== "owner"
                        icon.source: "../assets/fluent/" + (root.removeTarget === displayName ? "CheckmarkRegular-brand.svg" : "PersonSubtractRegular-muted.svg")
                        icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly
                        ToolTip.text: root.tr("team-members.removeMember", "Remover {name} {scope}").replace("{name}", displayName).replace("{scope}", root.mode === "team" ? root.tr("team-members.teamScope", "da equipe") : root.tr("team-members.channelScope", "do canal"))
                        onClicked: { if (root.removeTarget === displayName) root.removeMemberAt(index); else { root.removeTarget = displayName; root.ownerTarget = "" } }
                    }
                    ToolButton { visible: root.removeTarget === displayName || root.ownerTarget === displayName; text: root.tr("team-members.cancel", "Cancelar"); onClicked: { root.removeTarget = ""; root.ownerTarget = "" } }
                }
            }
        }
        Text {
            visible: root.visibleMemberCount() === 0
            text: root.memberQuery.length ? root.tr("team-members.noMemberMatches", "Nenhum membro corresponde à busca.") : root.tr("team-members.noMembersReturned", "Nenhum membro foi retornado.")
            color: root.theme.muted; font.pixelSize: 9; horizontalAlignment: Text.AlignHCenter; Layout.fillWidth: true
        }
        RowLayout {
            Layout.fillWidth: true; Layout.topMargin: 6
            Text { text: root.visibleMemberCount() + " " + root.tr("team-members.membersLoaded", "membros"); color: root.theme.muted; font.pixelSize: 9; Layout.fillWidth: true }
            Button { text: root.tr("team-members.close", "Fechar"); onClicked: root.closeAndReset() }
        }
    }
}
