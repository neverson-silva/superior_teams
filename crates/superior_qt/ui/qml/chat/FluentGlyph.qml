import QtQuick

Text {
    property string glyph: ""
    property string iconFontFamily: ""
    property int iconPixelSize: 17
    property color iconColor: "#adadad"
    text: glyph
    color: iconColor
    font.family: iconFontFamily
    font.pixelSize: iconPixelSize
    font.weight: Font.Normal
    horizontalAlignment: Text.AlignHCenter
    verticalAlignment: Text.AlignVCenter
    renderType: Text.NativeRendering
}
