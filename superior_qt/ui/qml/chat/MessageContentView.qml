import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Pdf
import QtMultimedia
import SuperiorTeams.Native 1.0
import ".."

/* Renderer for the persisted MessageContent block shape used by the Tauri
   client. Attachments remain mock data, but each presentation control has a
   local, visible state transition. */
Item {
    id: root
    required property string contentJson
    required property string fallbackText
    required property bool outgoing
    required property color textColor
    required property color mutedColor
    required property color surfaceColor
    required property color borderColor
    property color brandBrightColor: textColor
    property color goodColor: textColor
    property color warningColor: textColor
    property string fontFamily: "Arial"
    property string iconTone: "muted"
    property var blocks: []
    property var attachments: []
    signal linkActivated(string url)
    signal attachmentAction(string action, string name)
    signal quoteActivated(string messageId)

    function readContent() {
        try {
            const value = JSON.parse(contentJson || "{}")
            const sourceBlocks = Array.isArray(value.blocks) ? value.blocks : []
            const normalized = []
            for (let i = 0; i < sourceBlocks.length; ++i) {
                const block = sourceBlocks[i]
                if (block && block.kind === "link" && block.preview && /(^|\.)youtu(?:be\.com|\.be)$/i.test((String(block.url || "").split("/")[2] || "").split(":")[0])) {
                    normalized.push({ kind: "richPreview", url: block.url, title: block.preview.title || block.text || "Vídeo compartilhado", description: block.preview.description || "Prévia de vídeo simulada localmente.", thumbnail: block.preview.thumbnail || "assets/mock/wide.svg" })
                } else if (block && ["text", "link", "mention"].includes(block.kind)) {
                    const segments = [block]
                    while (i + 1 < sourceBlocks.length && ["text", "link", "mention"].includes(sourceBlocks[i + 1]?.kind))
                        segments.push(sourceBlocks[++i])
                    normalized.push({ kind: "inline", segments: segments })
                } else if (block && block.kind === "image" && !block.inlineEmoji) {
                    const gallery = [block]
                    while (i + 1 < sourceBlocks.length && sourceBlocks[i + 1]?.kind === "image" && !sourceBlocks[i + 1]?.inlineEmoji)
                        gallery.push(sourceBlocks[++i])
                    normalized.push(gallery.length > 1 ? { kind: "imageGallery", images: gallery } : block)
                } else normalized.push(block)
            }
            if (value.meetingEvent) normalized.push({ kind: "systemEvent", event: value.meetingEvent })
            blocks = normalized
            attachments = Array.isArray(value.attachments) ? value.attachments : []
            if (!blocks.length && fallbackText.length)
                blocks = [{ kind: "text", text: fallbackText }]
        } catch (error) {
            blocks = fallbackText.length ? [{ kind: "text", text: fallbackText }] : []
            attachments = []
        }
    }
    function escapeHtml(value) {
        return String(value || "").replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/\"/g, "&quot;").replace(/'/g, "&#39;").replace(/\n/g, "<br/>")
    }
    function safeLinkHtml(block) {
        const url = String(block.url || "")
        const label = escapeHtml(block.text || url)
        if (!/^https?:\/\//i.test(url) || /@/.test(url.split("/")[2] || ""))
            return label
        return "<a href=\"" + escapeHtml(url) + "\" style=\"color:#9b96ff;text-decoration:underline\">" + label + "</a>"
    }
    function inlineHtml(segments) {
        return (segments || []).map(function(segment) {
            const text = escapeHtml(segment.text || segment.url || "")
            if (segment.kind === "mention") return "<span style=\"color:#b4adff;font-weight:600\">" + text + "</span>"
            if (segment.kind === "link") {
                const url = String(segment.url || "")
                if (/^https?:\/\//i.test(url) && !/@/.test(url.split("/")[2] || ""))
                    return "<a href=\"" + escapeHtml(url) + "\" style=\"color:#9b96ff;text-decoration:underline\">" + text + "</a>"
            }
            return text
        }).join("")
    }
    Component.onCompleted: readContent()
    onContentJsonChanged: readContent()
    onFallbackTextChanged: readContent()

    implicitWidth: Math.min(800, Math.max(40, contentColumn.implicitWidth))
    implicitHeight: contentColumn.implicitHeight

    ColumnLayout {
        id: contentColumn
        width: root.width > 0 ? root.width : implicitWidth
        spacing: 8

        Repeater {
            model: root.blocks
            delegate: Loader {
                id: blockLoader
                required property var modelData
                Layout.fillWidth: true
                sourceComponent: {
                    const kind = modelData && modelData.kind
                    if (kind === "link") return linkBlock
                    if (kind === "mention") return mentionBlock
                    if (kind === "inline") return inlineBlock
                    if (kind === "list") return listBlock
                    if (kind === "quote") return quoteBlock
                    if (kind === "code") return codeBlock
                    if (kind === "image") return imageBlock
                    if (kind === "imageGallery") return imageGalleryBlock
                    if (kind === "richPreview") return richPreviewBlock
                    if (kind === "systemEvent") return systemEventBlock
                    return textBlock
                }
                onLoaded: if (item) item.block = modelData
            }
        }

        Repeater {
            model: root.attachments
            delegate: Loader {
                required property var modelData
                Layout.fillWidth: true
                sourceComponent: attachmentBlock
                onLoaded: if (item) item.attachment = modelData
            }
        }
    }

    Component {
        id: inlineBlock
        Text {
            property var block: ({})
            text: root.inlineHtml(block.segments)
            color: root.textColor
            font.family: root.fontFamily
            font.pixelSize: 14
            lineHeight: 20
            lineHeightMode: Text.FixedHeight
            wrapMode: Text.Wrap
            textFormat: Text.RichText
            onLinkActivated: function(link) { if (/^https?:\/\//i.test(link)) root.linkActivated(link) }
            Layout.fillWidth: true
        }
    }
    Component {
        id: textBlock
        Text {
            property var block: ({})
            text: block.text || ""
            color: root.textColor
            font.family: root.fontFamily
            font.pixelSize: 14
            lineHeight: 20
            lineHeightMode: Text.FixedHeight
            wrapMode: Text.Wrap
            textFormat: block.html ? Text.RichText : Text.PlainText
            Layout.fillWidth: true
            Layout.preferredWidth: implicitWidth
        }
    }
    Component {
        id: linkBlock
        Text {
            property var block: ({})
            text: root.safeLinkHtml(block)
            color: root.textColor
            font.pixelSize: 14
            wrapMode: Text.Wrap
            textFormat: Text.RichText
            onLinkActivated: function(link) { root.linkActivated(link) }
            Layout.fillWidth: true
        }
    }
    Component {
        id: mentionBlock
        Text {
            property var block: ({})
            text: block.text || ""
            color: "#b4adff"
            font.pixelSize: 14
            font.weight: Font.Medium
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
    }
    Component {
        id: listBlock
        ColumnLayout {
            property var block: ({})
            Layout.fillWidth: true
            spacing: 4
            Repeater {
                model: block.items || []
                delegate: RowLayout {
                    required property var modelData
                    Layout.fillWidth: true
                    spacing: 8
                    Text {
                        text: block.ordered ? ((modelData.value || (index + 1)) + ".") : "•"
                        color: root.textColor
                        font.pixelSize: 14
                    }
                    Text {
                        text: (modelData.blocks || []).map(function(part) { return part.text || part.url || "" }).join("")
                        color: root.textColor
                        font.pixelSize: 14
                        lineHeight: 20
                        lineHeightMode: Text.FixedHeight
                        wrapMode: Text.Wrap
                        Layout.fillWidth: true
                    }
                }
            }
        }
    }
    Component {
        id: quoteBlock
        Rectangle {
            property var block: ({})
            implicitHeight: quoteColumn.implicitHeight + 16
            radius: 4
            color: Qt.alpha(root.surfaceColor, 0.72)
            border.color: root.borderColor
            Layout.fillWidth: true
            RowLayout {
                anchors.fill: parent
                anchors.margins: 8
                spacing: 9
                Rectangle { Layout.fillHeight: true; width: 3; radius: 2; color: "#8580f7" }
                ColumnLayout {
                    id: quoteColumn
                    Layout.fillWidth: true
                    spacing: 3
                    Text { text: (block.senderName || "Mensagem citada") + (block.time ? " · " + block.time : ""); color: root.mutedColor; font.pixelSize: 11; font.weight: Font.DemiBold; Layout.fillWidth: true; elide: Text.ElideRight }
                    Text { text: block.preview || ""; color: root.textColor; font.pixelSize: 13; wrapMode: Text.Wrap; maximumLineCount: 3; elide: Text.ElideRight; Layout.fillWidth: true }
                }
                ToolButton { text: "↗"; implicitWidth: 26; implicitHeight: 26; onClicked: root.quoteActivated(block.messageId || "") }
            }
        }
    }
    Component {
        id: codeBlock
        Rectangle {
            property var block: ({})
            implicitHeight: codeColumn.implicitHeight
            color: Qt.alpha(root.surfaceColor, 0.9)
            radius: 7
            border.color: root.borderColor
            Layout.fillWidth: true
            ColumnLayout {
                id: codeColumn
                anchors.fill: parent
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.preferredHeight: 28
                    Layout.leftMargin: 10
                    Layout.rightMargin: 5
                    Text { text: block.language || "code"; color: root.mutedColor; font.pixelSize: 10; Layout.fillWidth: true }
                    ToolButton {
                        implicitWidth: 26; implicitHeight: 26; display: AbstractButton.IconOnly
                        contentItem: FluentIcon { name: "CopyRegular"; tone: root.iconTone; iconSize: 15 }
                        ToolTip.visible: hovered; ToolTip.text: "Copiar código"
                        onClicked: { codeText.selectAll(); codeText.copy(); codeText.deselect(); copyNotice.visible = true; copyTimer.restart() }
                    }
                }
                Rectangle { Layout.fillWidth: true; height: 1; color: root.borderColor }
                Flickable {
                    Layout.fillWidth: true
                    Layout.preferredHeight: Math.min(codeText.implicitHeight + 18, 260)
                    contentWidth: Math.max(width, codeText.implicitWidth + 20)
                    contentHeight: codeText.implicitHeight + 18
                    clip: true
                    TextEdit { id: codeText; x: 10; y: 8; text: block.code || ""; color: root.textColor; font.family: Qt.platform.os === "osx" ? "Menlo" : "monospace"; font.pixelSize: 12; wrapMode: TextEdit.NoWrap; readOnly: true; selectByMouse: true; selectByKeyboard: true }
                    CodeSyntaxHighlighter {
                        document: codeText.textDocument
                        language: block.language || ""
                        textColor: root.textColor
                        brandBrightColor: root.brandBrightColor
                        goodColor: root.goodColor
                        warningColor: root.warningColor
                        mutedColor: root.mutedColor
                    }
                }
                Text { id: copyNotice; visible: false; text: "Copiado"; color: root.mutedColor; font.pixelSize: 10; Layout.leftMargin: 10; Layout.bottomMargin: 5 }
                Timer { id: copyTimer; interval: 1200; onTriggered: copyNotice.visible = false }
            }
        }
    }
    Component {
        id: richPreviewBlock
        MessageLinkPreview {
            property var block: ({})
            url: block.url || ""
            title: block.title || "Vídeo compartilhado"
            description: block.description || ""
            thumbnail: block.thumbnail || "assets/mock/wide.svg"
            textColor: root.textColor
            mutedColor: root.mutedColor
            borderColor: root.borderColor
            iconTone: root.iconTone
            Layout.fillWidth: true
            onActivated: function(url) { root.linkActivated(url) }
        }
    }
    Component {
        id: systemEventBlock
        Rectangle {
            property var block: ({})
            implicitHeight: eventText.implicitHeight + 16
            radius: 6
            color: Qt.alpha(root.surfaceColor, 0.72)
            border.color: root.borderColor
            Layout.fillWidth: true
            Text { id: eventText; anchors.fill: parent; anchors.margins: 8; text: block.event.detail || block.event.title || block.event.kind || "Atividade da conversa"; color: root.mutedColor; font.pixelSize: 12; horizontalAlignment: Text.AlignHCenter; wrapMode: Text.Wrap }
        }
    }
    Component {
        id: imageBlock
        MessageImageTile {
            property var block: ({})
            sourceUrl: block.url || block.source?.url || ""
            altText: block.alt || ""
            naturalWidth: block.width || 0
            naturalHeight: block.height || 0
            galleryItems: [block.url || block.source?.url || ""]
            surfaceColor: root.surfaceColor
            borderColor: root.borderColor
            iconTone: root.iconTone
            Layout.preferredWidth: implicitWidth
            Layout.preferredHeight: implicitHeight
        }
    }
    Component {
        id: imageGalleryBlock
        GridLayout {
            property var block: ({})
            columns: 2
            rowSpacing: 4
            columnSpacing: 4
            Layout.fillWidth: true
            Repeater {
                model: block.images || []
                delegate: MessageImageTile {
                    required property var modelData
                    sourceUrl: modelData.url || modelData.source?.url || ""
                    altText: modelData.alt || ""
                    naturalWidth: modelData.width || 0
                    naturalHeight: modelData.height || 0
                    gallery: true
                    galleryIndex: index
                    galleryItems: (block.images || []).map(function(image) { return image.url || image.source?.url || "" })
                    surfaceColor: root.surfaceColor
                    borderColor: root.borderColor
                    iconTone: root.iconTone
                    Layout.preferredWidth: 128
                    Layout.preferredHeight: 112
                }
            }
        }
    }
    Component {
        id: attachmentBlock
        Rectangle {
            property var attachment: ({})
            readonly property string name: attachment.name || attachment.fileName || "Arquivo compartilhado"
            readonly property string contentType: (attachment.contentType || attachment.contenttype || "").toLowerCase()
            readonly property string path: attachment.path || attachment.url || ""
            implicitHeight: 54
            radius: 5
            color: root.surfaceColor
            border.color: root.borderColor
            Layout.fillWidth: true
            RowLayout {
                anchors.fill: parent
                anchors.leftMargin: 9
                anchors.rightMargin: 8
                spacing: 8
                FluentIcon { name: contentType.startsWith("video/") ? "Video20Filled" : contentType === "application/pdf" || name.toLowerCase().endsWith(".pdf") ? "DocumentTextRegular" : "DocumentRegular"; tone: root.iconTone; iconSize: 17 }
                ColumnLayout { Layout.fillWidth: true; spacing: 1
                    Text { text: name; color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                    Text { text: contentType || "Arquivo compartilhado"; color: root.mutedColor; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                }
                ToolButton {
                    implicitWidth: 30
                    display: AbstractButton.IconOnly
                    contentItem: FluentIcon { name: contentType === "application/pdf" || name.toLowerCase().endsWith(".pdf") ? "OpenRegular" : contentType.startsWith("video/") || contentType.startsWith("audio/") ? "PlayFilled" : "ArrowDownloadRegular"; tone: root.iconTone; iconSize: 16 }
                    onClicked: { if (contentType === "application/pdf" || name.toLowerCase().endsWith(".pdf")) pdfDialog.open(); else if (contentType.startsWith("video/") || contentType.startsWith("audio/")) mediaDialog.open(); else root.attachmentAction("download", name) }
                }
            }
            Dialog {
                id: pdfDialog
                parent: Overlay.overlay
                anchors.centerIn: parent
                modal: true
                width: Math.min(root.width * 0.9, 1100)
                height: Math.min(root.height * 0.9, 760)
                title: name
                standardButtons: Dialog.Close
                background: Rectangle { color: root.surfaceColor; radius: 8; border.color: root.borderColor }
                contentItem: ColumnLayout {
                    spacing: 8
                    RowLayout {
                        Layout.fillWidth: true
                        Text { text: pdfDocument.status === PdfDocument.Ready ? (pdfView.currentPage + 1) + " / " + pdfDocument.pageCount : pdfDocument.error ? "Falha ao abrir o PDF" : "Carregando PDF…"; color: root.textColor; Layout.fillWidth: true }
                        ToolButton { text: "−"; onClicked: pdfView.renderScale = Math.max(0.5, pdfView.renderScale - 0.1) }
                        ToolButton { text: "+"; onClicked: pdfView.renderScale = Math.min(2.5, pdfView.renderScale + 0.1) }
                    }
                    PdfMultiPageView { id: pdfView; Layout.fillWidth: true; Layout.fillHeight: true; document: pdfDocument; renderScale: 1.0 }
                }
                PdfDocument { id: pdfDocument; source: Qt.resolvedUrl(path) }
            }
            Dialog {
                id: mediaDialog
                parent: Overlay.overlay
                anchors.centerIn: parent
                modal: true
                width: Math.min(root.width * 0.85, 880)
                height: Math.min(root.height * 0.82, 560)
                title: name
                standardButtons: Dialog.Close
                background: Rectangle { color: root.surfaceColor; radius: 8; border.color: root.borderColor }
                contentItem: ColumnLayout {
                    spacing: 10
                    Item {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        VideoOutput { id: videoOutput; anchors.fill: parent; visible: contentType.startsWith("video/") }
                        Text { anchors.centerIn: parent; visible: mediaPlayer.error !== MediaPlayer.NoError; text: "Prévia de mídia indisponível nesta fixture"; color: root.mutedColor; font.pixelSize: 12 }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        ToolButton { text: mediaPlayer.playbackState === MediaPlayer.PlayingState ? "Ⅱ" : "▶"; onClicked: mediaPlayer.playbackState === MediaPlayer.PlayingState ? mediaPlayer.pause() : mediaPlayer.play() }
                        Slider { Layout.fillWidth: true; from: 0; to: Math.max(1, mediaPlayer.duration); value: mediaPlayer.position; onMoved: mediaPlayer.position = value }
                        Text { text: mediaPlayer.duration > 0 ? Math.floor(mediaPlayer.position / 1000) + "s" : "—"; color: root.mutedColor; font.pixelSize: 10 }
                    }
                }
                MediaPlayer { id: mediaPlayer; source: path; videoOutput: videoOutput; audioOutput: AudioOutput {} }
                onClosed: mediaPlayer.stop()
            }
        }
    }
}
