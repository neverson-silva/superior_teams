import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Dialog {
    id: root

    required property var app
    required property var theme
    required property var catalog
    required property var tags
    required property var tagMembers
    required property var teamMembers
    required property string teamName
    required property bool archived

    property string memberQuery: ""
    property var selectedUserNames: []
    property string pendingRemoveMember: ""
    property bool confirmDeleteTag: false

    function tr(key, fallback) { return root.catalog[key] || fallback }
    function localText(pt, en, es, fr) {
        const language = root.app.currentLocale().split("-")[0]
        if (language === "en") return en
        if (language === "es") return es
        if (language === "fr") return fr
        return pt
    }
    function selectedTagIndex() { return root.app.teamTagIndex(root.app.activeTeamTagId) }
    function teamTagCount() { let count = 0; for (let i = 0; i < root.tags.count; ++i) if (root.tags.get(i).teamName === root.teamName) ++count; return count }
    function visibleTeamMemberCount() {
        let count = 0
        const query = root.memberQuery.trim().toLocaleLowerCase()
        for (let i = 0; i < root.teamMembers.count; ++i) {
            const member = root.teamMembers.get(i)
            if (member.teamName === root.teamName && member.displayName.toLocaleLowerCase().includes(query)) ++count
        }
        return count
    }
    function selectedTag() { const index = selectedTagIndex(); return index >= 0 ? root.tags.get(index) : null }
    function selectedTagMembers() {
        const result = []
        for (let i = 0; i < root.tagMembers.count; ++i) {
            const member = root.tagMembers.get(i)
            if (member.tagId === root.app.activeTeamTagId) result.push({ index: i, displayName: member.displayName })
        }
        return result
    }
    function setSelected(name, enabled) {
        const next = root.selectedUserNames.slice()
        const index = next.indexOf(name)
        if (enabled && index < 0 && next.length < 25) next.push(name)
        if (!enabled && index >= 0) next.splice(index, 1)
        root.selectedUserNames = next
    }
    function createTag() {
        const name = newTagName.text.trim()
        if (!name || !root.selectedUserNames.length || root.archived) return
        for (let i = 0; i < root.tags.count; ++i) {
            const existing = root.tags.get(i)
            if (existing.teamName === root.teamName && existing.name.toLocaleLowerCase() === name.toLocaleLowerCase()) {
                root.app.settingsFeedback = root.localText("Já existe uma tag com esse nome.", "A tag with this name already exists.", "Ya existe una etiqueta con este nombre.", "Une étiquette portant ce nom existe déjà.")
                return
            }
        }
        const tagId = "tag-" + Date.now()
        root.tags.append({ tagId: tagId, teamName: root.teamName, name: name })
        for (const displayName of root.selectedUserNames)
            root.tagMembers.append({ tagId: tagId, teamName: root.teamName, displayName: displayName })
        root.app.activeTeamTagId = tagId
        root.selectedUserNames = []
        newTagName.clear()
        root.app.settingsFeedback = ""
    }
    function saveTagName() {
        const index = selectedTagIndex()
        if (index < 0 || root.archived || !editTagName.text.trim()) return
        const name = editTagName.text.trim()
        for (let i = 0; i < root.tags.count; ++i) {
            const existing = root.tags.get(i)
            if (i !== index && existing.teamName === root.teamName && existing.name.toLocaleLowerCase() === name.toLocaleLowerCase()) {
                root.app.settingsFeedback = root.localText("Já existe uma tag com esse nome.", "A tag with this name already exists.", "Ya existe una etiqueta con este nombre.", "Une étiquette portant ce nom existe déjà.")
                return
            }
        }
        root.tags.setProperty(index, "name", name)
        root.app.settingsFeedback = ""
    }
    function removeSelectedTag() {
        const index = selectedTagIndex()
        if (index < 0 || root.archived) return
        const removedId = root.app.activeTeamTagId
        for (let i = root.tagMembers.count - 1; i >= 0; --i)
            if (root.tagMembers.get(i).tagId === removedId) root.tagMembers.remove(i)
        root.tags.remove(index)
        root.app.activeTeamTagId = ""
        for (let i = 0; i < root.tags.count; ++i) {
            if (root.tags.get(i).teamName === root.teamName) { root.app.activeTeamTagId = root.tags.get(i).tagId; break }
        }
        root.confirmDeleteTag = false
    }
    function removeMemberAt(modelIndex) {
        if (selectedTagIndex() < 0 || root.archived) return
        root.tagMembers.remove(modelIndex)
        root.pendingRemoveMember = ""
    }
    function chooseInitialTag() {
        if (root.app.activeTeamTagId && selectedTagIndex() >= 0) return
        root.app.activeTeamTagId = ""
        for (let i = 0; i < root.tags.count; ++i) {
            if (root.tags.get(i).teamName === root.teamName) { root.app.activeTeamTagId = root.tags.get(i).tagId; return }
        }
    }

    title: tr("team-tags.title", "Tags da equipe")
    modal: true
    standardButtons: Dialog.Close
    anchors.centerIn: parent
    width: 760
    height: 620

    onOpened: {
        chooseInitialTag()
        root.selectedUserNames = []
        root.pendingRemoveMember = ""
        root.confirmDeleteTag = false
        root.memberQuery = ""
        root.app.settingsFeedback = ""
    }
    onClosed: {
        root.selectedUserNames = []
        root.pendingRemoveMember = ""
        root.confirmDeleteTag = false
    }

    contentItem: RowLayout {
        spacing: 16

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 0.95
            spacing: 8

            Text { text: root.teamName; color: root.theme.muted; font.pixelSize: 10; Layout.fillWidth: true; elide: Text.ElideRight }
            RowLayout {
                Layout.fillWidth: true
                Text { text: root.tr("team-tags.existing", "Tags existentes ({count})").replace("{count}", String(root.teamTagCount())); color: root.theme.appText; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.fillWidth: true }
                ToolButton {
                    text: "↻"
                    ToolTip.text: root.tr("team-tags.refreshAria", "Atualizar tags")
                    ToolTip.visible: hovered
                    onClicked: root.app.settingsFeedback = root.localText("As tags locais estão atualizadas.", "Local tags are up to date.", "Las etiquetas locales están actualizadas.", "Les étiquettes locales sont à jour.")
                }
            }

            ListView {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.min(contentHeight, 180)
                clip: true
                spacing: 3
                model: root.tags
                delegate: Rectangle {
                    required property string tagId
                    required property string teamName
                    required property string name
                    required property int index
                    property bool belongs: teamName === root.teamName
                    visible: belongs
                    height: belongs ? 40 : 0
                    width: ListView.view.width
                    radius: 5
                    color: tagId === root.app.activeTeamTagId ? root.theme.surface2 : "transparent"
                    RowLayout {
                        anchors.fill: parent; anchors.leftMargin: 8; anchors.rightMargin: 5; spacing: 7
                        FluentIcon { name: "TagRegular"; tone: "brand"; iconSize: 14 }
                        Button { Layout.fillWidth: true; text: name; flat: true; font.pixelSize: 10; palette.buttonText: root.theme.appText; onClicked: { root.app.activeTeamTagId = tagId; root.confirmDeleteTag = false; root.pendingRemoveMember = "" } }
                        Text { text: root.app.teamTagMemberCount(tagId); color: root.theme.muted; font.pixelSize: 9 }
                    }
                }
            }
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                radius: 6
                color: root.theme.surface1
                border.color: root.theme.line
                visible: root.selectedTagIndex() >= 0
                ColumnLayout {
                    anchors.fill: parent; anchors.margins: 11; spacing: 8
                    RowLayout {
                        Layout.fillWidth: true
                        TextField { id: editTagName; Layout.fillWidth: true; text: root.selectedTagIndex() >= 0 ? root.tags.get(root.selectedTagIndex()).name : ""; placeholderText: root.tr("team-tags.tagName", "Nome da tag"); maximumLength: 40; enabled: !root.archived }
                        Button { text: root.tr("team-tags.saveName", "Salvar nome"); enabled: !root.archived && editTagName.text.trim().length > 0; onClicked: root.saveTagName() }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        Text { text: root.tr("team-tags.tagMembers", "Membros da tag ({count})").replace("{count}", String(root.selectedTagMembers().length)); color: root.theme.appText; font.pixelSize: 10; font.weight: Font.DemiBold; Layout.fillWidth: true }
                        Button { text: root.tr("team-tags.deleteTag", "Excluir tag"); enabled: !root.archived; onClicked: root.confirmDeleteTag = true }
                    }
                    Text { visible: root.confirmDeleteTag; text: root.tr("team-tags.permanentDelete", "Exclusão permanente."); color: root.theme.danger; font.pixelSize: 9 }
                    RowLayout {
                        visible: root.confirmDeleteTag
                        Button { text: root.tr("team-tags.confirm", "Confirmar"); onClicked: root.removeSelectedTag() }
                        Button { text: root.tr("team-tags.cancel", "Cancelar"); onClicked: root.confirmDeleteTag = false }
                    }
                    ListView {
                        Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 2
                        model: root.tagMembers
                        delegate: RowLayout {
                            required property int index
                            required property string tagId
                            required property string displayName
                            property bool belongs: tagId === root.app.activeTeamTagId
                            visible: belongs; height: belongs ? 32 : 0; width: ListView.view.width; spacing: 6
                            Text { text: displayName; color: root.theme.appText; font.pixelSize: 10; Layout.fillWidth: true; elide: Text.ElideRight }
                            ToolButton {
                                visible: !root.pendingRemoveMember.length || root.pendingRemoveMember === displayName
                                enabled: !root.archived
                                text: root.pendingRemoveMember === displayName ? root.tr("team-tags.confirm", "Confirmar") : "−"
                                ToolTip.text: root.tr("team-tags.removePerson", "Remover {name} da tag").replace("{name}", displayName)
                                onClicked: {
                                    if (root.pendingRemoveMember === displayName) root.removeMemberAt(index)
                                    else root.pendingRemoveMember = displayName
                                }
                            }
                            ToolButton { visible: root.pendingRemoveMember === displayName; text: root.tr("team-tags.cancel", "Cancelar"); onClicked: root.pendingRemoveMember = "" }
                        }
                    }
                    Text { visible: root.selectedTagMembers().length === 0; text: root.tr("team-tags.noPeople", "Nenhuma pessoa nesta tag."); color: root.theme.muted; font.pixelSize: 9 }
                    Text { visible: root.archived; text: root.tr("team-tags.archivedReadOnly", "Tags de equipes arquivadas estão em modo de leitura."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
                    Text { text: root.tr("team-tags.addExistingUnsupported", "A inclusão de pessoas é definida ao criar a tag."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
                }
            }
            Text { visible: root.selectedTagIndex() < 0; text: root.tr("team-tags.noTags", "Esta equipe ainda não tem tags."); color: root.theme.muted; font.pixelSize: 10; Layout.fillWidth: true }
        }

        Rectangle { Layout.fillHeight: true; width: 1; color: root.theme.line }

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredWidth: 1.05
            spacing: 8

            Text { text: root.tr("team-tags.create", "Criar tag"); color: root.theme.appText; font.pixelSize: 12; font.weight: Font.DemiBold }
            TextField { id: newTagName; Layout.fillWidth: true; placeholderText: root.tr("team-tags.nameLimit", "Nome (até 40 caracteres)"); maximumLength: 40; enabled: !root.archived }
            TextField {
                Layout.fillWidth: true
                placeholderText: root.tr("team-tags.filterMembers", "Filtrar membros da equipe")
                text: root.memberQuery
                onTextChanged: root.memberQuery = text
                enabled: !root.archived
            }
            RowLayout {
                Layout.fillWidth: true
                Text { text: root.tr("team-tags.createLimit", "Até 25 membros podem ser adicionados a uma tag."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
                Text { text: root.selectedUserNames.length + "/25"; color: root.theme.muted; font.pixelSize: 9 }
            }
            ListView {
                Layout.fillWidth: true; Layout.fillHeight: true; clip: true; spacing: 1
                model: root.teamMembers
                delegate: RowLayout {
                    required property string teamName
                    required property string displayName
                    required property string role
                    property bool belongs: teamName === root.teamName && displayName.toLocaleLowerCase().includes(root.memberQuery.trim().toLocaleLowerCase())
                    visible: belongs; height: belongs ? 31 : 0; width: ListView.view.width; spacing: 5
                    CheckBox {
                        Layout.fillWidth: true
                        text: displayName
                        checked: root.selectedUserNames.includes(displayName)
                        enabled: belongs && !root.archived && (checked || root.selectedUserNames.length < 25)
                        font.pixelSize: 9
                        onToggled: root.setSelected(displayName, checked)
                    }
                    Text { text: role; color: root.theme.muted; font.pixelSize: 8; elide: Text.ElideRight }
                }
            }
            Text { visible: root.visibleTeamMemberCount() === 0; text: root.tr("team-tags.noMembers", "Nenhum membro disponível neste resultado."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Text {
                visible: !root.archived
                text: root.localText("Selecione pelo menos uma pessoa para a nova tag.", "Select at least one person for the new tag.", "Selecciona al menos una persona para la nueva etiqueta.", "Sélectionnez au moins une personne pour la nouvelle étiquette.")
                color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true
            }
            Text { visible: root.archived; text: root.tr("team-tags.archivedReadOnly", "Tags de equipes arquivadas estão em modo de leitura."); color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Text { visible: root.app.settingsFeedback.length > 0; text: root.app.settingsFeedback; color: root.theme.danger; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
            Button {
                text: root.tr("team-tags.create", "Criar tag")
                highlighted: true
                enabled: !root.archived && newTagName.text.trim().length > 0 && root.selectedUserNames.length > 0
                onClicked: root.createTag()
            }
        }
    }
}
