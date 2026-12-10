import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Popup {
    id: root

    required property var hostItem
    required property var theme
    required property var catalog
    required property string eventTitle
    required property string repeatRule
    required property string showAs
    required property string category
    required property bool isPrivate
    required property bool hasJoin
    property var categoryNames: []

    property string submenu: ""
    property real submenuRowY: 0
    property string hoverTone: "light"

    signal printRequested()
    signal openRequested()
    signal joinRequested()
    signal forwardRequested()
    signal showAsRequested(string value)
    signal categorizeRequested(string value)
    signal privateRequested(bool value)
    signal duplicateRequested()
    signal saveIcsRequested()
    signal deleteRequested(bool series)

    parent: hostItem
    z: 120
    focus: true
    modal: false
    padding: 4
    width: 258
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    background: Rectangle { radius: 7; color: root.theme.chatMenuBackground; border.color: root.theme.line; border.width: 1 }

    function openAt(px, py) {
        submenu = ""
        const maxX = Math.max(8, root.hostItem.width - root.width - 8)
        const maxY = Math.max(8, root.hostItem.height - Math.min(440, root.implicitHeight) - 8)
        x = Math.max(8, Math.min(px, maxX))
        y = Math.max(8, Math.min(py, maxY))
        open()
    }

    enter: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; from: 0; to: 1; duration: 140; easing.type: Easing.OutCubic }
            NumberAnimation { property: "scale"; from: 0.97; to: 1; duration: 160; easing.type: Easing.OutCubic }
        }
    }
    exit: Transition {
        ParallelAnimation {
            NumberAnimation { property: "opacity"; to: 0; duration: 100; easing.type: Easing.InCubic }
            NumberAnimation { property: "scale"; to: 0.98; duration: 100; easing.type: Easing.InCubic }
        }
    }

    contentItem: ColumnLayout {
        id: menuColumn
        spacing: 0

        component Divider: Rectangle {
            Layout.fillWidth: true
            Layout.preferredHeight: 1
            Layout.topMargin: 4
            Layout.bottomMargin: 4
            color: root.theme.line
        }

        component MenuRow: Button {
            id: row
            required property string label
            required property string iconName
            property string tone: "muted"
            property bool hasSubmenu: false
            property bool selected: false
            property string submenuName: ""
            signal hoveredRow(real y)
            Layout.fillWidth: true
            Layout.preferredHeight: 40
            padding: 0
            hoverEnabled: true
            background: Rectangle { radius: 3; color: row.hovered ? root.theme.surface3 : "transparent" }
            contentItem: RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 12
                anchors.rightMargin: 10
                spacing: 12
                FluentIcon { name: row.iconName; tone: row.tone; iconSize: 19 }
                Text { text: row.label; color: root.theme.appText; font.pixelSize: 13; Layout.fillWidth: true; elide: Text.ElideRight }
                FluentIcon { visible: row.hasSubmenu; name: "ChevronRightRegular"; tone: "muted"; iconSize: 16 }
                FluentIcon { visible: row.selected && !row.hasSubmenu; name: "CheckmarkRegular"; tone: "brand"; iconSize: 15 }
            }
            HoverHandler { cursorShape: Qt.PointingHandCursor }
            onHoveredChanged: {
                if (!hovered) return
                if (submenuName.length) hoveredRow(y)
                else root.submenu = ""
            }
        }

        MenuRow { label: root.catalog["calendar-menu.print"] || "Imprimir"; iconName: "PrintRegular"; onClicked: { root.printRequested(); root.close() } }
        Divider {}
        MenuRow {
            label: root.catalog["calendar-menu.open"] || "Abrir"; iconName: "OpenRegular"; hasSubmenu: true; submenuName: "open"
            onHoveredRow: function(rowY) { root.submenu = "open"; root.submenuRowY = rowY }
            onClicked: { root.submenu = root.submenu === "open" ? "" : "open"; root.submenuRowY = y }
        }
        MenuRow {
            label: root.catalog["calendar-menu.forward"] || "Encaminhar"; iconName: "SendRegular"; tone: "brand"; hasSubmenu: true; submenuName: "forward"
            onHoveredRow: function(rowY) { root.submenu = "forward"; root.submenuRowY = rowY }
            onClicked: { root.submenu = root.submenu === "forward" ? "" : "forward"; root.submenuRowY = y }
        }
        MenuRow {
            label: root.catalog["calendar-menu.showAs"] || "Mostrar como"; iconName: "ShapesRegular"; hasSubmenu: true; submenuName: "showAs"
            onHoveredRow: function(rowY) { root.submenu = "showAs"; root.submenuRowY = rowY }
            onClicked: { root.submenu = root.submenu === "showAs" ? "" : "showAs"; root.submenuRowY = y }
        }
        MenuRow {
            label: root.catalog["calendar-menu.categorize"] || "Categorizar"; iconName: "TagRegular"; tone: "brand"; hasSubmenu: true; submenuName: "categories"
            onHoveredRow: function(rowY) { root.submenu = "categories"; root.submenuRowY = rowY }
            onClicked: { root.submenu = root.submenu === "categories" ? "" : "categories"; root.submenuRowY = y }
        }
        MenuRow {
            label: root.catalog["calendar-menu.private"] || "Privado"; iconName: "LockClosedRegular"; tone: "warning"; selected: root.isPrivate
            onClicked: { root.privateRequested(!root.isPrivate); root.close() }
        }
        Divider {}
        MenuRow { label: root.catalog["calendar-menu.duplicate"] || "Duplicar este evento"; iconName: "CopyRegular"; onClicked: { root.duplicateRequested(); root.close() } }
        MenuRow { label: root.catalog["calendar-menu.saveIcs"] || "Salvar como .ics"; iconName: "ArrowDownloadRegular"; onClicked: { root.saveIcsRequested(); root.close() } }
        MenuRow {
            label: root.catalog["calendar-menu.delete"] || "Excluir"; iconName: "DeleteRegular"; tone: "danger"; hasSubmenu: root.repeatRule !== "none"; submenuName: root.repeatRule !== "none" ? "delete" : ""
            onHoveredRow: function(rowY) { if (root.repeatRule !== "none") { root.submenu = "delete"; root.submenuRowY = rowY } }
            onClicked: {
                if (root.repeatRule === "none") { root.deleteRequested(false); root.close() }
                else { root.submenu = root.submenu === "delete" ? "" : "delete"; root.submenuRowY = y }
            }
        }
    }

    Popup {
        id: submenuPopup
        parent: root.hostItem
        z: 121
        visible: root.visible && root.submenu.length > 0
        padding: 4
        width: 230
        x: root.x + root.width + 4 + width <= root.hostItem.width - 8 ? root.x + root.width + 4 : Math.max(8, root.x - width - 4)
        y: Math.max(8, Math.min(root.y + root.submenuRowY, root.hostItem.height - height - 8))
        closePolicy: Popup.NoAutoClose
        background: Rectangle { radius: 7; color: root.theme.chatMenuBackground; border.color: root.theme.line; border.width: 1 }
        contentItem: ColumnLayout {
            spacing: 0
            Repeater {
                model: root.submenu === "open" ? ["details", "join"] : root.submenu === "forward" ? ["email"] : root.submenu === "showAs" ? ["free", "elsewhere", "tentative", "busy", "oof"] : root.submenu === "categories" ? root.categoryNames : root.submenu === "delete" ? ["occurrence", "series"] : []
                delegate: Button {
                    id: submenuRow
                    required property string modelData
                    property string label: {
                        if (modelData === "details") return root.catalog["calendar.eventPopover.open"] || "Detalhes"
                        if (modelData === "join") return root.catalog["calendar.eventPopover.join"] || "Participar"
                        if (modelData === "email") return root.catalog["calendar-menu.email"] || "Por e-mail"
                        if (modelData === "free") return root.catalog["calendar-menu.free"] || "Livre"
                        if (modelData === "elsewhere") return root.catalog["calendar-menu.elsewhere"] || "Trabalhando em outro lugar"
                        if (modelData === "tentative") return root.catalog["calendar-menu.tentative"] || "Provisório"
                        if (modelData === "busy") return root.catalog["calendar-menu.busy"] || "Ocupado"
                        if (modelData === "oof") return root.catalog["calendar-menu.oof"] || "Fora do escritório"
                        if (modelData === "occurrence") return root.catalog["calendar-menu.deleteOccurrence"] || "Excluir ocorrência"
                        if (modelData === "series") return root.catalog["calendar-menu.deleteSeries"] || "Excluir série"
                        return modelData
                    }
                    visible: modelData !== "join" || root.hasJoin
                    Layout.fillWidth: true
                    Layout.preferredHeight: 40
                    padding: 0
                    hoverEnabled: true
                    background: Rectangle { radius: 3; color: submenuRow.hovered ? root.theme.surface3 : "transparent" }
                    contentItem: RowLayout {
                        anchors.fill: parent; anchors.leftMargin: 12; anchors.rightMargin: 10; spacing: 10
                        Text { text: label; color: root.theme.appText; font.pixelSize: 13; Layout.fillWidth: true; elide: Text.ElideRight }
                        FluentIcon { visible: (root.submenu === "showAs" && modelData === root.showAs) || (root.submenu === "categories" && String(root.category).split(", ").indexOf(modelData) >= 0); name: "CheckmarkRegular"; tone: "brand"; iconSize: 15 }
                    }
                    HoverHandler { cursorShape: Qt.PointingHandCursor }
                    onClicked: {
                        if (modelData === "details") root.openRequested()
                        else if (modelData === "join") root.joinRequested()
                        else if (modelData === "email") root.forwardRequested()
                        else if (root.submenu === "showAs") root.showAsRequested(modelData === "oof" ? "outOfOffice" : modelData === "elsewhere" ? "workingElsewhere" : modelData)
                        else if (root.submenu === "categories") root.categorizeRequested(modelData)
                        else if (root.submenu === "delete") root.deleteRequested(modelData === "series")
                        root.close()
                    }
                }
            }
        }
    }

    onClosed: submenu = ""
}
