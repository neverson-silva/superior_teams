import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Popup {
    id: root

    required property var theme
    required property var catalog
    property string selectedBackground: "none"
    property bool expanded: false
    property int softFocusStrength: 35
    property bool autoFraming: false
    property bool adjustBrightness: false
    property bool softFocus: false

    signal backgroundSelected(string choice)

    function tr(key, fallback) { return root.catalog[key] || fallback }
    function localText(pt, en, es, fr) {
        const marker = root.tr("meeting.backgroundUpload", "Adicionar imagem")
        if (marker === "Add an image") return en
        if (marker === "Agregar imagen") return es
        if (marker === "Ajouter une image") return fr
        return pt
    }
    function select(choice) { root.selectedBackground = choice; root.backgroundSelected(choice); root.close() }

    width: 360
    height: Math.min(root.expanded ? 670 : 435, root.parent ? root.parent.height - 28 : 435)
    padding: 12
    modal: true
    focus: true
    closePolicy: Popup.CloseOnEscape | Popup.CloseOnPressOutside
    anchors.centerIn: parent
    background: Rectangle { color: root.theme.surface1; radius: 10; border.color: root.theme.line }

    contentItem: ColumnLayout {
        spacing: 9
        RowLayout {
            Layout.fillWidth: true
            Text { text: root.tr("meeting.backgroundPickerTitle", "Efeitos de vídeo"); color: root.theme.appText; font.pixelSize: 14; font.weight: Font.DemiBold; Layout.fillWidth: true }
            ToolButton { icon.source: "../assets/fluent/DismissRegular-muted.svg"; icon.width: 16; icon.height: 16; display: AbstractButton.IconOnly; ToolTip.text: root.tr("meeting.quickMeetingClose", "Fechar"); onClicked: root.close() }
        }
        Text { text: root.tr("meeting.backgroundTitle", "Plano de fundo"); color: root.theme.muted; font.pixelSize: 10 }
        GridLayout {
            Layout.fillWidth: true
            columns: root.expanded ? 2 : 3
            rowSpacing: 7; columnSpacing: 7
            Repeater {
                model: [
                    { key: "none", label: root.tr("meeting.backgroundNone", "Nenhum"), kind: "none" },
                    { key: "blur", label: root.tr("meeting.backgroundBlur", "Desfoque"), kind: "blur" },
                    { key: "office", label: root.localText("Escritório", "Office", "Oficina", "Bureau"), kind: "office" },
                    { key: "bright", label: root.localText("Sala clara", "Bright room", "Sala luminosa", "Pièce claire"), kind: "bright" },
                    { key: "gradient", label: root.localText("Gradiente", "Gradient", "Degradado", "Dégradé"), kind: "gradient" }
                ]
                delegate: Button {
                    required property var modelData
                    Layout.fillWidth: true
                    Layout.preferredHeight: root.expanded ? 104 : 88
                    padding: 5
                    highlighted: root.selectedBackground === modelData.key
                    background: Rectangle {
                        radius: 7
                        color: root.selectedBackground === modelData.key ? root.theme.brandWash : root.theme.surface1
                        border.color: root.selectedBackground === modelData.key ? root.theme.brandBright : root.theme.line
                    }
                    contentItem: ColumnLayout {
                        spacing: 4
                        Rectangle {
                            Layout.fillWidth: true; Layout.fillHeight: true
                            radius: 5
                            color: modelData.kind === "none" ? root.theme.surface3 : modelData.kind === "blur" ? root.theme.brandWash : modelData.kind === "office" ? "#46574d" : modelData.kind === "bright" ? "#9caaac" : "#525086"
                            FluentIcon { anchors.centerIn: parent; name: modelData.kind === "none" ? "PersonRegular" : modelData.kind === "blur" ? "SparkleRegular" : "ImageAddRegular"; tone: modelData.kind === "blur" ? "brand" : "muted"; iconSize: 20 }
                            Rectangle { visible: root.selectedBackground === modelData.key; anchors.right: parent.right; anchors.top: parent.top; anchors.margins: 4; width: 18; height: 18; radius: 9; color: root.theme.brandBright; FluentIcon { anchors.centerIn: parent; name: "CheckmarkRegular"; tone: "light"; iconSize: 11 } }
                        }
                        Text { text: modelData.label; color: root.theme.appText; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                    }
                    onClicked: root.select(modelData.key)
                }
            }
        }
        Button {
            Layout.fillWidth: true
            text: root.tr("meeting.backgroundUpload", "Carregar imagem personalizada")
            onClicked: root.select("custom")
        }
        Button {
            Layout.fillWidth: true
            text: root.expanded ? root.localText("Ver menos", "See less", "Ver menos", "Voir moins") : root.tr("meeting.backgroundSeeMore", "Ver mais")
            flat: true
            onClicked: root.expanded = !root.expanded
        }
        Rectangle {
            visible: root.expanded
            Layout.fillWidth: true
            Layout.fillHeight: root.expanded
            Layout.minimumHeight: root.expanded ? 180 : 0
            color: "transparent"
            ColumnLayout {
                anchors.fill: parent
                spacing: 3
                Text { text: root.tr("meeting.cameraAdjustmentsTitle", "Ajustes da câmera"); color: root.theme.appText; font.pixelSize: 11; font.weight: Font.DemiBold; Layout.bottomMargin: 3 }
                CheckBox { text: root.tr("meeting.autoFraming", "Enquadramento automático"); checked: root.autoFraming; onToggled: root.autoFraming = checked; palette.text: root.theme.appText; font.pixelSize: 10 }
                CheckBox { text: root.tr("meeting.adjustBrightness", "Ajustar brilho"); checked: root.adjustBrightness; onToggled: root.adjustBrightness = checked; palette.text: root.theme.appText; font.pixelSize: 10 }
                CheckBox { text: root.tr("meeting.softFocus", "Foco suave"); checked: root.softFocus; onToggled: root.softFocus = checked; palette.text: root.theme.appText; font.pixelSize: 10 }
                RowLayout {
                    visible: root.softFocus
                    Text { text: root.tr("meeting.softFocusStrength", "Intensidade"); color: root.theme.muted; font.pixelSize: 9 }
                    Slider { from: 0; to: 100; value: root.softFocusStrength; onMoved: root.softFocusStrength = Math.round(value); Layout.fillWidth: true }
                    Text { text: root.softFocusStrength + "%"; color: root.theme.muted; font.pixelSize: 9 }
                }
                Text { text: root.tr("meeting.backgroundHint", "Escolha o que as outras pessoas verão quando você entrar."); color: root.theme.muted; font.pixelSize: 8; wrapMode: Text.Wrap; Layout.fillWidth: true; Layout.topMargin: 3 }
            }
        }
    }
}
