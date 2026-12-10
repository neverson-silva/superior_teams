import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Item {
    id: root
    required property string teamName
    required property string channelName
    property var catalog: ({})
    required property color ink
    required property color muted
    required property color panel
    required property color surface
    required property color line
    required property color brand
    property string notice: ""
    property int selectedIndex: -1
    function tr(key, fallback, values) { let text = catalog && catalog[key] ? catalog[key] : fallback; if (values) for (const name in values) text = text.split("{" + name + "}").join(String(values[name])); return text }
    function addSite(name, url) {
        const cleanName = name.trim(); const cleanUrl = url.trim()
        if (!cleanName || !/^https:\/\//i.test(cleanUrl)) { root.notice = "Informe um nome e um endereço HTTPS válido."; return false }
        for (let i = 0; i < tabs.count; ++i) { const tab = tabs.get(i); if (tab.teamName === root.teamName && tab.channelName === root.channelName && tab.url === cleanUrl) { root.notice = "Este site já está adicionado ao canal."; return false } }
        tabs.append({ teamName: root.teamName, channelName: root.channelName, name: cleanName, url: cleanUrl })
        root.notice = "Guia adicionada nesta demonstração local."
        return true
    }
    function visibleCount() { let count = 0; for (let i = 0; i < tabs.count; ++i) { const tab = tabs.get(i); if (tab.teamName === root.teamName && tab.channelName === root.channelName) ++count } return count }

    ListModel { id: tabs
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "Quadro de tarefas"; url: "https://example.test/board" }
        ListElement { teamName: "Devs Sem Líderes"; channelName: "Geral"; name: "Notas da equipe"; url: "https://example.test/notes" }
    }

    ColumnLayout { anchors.fill: parent; spacing: 0
        RowLayout { Layout.fillWidth: true; Layout.preferredHeight: 48; Layout.leftMargin: 14; Layout.rightMargin: 12
            FluentIcon { name: "WindowHeaderHorizontalRegular"; tone: "brand"; iconSize: 16 }
            Text { text: root.tr("channel-tabs.heading", "Apps e guias"); color: root.ink; font.pixelSize: 11; font.weight: Font.DemiBold; Layout.fillWidth: true }
            Button { text: "＋  " + root.tr("channel-tabs.addSite", "Adicionar site"); font.pixelSize: 9; onClicked: addSitePane.visible = !addSitePane.visible }
        }
        Rectangle { Layout.fillWidth: true; height: 1; color: root.line }
        Rectangle { id: addSitePane; visible: false; Layout.fillWidth: true; Layout.preferredHeight: visible ? 98 : 0; color: root.panel
            RowLayout { anchors.fill: parent; anchors.margins: 12; spacing: 8
                ColumnLayout { Layout.fillWidth: true; spacing: 5
                    TextField { id: siteName; Layout.fillWidth: true; placeholderText: root.tr("channel-tabs.tabName", "Nome da guia"); maximumLength: 50 }
                    TextField { id: siteUrl; Layout.fillWidth: true; placeholderText: root.tr("channel-tabs.url", "https://example.com"); maximumLength: 2048 }
                }
                ColumnLayout { spacing: 5
                    Button { text: root.tr("channel-tabs.add", "Adicionar"); enabled: siteName.text.trim().length > 0 && siteUrl.text.trim().length > 0; onClicked: if (root.addSite(siteName.text, siteUrl.text)) { siteName.clear(); siteUrl.clear(); addSitePane.visible = false } }
                    Button { text: root.tr("channel-tabs.cancel", "Cancelar"); onClicked: addSitePane.visible = false }
                }
            }
        }
        Text { visible: addSitePane.visible; Layout.fillWidth: true; Layout.leftMargin: 14; text: "Os sites ficam registrados localmente; abrir a URL externa está desativado."; color: root.muted; font.pixelSize: 8 }
        GridView { Layout.fillWidth: true; Layout.fillHeight: true; Layout.margins: 14; cellWidth: Math.max(220, Math.min(330, width / 2)); cellHeight: 78; clip: true; model: tabs
            delegate: Rectangle { required property int index; required property string teamName; required property string channelName; required property string name; required property string url
                property bool inChannel: teamName === root.teamName && channelName === root.channelName
                visible: inChannel; width: Math.max(210, Math.min(320, GridView.view.width / 2 - 8)); height: 66; radius: 9; color: root.panel; border.color: root.line
                RowLayout { anchors.fill: parent; anchors.leftMargin: 11; anchors.rightMargin: 7; spacing: 8
                    FluentIcon { name: "WindowHeaderHorizontalRegular"; tone: "brand"; iconSize: 18 }
                    ColumnLayout { Layout.fillWidth: true; spacing: 3
                        Text { text: name; color: root.ink; font.pixelSize: 10; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                        Text { text: url; color: root.muted; font.pixelSize: 8; elide: Text.ElideRight; Layout.fillWidth: true }
                    }
                    ToolButton { text: "↗"; ToolTip.text: root.tr("channel-tabs.open", "Abrir site"); ToolTip.visible: hovered; onClicked: { root.selectedIndex = index; openSiteDialog.open() } }
                    ToolButton { text: "×"; ToolTip.text: root.tr("channel-tabs.unpin", "Remover guia"); ToolTip.visible: hovered; onClicked: { root.selectedIndex = index; removeSiteDialog.open() } }
                }
            }
        }
        Text { visible: root.visibleCount() === 0; Layout.alignment: Qt.AlignHCenter; Layout.topMargin: 24; text: root.tr("channel-tabs.empty", "Nenhum app ou guia foi encontrado"); color: root.muted; font.pixelSize: 10 }
        Text { text: root.notice; visible: text.length > 0; Layout.fillWidth: true; Layout.leftMargin: 14; Layout.preferredHeight: 26; verticalAlignment: Text.AlignVCenter; color: root.muted; font.pixelSize: 9; elide: Text.ElideRight }
    }

    Dialog { id: openSiteDialog; title: root.tr("channel-tabs.open", "Abrir site"); modal: true; standardButtons: Dialog.Ok | Dialog.Cancel; anchors.centerIn: parent
        ColumnLayout { width: 320; spacing: 7
            Text { text: root.selectedIndex >= 0 && root.selectedIndex < tabs.count ? tabs.get(root.selectedIndex).name : "Site"; color: root.ink; font.pixelSize: 11; font.weight: Font.DemiBold }
            Text { text: root.tr("channel-tabs.externalDisabled", "O destino é um recurso externo e permanece desativado nesta demonstração."); color: root.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
        }
        onAccepted: root.notice = root.tr("channel-tabs.externalDisabled", "A abertura de sites externos está desativada nesta versão simulada.")
    }
    Dialog { id: removeSiteDialog; title: root.tr("channel-tabs.confirmUnpin", "Remover guia?"); modal: true; standardButtons: Dialog.Yes | Dialog.Cancel; anchors.centerIn: parent
        Text { text: root.selectedIndex >= 0 && root.selectedIndex < tabs.count ? "Remover “" + tabs.get(root.selectedIndex).name + "” deste canal?" : "Remover guia deste canal?"; color: root.ink; wrapMode: Text.Wrap; width: 300 }
        onAccepted: if (root.selectedIndex >= 0 && root.selectedIndex < tabs.count) { tabs.remove(root.selectedIndex); root.selectedIndex = -1; root.notice = root.tr("channel-tabs.removedLocal", "Guia removida desta demonstração local.") }
    }
}
