import QtQuick
import QtQuick.Controls
import QtQuick.Window
import Superior.Teams.Backend 1.0
import ".."

Item {
    id: root
    required property string sourceUrl
    required property string altText
    property string messageChatId: ""
    property string messageId: ""
    property var sourceDescriptor: ({})
    property int naturalWidth: 0
    property int naturalHeight: 0
    property int measuredWidth: 0
    property int measuredHeight: 0
    property bool gallery: false
    property var galleryItems: []
    property int galleryIndex: 0
    property var catalog: ({})
    property bool tileLoaderEnabled: true
    property color surfaceColor: "#303033"
    property color borderColor: "#45454b"
    property string iconTone: "muted"
    focus: true
    activeFocusOnTab: true
    Accessible.role: Accessible.Button
    Accessible.name: root.tr("message-content.enlargeImage", "Ampliar imagem")
    Keys.onReturnPressed: root.openViewer()
    Keys.onEnterPressed: root.openViewer()
    readonly property var tileSize: sizeFor(naturalWidth || measuredWidth, naturalHeight || measuredHeight, gallery ? 128 : 320, gallery ? 112 : 240, gallery ? 112 : 224, gallery ? 84 : 126)
    implicitWidth: tileSize.width
    implicitHeight: tileSize.height
    signal activated(string sourceUrl)
    signal downloadRequested(string sourceUrl)

    function tr(key, fallback) {
        return catalog && catalog[key] ? catalog[key] : fallback
    }
    function sizeFor(width, height, maxWidth, maxHeight, fallbackWidth, fallbackHeight) {
        if (!(width > 0 && height > 0)) return { width: fallbackWidth, height: fallbackHeight }
        const scale = Math.min(1, maxWidth / width, maxHeight / height)
        return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) }
    }
    function itemAt(index) {
        return galleryItems.length ? galleryItems[index] || galleryItems[0] : { url: sourceUrl, source: sourceDescriptor, width: naturalWidth, height: naturalHeight, alt: altText }
    }
    function protectedSource(item) {
        const source = item && item.source
        if (!source || typeof source !== "object") return null
        if (source.kind === "hosted" && source.id) return { kind: "hosted", value: String(source.id) }
        if (source.kind === "teams" && source.url) {
            const url = String(source.url)
            const protectedHost = /^https:\/\/graph\.microsoft\.com\//i.test(url)
                || /^https:\/\/(?:[a-z0-9-]+\.)+asm\.skype\.com\/v1\/objects\//i.test(url)
                || /^https:\/\/(?:[a-z0-9-]+\.)+asyncgw\.teams\.microsoft\.com\/urlp\/v1\/url\/image\/Thumbnail(?:\?.*)?$/i.test(url)
                || /^https:\/\/statics\.teams\.cdn\.office\.net\//i.test(url)
            if (protectedHost) return { kind: "teams", value: url }
        }
        return null
    }
    function protectedImageUrl(source) {
        if (!source || !root.messageChatId || !root.messageId) return ""
        const key = JSON.stringify([root.messageChatId, root.messageId, source.kind, source.value])
        try {
            const urls = JSON.parse(AppBackend.messageMediaJson || "{}")
            return urls[key] === "error" ? "" : String(urls[key] || "")
        } catch (error) {
            return ""
        }
    }
    function requestProtectedImage(item) {
        const source = protectedSource(item)
        if (!source || AppBackend.authState !== 2 || !root.messageChatId || !root.messageId) return
        AppBackend.load_message_image(root.messageChatId, root.messageId, source.kind, source.value)
    }
    function requestGalleryMedia() {
        if (galleryItems.length) {
            for (let index = 0; index < galleryItems.length; ++index) requestProtectedImage(galleryItems[index])
        } else {
            requestProtectedImage({ source: sourceDescriptor })
        }
    }
    function imageAt(index) {
        const item = itemAt(index)
        const protectedSourceInfo = protectedSource(item)
        if (protectedSourceInfo) return protectedImageUrl(protectedSourceInfo)
        return typeof item === "string" ? item : item.url || item.source?.url || sourceUrl
    }
    function protectedFailedAt(index) {
        const item = itemAt(index)
        const protectedSourceInfo = protectedSource(item)
        if (!protectedSourceInfo) return false
        if (AppBackend.authState !== 2) return true
        const key = JSON.stringify([root.messageChatId, root.messageId, protectedSourceInfo.kind, protectedSourceInfo.value])
        try { return JSON.parse(AppBackend.messageMediaJson || "{}")[key] === "error" } catch (error) { return false }
    }
    function altAt(index) {
        const item = itemAt(index)
        return typeof item === "string" ? altText : item.alt || altText
    }
    function dimensionsAt(index) {
        const item = itemAt(index)
        return typeof item === "string" ? { width: 0, height: 0 } : { width: item.width || 0, height: item.height || 0 }
    }
    function isGifAt(index) {
        return /\.gif(?:$|[?#])/i.test(imageAt(index)) || String(itemAt(index).contentType || "").toLowerCase() === "image/gif"
    }
    function openViewer() {
        const origin = root.mapToItem(viewer.contentItem, 0, 0)
        viewer.originX = origin.x
        viewer.originY = origin.y
        viewer.originWidth = root.width
        viewer.originHeight = root.height
        viewer.activeIndex = root.galleryIndex
        viewer.openProgress = 0
        viewer.zoomFactor = 1
        viewer.panX = 0
        viewer.panY = 0
        viewer.loadFailed = false
        viewer.gifPlaying = true
        viewer.open()
        Qt.callLater(function() { openAnimation.start() })
        root.activated(root.imageAt(root.galleryIndex))
    }
    function closeViewer() {
        if (!viewer.visible || closeAnimation.running) return
        viewer.resetZoom()
        closeAnimation.from = viewer.openProgress
        closeAnimation.to = 0
        closeAnimation.start()
    }
    Component.onCompleted: requestGalleryMedia()
    onGalleryItemsChanged: requestGalleryMedia()
    onSourceDescriptorChanged: requestGalleryMedia()

    Rectangle {
        id: tile
        anchors.fill: parent
        radius: 6
        color: root.surfaceColor
        border.color: root.borderColor
        clip: true
        MouseArea {
            anchors.fill: parent
            cursorShape: Qt.PointingHandCursor
            onClicked: root.openViewer()
        }

        Image {
            id: stillImage
            anchors.fill: parent
            source: root.tileLoaderEnabled && !root.isGifAt(root.galleryIndex) ? root.imageAt(root.galleryIndex) : ""
            fillMode: Image.PreserveAspectFit
            asynchronous: true
            cache: true
            visible: !root.isGifAt(root.galleryIndex) && status === Image.Ready
            onStatusChanged: if (status === Image.Ready) { root.measuredWidth = sourceSize.width; root.measuredHeight = sourceSize.height }
            onSourceChanged: { root.measuredWidth = 0; root.measuredHeight = 0 }
        }
        AnimatedImage {
            id: animatedImage
            anchors.fill: parent
            source: root.tileLoaderEnabled && root.isGifAt(root.galleryIndex) ? root.imageAt(root.galleryIndex) : ""
            fillMode: Image.PreserveAspectFit
            asynchronous: true
            cache: true
            playing: true
            visible: root.isGifAt(root.galleryIndex) && status === Image.Ready
            onStatusChanged: if (status === Image.Ready) { root.measuredWidth = sourceSize.width; root.measuredHeight = sourceSize.height }
            onSourceChanged: { root.measuredWidth = 0; root.measuredHeight = 0 }
        }
        Text {
            anchors.centerIn: parent
            width: parent.width - 16
            visible: root.protectedFailedAt(root.galleryIndex) || (root.isGifAt(root.galleryIndex) ? animatedImage.status : stillImage.status) === Image.Error
            text: root.tr("message-content.imageUnavailable", "Imagem indisponível")
            color: "#b5b4bd"
            font.pixelSize: 11
            wrapMode: Text.Wrap
            horizontalAlignment: Text.AlignHCenter
        }
        BusyIndicator {
            anchors.centerIn: parent
            running: (root.isGifAt(root.galleryIndex) ? animatedImage.status === Image.Loading : stillImage.status === Image.Loading) || (root.imageAt(root.galleryIndex) === "" && !!root.protectedSource(root.itemAt(root.galleryIndex)) && AppBackend.authState === 2)
            visible: running
        }
        ToolButton {
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: 3
            visible: root.protectedFailedAt(root.galleryIndex) || (root.isGifAt(root.galleryIndex) ? animatedImage.status : stillImage.status) === Image.Error
            text: root.tr("message-content.retry", "Tentar novamente")
            onClicked: { root.tileLoaderEnabled = false; tileRetryTimer.restart() }
        }
        ToolButton {
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            visible: root.isGifAt(root.galleryIndex) && (tileHover.hovered || activeFocus)
            width: 28
            height: 28
            display: AbstractButton.IconOnly
            Accessible.name: root.tr(animatedImage.playing ? "message-content.pause" : "message-content.resume", animatedImage.playing ? "Pausar GIF" : "Reproduzir GIF")
            contentItem: FluentIcon { name: animatedImage.playing ? "PauseRegular" : "PlayFilled"; tone: root.iconTone; iconSize: 16 }
            background: Rectangle { radius: 6; color: "#cc242428" }
            ToolTip.visible: hovered
            ToolTip.text: root.tr(animatedImage.playing ? "message-content.pauseAnimation" : "message-content.resumeAnimation", animatedImage.playing ? "Pausar animação" : "Retomar animação")
            onClicked: animatedImage.playing = !animatedImage.playing
        }
        HoverHandler { id: tileHover }
    }
    Timer { id: tileRetryTimer; interval: 80; onTriggered: root.tileLoaderEnabled = true }

    Dialog {
        id: viewer
        parent: Overlay.overlay
        x: 0
        y: 0
        width: parent ? parent.width : 800
        height: parent ? parent.height : 600
        margins: 0
        padding: 0
        modal: true
        focus: true
        closePolicy: Popup.NoAutoClose
        property int activeIndex: 0
        property real openProgress: 1
        property real originX: 0
        property real originY: 0
        property real originWidth: root.width
        property real originHeight: root.height
        property real zoomFactor: 1
        property real panX: 0
        property real panY: 0
        property real dragStartX: 0
        property real dragStartY: 0
        property int loadedWidth: 0
        property int loadedHeight: 0
        property bool imageLoaderEnabled: true
        property bool loadFailed: false
        property bool gifPlaying: true
        readonly property var imageDimensions: root.dimensionsAt(activeIndex)
        readonly property real naturalImageWidth: imageDimensions.width > 0 ? imageDimensions.width : loadedWidth > 0 ? loadedWidth : root.width
        readonly property real naturalImageHeight: imageDimensions.height > 0 ? imageDimensions.height : loadedHeight > 0 ? loadedHeight : root.height
        readonly property real fitScale: Math.min(1, Math.max(1, imageArea.width) / Math.max(1, naturalImageWidth), Math.max(1, imageArea.height) / Math.max(1, naturalImageHeight))
        readonly property real fitWidth: Math.max(1, naturalImageWidth * fitScale)
        readonly property real fitHeight: Math.max(1, naturalImageHeight * fitScale)
        readonly property real fitX: imageArea.x + (imageArea.width - fitWidth) / 2
        readonly property real fitY: imageArea.y + (imageArea.height - fitHeight) / 2

        background: Rectangle { color: "#CC08080A" }
        contentItem: Item {
            id: viewerCanvas
            focus: true
            Accessible.role: Accessible.Dialog
            Accessible.name: root.tr("message-image-viewer.view", "Visualização da imagem: {alt}").replace("{alt}", root.altAt(viewer.activeIndex))
            MouseArea {
                anchors.fill: parent
                onClicked: function(mouse) {
                    const point = viewerCanvas.mapToItem(imageFrame, mouse.x, mouse.y)
                    if (point.x < 0 || point.y < 0 || point.x > imageFrame.width || point.y > imageFrame.height) viewer.closeViewer()
                }
            }
            Item {
                id: imageArea
                anchors.fill: parent
                anchors.leftMargin: 64
                anchors.rightMargin: 64
                anchors.topMargin: 72
                anchors.bottomMargin: 92
                clip: true
                Item {
                    id: imageFrame
                    x: viewer.originX + (viewer.fitX - viewer.originX) * viewer.openProgress + viewer.panX
                    y: viewer.originY + (viewer.fitY - viewer.originY) * viewer.openProgress + viewer.panY
                    width: viewer.originWidth + (viewer.fitWidth - viewer.originWidth) * viewer.openProgress
                    height: viewer.originHeight + (viewer.fitHeight - viewer.originHeight) * viewer.openProgress
                    scale: viewer.zoomFactor
                    transformOrigin: Item.Center
                    Image {
                        id: viewerStill
                        anchors.fill: parent
                        source: !viewer.imageLoaderEnabled || root.isGifAt(viewer.activeIndex) ? "" : root.imageAt(viewer.activeIndex)
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                        cache: true
                        visible: !root.isGifAt(viewer.activeIndex) && status === Image.Ready
                        onStatusChanged: {
                            if (status === Image.Ready) {
                                viewer.loadedWidth = implicitWidth
                                viewer.loadedHeight = implicitHeight
                                viewer.loadFailed = false
                            } else if (status === Image.Error) viewer.loadFailed = true
                        }
                    }
                    AnimatedImage {
                        id: viewerAnimated
                        anchors.fill: parent
                        source: !viewer.imageLoaderEnabled || !root.isGifAt(viewer.activeIndex) ? "" : root.imageAt(viewer.activeIndex)
                        fillMode: Image.PreserveAspectFit
                        asynchronous: true
                        cache: true
                        playing: viewer.gifPlaying
                        visible: root.isGifAt(viewer.activeIndex) && status === Image.Ready
                        onStatusChanged: {
                            if (status === Image.Ready) {
                                viewer.loadedWidth = sourceSize.width
                                viewer.loadedHeight = sourceSize.height
                                viewer.loadFailed = false
                            } else if (status === Image.Error) viewer.loadFailed = true
                        }
                    }
                }
                DragHandler {
                    id: panDrag
                    target: null
                    enabled: viewer.zoomFactor > 1
                    onActiveChanged: if (active) { viewer.dragStartX = viewer.panX; viewer.dragStartY = viewer.panY }
                    onTranslationChanged: if (active) { viewer.panX = viewer.dragStartX + translation.x; viewer.panY = viewer.dragStartY + translation.y }
                }
                WheelHandler {
                    onWheel: function(event) {
                        viewer.zoomBy(event.angleDelta.y > 0 ? 0.25 : -0.25)
                        event.accepted = true
                    }
                }
                Text {
                    anchors.centerIn: parent
                    visible: viewer.loadFailed
                    text: root.tr("message-image-viewer.loadFailed", "Não foi possível carregar a imagem")
                    color: "white"
                    font.pixelSize: 14
                }
                BusyIndicator {
                    anchors.centerIn: parent
                    running: !viewer.loadFailed && (root.isGifAt(viewer.activeIndex) ? viewerAnimated.status === Image.Loading : viewerStill.status === Image.Loading)
                    visible: running
                }
                ToolButton {
                    anchors.horizontalCenter: parent.horizontalCenter
                    anchors.top: parent.verticalCenter
                    anchors.topMargin: 24
                    visible: viewer.loadFailed
                    text: root.tr("message-content.retry", "Tentar novamente")
                    onClicked: viewer.retry()
                }
            }

            ToolButton {
                id: closeButton
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.margins: 22
                width: 42; height: 42
                display: AbstractButton.IconOnly
                Accessible.name: root.tr("message-image-viewer.close", "Fechar visualização")
                contentItem: FluentIcon { name: "DismissRegular"; tone: "light"; iconSize: 20 }
                background: Rectangle { radius: width / 2; color: closeButton.hovered ? "#3a3a40" : "#242428"; border.color: "#45454b" }
                ToolTip.visible: hovered
                ToolTip.text: root.tr("message-image-viewer.close", "Fechar visualização")
                onClicked: viewer.closeViewer()
            }
            ToolButton {
                id: previousButton
                anchors.left: parent.left
                anchors.verticalCenter: parent.verticalCenter
                anchors.leftMargin: 22
                visible: root.galleryItems.length > 1
                width: 46; height: 46
                display: AbstractButton.IconOnly
                Accessible.name: root.tr("message-image-viewer.previous", "Imagem anterior")
                contentItem: FluentIcon { name: "ChevronLeftRegular"; tone: "light"; iconSize: 24 }
                background: Rectangle { radius: width / 2; color: previousButton.hovered ? "#3a3a40" : "#242428"; border.color: "#45454b" }
                onClicked: viewer.navigate(-1)
            }
            ToolButton {
                id: nextButton
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                anchors.rightMargin: 22
                visible: root.galleryItems.length > 1
                width: 46; height: 46
                display: AbstractButton.IconOnly
                Accessible.name: root.tr("message-image-viewer.next", "Próxima imagem")
                contentItem: FluentIcon { name: "ChevronRightRegular"; tone: "light"; iconSize: 24 }
                background: Rectangle { radius: width / 2; color: nextButton.hovered ? "#3a3a40" : "#242428"; border.color: "#45454b" }
                onClicked: viewer.navigate(1)
            }
            Rectangle {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 22
                radius: 20
                color: "#F2242428"
                border.color: "#45454b"
                implicitWidth: controlsRow.implicitWidth + 16
                implicitHeight: 42
                Row {
                    id: controlsRow
                    anchors.centerIn: parent
                    spacing: 4
                    ToolButton { text: "−"; enabled: viewer.zoomFactor > 1; Accessible.name: root.tr("message-image-viewer.zoomOut", "Reduzir zoom"); ToolTip.text: Accessible.name; ToolTip.visible: hovered; onClicked: viewer.zoomBy(-0.25) }
                    Text { anchors.verticalCenter: parent.verticalCenter; text: Math.round(viewer.zoomFactor * 100) + "%"; color: "white"; font.pixelSize: 11 }
                    ToolButton { text: "+"; enabled: viewer.zoomFactor < 4; Accessible.name: root.tr("message-image-viewer.zoomIn", "Ampliar zoom"); ToolTip.text: Accessible.name; ToolTip.visible: hovered; onClicked: viewer.zoomBy(0.25) }
                    ToolButton { text: "1:1"; Accessible.name: root.tr("message-image-viewer.resetZoom", "Redefinir zoom"); ToolTip.text: Accessible.name; ToolTip.visible: hovered; onClicked: viewer.resetZoom() }
                    ToolButton {
                        visible: root.isGifAt(viewer.activeIndex)
                        display: AbstractButton.IconOnly
                        Accessible.name: root.tr(viewer.gifPlaying ? "message-content.pause" : "message-content.resume", viewer.gifPlaying ? "Pausar GIF" : "Reproduzir GIF")
                        contentItem: FluentIcon { name: viewer.gifPlaying ? "PauseRegular" : "PlayFilled"; tone: "light"; iconSize: 16 }
                        onClicked: viewer.gifPlaying = !viewer.gifPlaying
                    }
                    ToolButton {
                        display: AbstractButton.IconOnly
                        Accessible.name: root.tr("message-image-viewer.download", "Baixar imagem")
                        ToolTip.text: root.tr("message-image-viewer.download", "Baixar imagem")
                        ToolTip.visible: hovered
                        contentItem: FluentIcon { name: "ArrowDownloadRegular"; tone: "light"; iconSize: 17 }
                        onClicked: root.downloadRequested(root.imageAt(viewer.activeIndex))
                    }
                }
            }
            Text {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: 70
                visible: root.galleryItems.length > 1
                text: root.tr("message-image-viewer.counter", "{index} de {total}").replace("{index}", String(viewer.activeIndex + 1)).replace("{total}", String(root.galleryItems.length))
                color: "white"
                font.pixelSize: 12
            }
        }

        function navigate(delta) {
            if (root.galleryItems.length < 2) return
            activeIndex = (activeIndex + delta + root.galleryItems.length) % root.galleryItems.length
            loadFailed = false
            loadedWidth = 0
            loadedHeight = 0
            gifPlaying = true
            resetZoom()
        }
        function zoomBy(delta) {
            zoomFactor = Math.max(1, Math.min(4, zoomFactor + delta))
            if (zoomFactor === 1) { panX = 0; panY = 0 }
        }
        function resetZoom() { zoomFactor = 1; panX = 0; panY = 0 }
        function retry() {
            loadFailed = false
            imageLoaderEnabled = false
            retryTimer.restart()
        }
        function closeViewer() { root.closeViewer() }

        NumberAnimation {
            id: openAnimation
            target: viewer
            property: "openProgress"
            from: 0; to: 1; duration: 230
            easing.type: Easing.OutCubic
        }
        Timer { id: retryTimer; interval: 80; onTriggered: viewer.imageLoaderEnabled = true }
        NumberAnimation {
            id: closeAnimation
            target: viewer
            property: "openProgress"
            duration: 200
            easing.type: Easing.InCubic
            onFinished: viewer.close()
        }
        Shortcut { sequence: "Escape"; onActivated: viewer.closeViewer() }
        Shortcut { sequence: "Left"; onActivated: viewer.navigate(-1) }
        Shortcut { sequence: "Right"; onActivated: viewer.navigate(1) }
        Shortcut { sequence: "Plus"; onActivated: viewer.zoomBy(0.25) }
        Shortcut { sequence: "Minus"; onActivated: viewer.zoomBy(-0.25) }
        onOpened: viewerCanvas.forceActiveFocus()
        onClosed: root.forceActiveFocus()
    }
}
