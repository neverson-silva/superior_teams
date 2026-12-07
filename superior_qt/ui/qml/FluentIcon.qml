import QtQuick

Item {
    id: root
    required property string name
    property string tone: "muted"
    property int iconSize: 20
    readonly property string assetTone: tone === "danger" ? (name === "DismissRegular" ? "danger" : "brand") : tone === "warning" ? "muted" : tone
    implicitWidth: iconSize
    implicitHeight: iconSize

    Image {
        anchors.fill: parent
        source: root.name.length ? "assets/fluent/" + root.name + "-" + root.assetTone + ".svg" : ""
        // Keep the SVG raster backing at device resolution while the item stays
        // at its Fluent CSS size. Small glyphs such as MoreHorizontal otherwise
        // soften noticeably on Retina/high-DPI displays.
        sourceSize.width: Math.ceil(root.iconSize * Screen.devicePixelRatio)
        sourceSize.height: Math.ceil(root.iconSize * Screen.devicePixelRatio)
        fillMode: Image.PreserveAspectFit
        smooth: true
        asynchronous: true
    }
}
