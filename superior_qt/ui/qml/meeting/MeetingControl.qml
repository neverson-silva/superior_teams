import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Button {
    id: root
    required property string iconName
    property alias label: root.text
    property string tone: "dark"
    property bool dark: true
    property string themeVariant: "dark"
    Theme { id: tokens; dark: root.dark; variant: root.themeVariant }
    display: AbstractButton.TextUnderIcon
    implicitWidth: 74; implicitHeight: 62
    background: Rectangle { radius: 6; color: root.hovered ? tokens.surface3 : "transparent" }
    contentItem: ColumnLayout { spacing: 3
        FluentIcon { Layout.alignment: Qt.AlignHCenter; name: root.iconName; tone: root.tone === "brand" ? "brand" : tokens.highContrast ? "brand" : root.dark ? "dark" : "light"; iconSize: 21 }
        Text { Layout.alignment: Qt.AlignHCenter; text: root.text; color: root.tone === "brand" ? tokens.brandBright : tokens.appText; font.pixelSize: 9; elide: Text.ElideRight }
    }
    palette.buttonText: tokens.appText
}
