import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Item {
    id: root
    required property string teamName
    required property string channelName
    property var catalog: ({})
    property bool dark: true
    property string themeVariant: "dark"
    required property color ink
    required property color muted
    required property color panel
    required property color surface
    required property color line
    required property color brand
    property string currentPath: ""
    property int selectedIndex: -1
    property string notice: ""

    function tr(key, fallback, values) { let text = catalog && catalog[key] ? catalog[key] : fallback; if (values) for (const name in values) text = text.split("{" + name + "}").join(String(values[name])); return text }

    onTeamNameChanged: resetFolder()
    onChannelNameChanged: resetFolder()
    function resetFolder() { currentPath = ""; selectedIndex = -1 }
    function visibleCount() { let count = 0; for (let i = 0; i < files.count; ++i) { const item = files.get(i); if (item.teamName === root.teamName && item.channelName === root.channelName && item.parentPath === root.currentPath) ++count } return count }
    function addFolder(name) {
        const clean = name.trim()
        if (!clean) return
        for (let i = 0; i < files.count; ++i) { const item = files.get(i); if (item.teamName === teamName && item.channelName === channelName && item.parentPath === currentPath && item.name.toLowerCase() === clean.toLowerCase()) { notice = "Já existe um item com esse nome."; return } }
        const path = currentPath.length ? currentPath + "/" + clean : clean
        files.append({ teamName: teamName, channelName: channelName, name: clean, kind: "folder", size: "—", modified: "Agora", parentPath: currentPath, path: path })
        notice = "Pasta criada nesta demonstração local."
    }
    function addSampleFile() {
        const examples = ["notas-da-reuniao.docx", "proposta-de-arquitetura.pdf", "planejamento-sprint.xlsx", "captura-de-tela.png"]
        const name = examples[Math.floor(Math.random() * examples.length)]
        files.append({ teamName: teamName, channelName: channelName, name: name, kind: "file", size: "1,2 MB", modified: "Agora", parentPath: currentPath, path: "" })
        notice = "Arquivo de exemplo adicionado. Nenhum arquivo externo foi enviado."
    }
    function removeSelected(index) { if (index >= 0 && index < files.count) { files.remove(index); selectedIndex = -1; notice = "Item removido desta demonstração local." } }

    ListModel { id: files
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "Documentos"; kind: "folder"; size: "—"; modified: "06/11/2026"; parentPath: ""; path: "Documentos" }
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "Proposta de arquitetura.pdf"; kind: "file"; size: "842 KB"; modified: "Hoje, 14:16"; parentPath: ""; path: "" }
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "sprint-42-planejamento.xlsx"; kind: "file"; size: "124 KB"; modified: "Ontem, 16:02"; parentPath: ""; path: "" }
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "Documentação de API.docx"; kind: "file"; size: "218 KB"; modified: "Ontem, 11:42"; parentPath: "Documentos"; path: "" }
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "Diagramas"; kind: "folder"; size: "—"; modified: "05/11/2026"; parentPath: "Documentos"; path: "Documentos/Diagramas" }
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "arquitetura-atual.png"; kind: "file"; size: "1,8 MB"; modified: "05/11/2026"; parentPath: "Documentos/Diagramas"; path: "" }
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0
        RowLayout {
            Layout.fillWidth: true; Layout.preferredHeight: 48; Layout.leftMargin: 12; Layout.rightMargin: 12; spacing: 5
            ToolButton { visible: root.currentPath.length > 0; icon.source: "../assets/fluent/ChevronLeftRegular-muted.svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; onClicked: { const parts = root.currentPath.split("/"); parts.pop(); root.currentPath = parts.join("/"); root.selectedIndex = -1 } ToolTip.text: "Voltar"; ToolTip.visible: hovered }
            Text { text: root.currentPath.length ? root.currentPath : root.tr("channel-files.section", "Arquivos do canal"); color: root.ink; font.pixelSize: 11; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
            ToolButton { icon.source: "../assets/fluent/FolderAddRegular-muted.svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; onClicked: createFolderDialog.open(); ToolTip.text: root.tr("channel-files.createFolder", "Criar pasta neste canal"); ToolTip.visible: hovered }
            ToolButton { icon.source: "../assets/fluent/ArrowUploadRegular-muted.svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; onClicked: root.addSampleFile(); ToolTip.text: root.tr("channel-files.uploadLimit", "Adicionar arquivo de exemplo"); ToolTip.visible: hovered }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: root.line }
        RowLayout { Layout.fillWidth: true; Layout.preferredHeight: 32; Layout.leftMargin: 15; Layout.rightMargin: 15; spacing: 5
            Text { text: root.tr("channel-files.folder", "Nome"); color: root.muted; font.pixelSize: 9; Layout.fillWidth: true }
            Text { text: "Modificado"; color: root.muted; font.pixelSize: 9; Layout.preferredWidth: 115 }
            Text { text: "Tamanho"; color: root.muted; font.pixelSize: 9; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 68 }
        }
        ListView { id: fileList; Layout.fillWidth: true; Layout.fillHeight: true; clip: true; model: files
            delegate: Rectangle {
                required property int index; required property string teamName; required property string channelName; required property string name; required property string kind; required property string size; required property string modified; required property string parentPath
                property bool inFolder: teamName === root.teamName && channelName === root.channelName && parentPath === root.currentPath
                visible: inFolder; width: ListView.view.width; height: inFolder ? 40 : 0; color: root.selectedIndex === index ? Qt.alpha(root.brand, .12) : fileHover.containsMouse ? Qt.alpha(root.surface, .8) : "transparent"
                RowLayout { anchors.fill: parent; anchors.leftMargin: 10; anchors.rightMargin: 8; spacing: 6
                    FluentIcon { name: kind === "folder" ? "FolderRegular" : "DocumentRegular"; tone: root.themeVariant === "highContrast" ? "brand" : root.dark ? "muted" : "light"; iconSize: 16 }
                    Button { Layout.fillWidth: true; text: name; flat: true; font.pixelSize: 10; palette.buttonText: root.ink; onClicked: { if (kind === "folder") { root.currentPath = pathFor(index); root.selectedIndex = -1 } else root.selectedIndex = index } }
                    Text { text: modified; color: root.muted; font.pixelSize: 8; Layout.preferredWidth: 115; elide: Text.ElideRight }
                    Text { text: size; color: root.muted; font.pixelSize: 8; horizontalAlignment: Text.AlignRight; Layout.preferredWidth: 68 }
                    ToolButton { text: "⋯"; display: AbstractButton.TextOnly; onClicked: { root.selectedIndex = index; fileMenu.open() } }
                }
                MouseArea { id: fileHover; anchors.fill: parent; hoverEnabled: true; acceptedButtons: Qt.NoButton }
            }
        }
        Text { visible: root.visibleCount() === 0; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 24; text: root.tr("channel-files.empty", "Esta pasta ainda não tem arquivos."); color: root.muted; font.pixelSize: 10 }
        Text { text: root.notice; visible: text.length > 0; Layout.fillWidth: true; Layout.preferredHeight: 28; Layout.leftMargin: 14; verticalAlignment: Text.AlignVCenter; color: root.muted; font.pixelSize: 9; elide: Text.ElideRight }
        Text { text: "Arquivos de demonstração locais · nenhuma integração com armazenamento"; Layout.fillWidth: true; Layout.preferredHeight: 28; Layout.leftMargin: 14; color: root.muted; font.pixelSize: 8; verticalAlignment: Text.AlignVCenter }
    }

    Menu { id: fileMenu
        MenuItem { text: root.tr("channel-files.rename", "Renomear"); onTriggered: { renameField.text = selectedIndex >= 0 ? files.get(selectedIndex).name : ""; renameDialog.open() } }
        MenuItem { text: root.tr("channel-files.moveToTrash", "Mover para a lixeira"); onTriggered: deleteDialog.open() }
    }
    Dialog { id: createFolderDialog; title: root.tr("channel-files.newFolder", "Nova pasta"); modal: true; standardButtons: Dialog.Ok | Dialog.Cancel; anchors.centerIn: parent
        TextField { id: folderField; width: 300; placeholderText: root.tr("channel-files.folderName", "Nome da pasta"); maximumLength: 80 }
        onAccepted: { root.addFolder(folderField.text); folderField.clear() }
        onRejected: folderField.clear()
    }
    Dialog { id: renameDialog; title: root.tr("channel-files.rename", "Renomear item"); modal: true; standardButtons: Dialog.Save | Dialog.Cancel; anchors.centerIn: parent
        TextField { id: renameField; width: 300; placeholderText: root.tr("channel-files.newName", "Novo nome"); maximumLength: 120 }
        onAccepted: if (root.selectedIndex >= 0 && root.selectedIndex < files.count && renameField.text.trim().length) { files.setProperty(root.selectedIndex, "name", renameField.text.trim()); root.notice = "Item renomeado nesta demonstração local."; root.selectedIndex = -1 }
    }
    Dialog { id: deleteDialog; title: root.tr("channel-files.confirmRemove", "Confirmar remoção do item"); modal: true; standardButtons: Dialog.Yes | Dialog.Cancel; anchors.centerIn: parent
        Text { text: root.selectedIndex >= 0 && root.selectedIndex < files.count ? root.tr("channel-files.moveToTrashQuestion", "Mover “{name}” para a lixeira?", { name: files.get(root.selectedIndex).name }) + "\n" + root.tr("channel-files.trashDetails", "O item poderá ser restaurado.") : "Este item será removido."; color: root.ink; wrapMode: Text.Wrap; width: 300 }
        onAccepted: root.removeSelected(root.selectedIndex)
    }
    function pathFor(index) { return index >= 0 && index < files.count ? files.get(index).path : "" }
}
