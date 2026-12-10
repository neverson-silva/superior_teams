import QtQuick

// Fragment-space signed-distance circle mask. The source item is cached by
// Item.layer; fwidth produces a one-pixel coverage ramp at any rendered size.
ShaderEffect {
    fragmentShader: Qt.resolvedUrl("assets/circular-avatar.frag.qsb")
}
