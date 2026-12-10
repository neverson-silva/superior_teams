import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import QtQuick.Pdf
import QtMultimedia
import SuperiorTeams.Native 1.0
import ".."
import "MessageUrlSecurity.js" as UrlSecurity

/* Renderer for the persisted MessageContent block shape used by the Tauri
   client. SharePoint reference files open through the OS; local sample media
   keeps the native Qt preview controls. */
Item {
    id: root
    required property string contentJson
    required property string fallbackText
    required property bool outgoing
    property string messageChatId: ""
    property string messageId: ""
    required property color textColor
    required property color mutedColor
    required property color surfaceColor
    required property color borderColor
    property color quoteAccentColor: "#757575"
    property color quoteBackgroundColor: "#242424"
    property color quoteBorderColor: "#3D3D3D"
    property int quoteMaxWidth: 460
    property var catalog: ({})
    property color brandBrightColor: textColor
    property color goodColor: textColor
    property color warningColor: textColor
    property string fontFamily: "Arial"
    property int bodyLineHeight: 20
    property string iconTone: "muted"
    property string attachmentIssue: ""
    property var blocks: []
    property var attachments: []
    property real naturalWidth: 40
    readonly property bool mediaOnly: hasMediaOnlyContent()
    signal linkActivated(string url)
    signal profileRequested(string userId, string displayName)
    signal attachmentAction(string action, string name)
    signal quoteActivated(string messageId)
    function tr(key, fallback) { return catalog && catalog[key] ? catalog[key] : fallback }
    function localizeBackendText(value) {
        return String(value || "").replace(/⟪i18n:([^⟫]+)⟫/g, function(token, descriptor) {
            const parts = descriptor.split("|")
            let text = String(root.catalog[parts[0]] || token)
            if (parts.length > 1 && parts[1].startsWith("count=")) {
                const count = Number(parts[1].slice(6))
                const plural = text.match(/\{count, plural, one \{([^}]*)\} other \{([^}]*)\}\}/)
                if (plural) text = (count === 1 ? plural[1] : plural[2]).replace(/#/g, String(count))
            }
            return text
        })
    }

    function hasMediaOnlyContent() {
        try {
            const content = JSON.parse(contentJson || "{}")
            const sourceBlocks = Array.isArray(content.blocks) ? content.blocks : []
            const visibleBlocks = sourceBlocks.filter(function(block) {
                return block && (block.kind !== "text" || String(block.text || "").trim().length > 0)
            })
            return visibleBlocks.length > 0 && visibleBlocks.every(function(block) {
                return block.kind === "image" && !block.inlineEmoji
            })
        } catch (error) {
            return false
        }
    }

    function measuredLineWidth(value, metrics) {
        const lines = String(value || "").split(/\r?\n/)
        let widest = 0
        for (let i = 0; i < lines.length; ++i)
            widest = Math.max(widest, metrics.advanceWidth(lines[i]))
        return widest
    }

    // The renderer falls back to textBlock for forward-compatible content
    // kinds. Keep sizing equally forward-compatible: a rendered block must
    // never be assigned the 40px minimum merely because its kind is unknown.
    function plainBlockText(block) {
        if (!block) return ""
        if (typeof block.text === "string") return block.text
        if (typeof block.code === "string") return block.code
        if (typeof block.url === "string") return block.url
        if (typeof block.preview === "string") return block.preview
        if (typeof block.title === "string") return block.title
        return ""
    }

    function textBlockHeight(item) {
        const naturalLineHeight = naturalTextMetrics.height > 0 ? naturalTextMetrics.height : root.bodyLineHeight
        const renderedHeight = Math.max(0, Number(item ? item.implicitHeight : 0))
        const lineCount = Math.max(1, Math.round(renderedHeight / naturalLineHeight))
        return Math.max(renderedHeight, lineCount * root.bodyLineHeight)
    }

    function intrinsicBlockWidth(block) {
        if (!block) return 0
        switch (block.kind) {
        case "inline":
            return measuredLineWidth((block.segments || []).map(function(segment) {
                return segment.text || segment.url || ""
            }).join(""), naturalTextMetrics)
        case "text":
        case "link":
        case "mention":
            return measuredLineWidth(block.text || block.url || "", naturalTextMetrics)
        case "list": {
            let widestItem = 0
            for (const item of block.items || []) {
                const itemText = (item.blocks || []).map(function(part) {
                    return part.text || part.url || ""
                }).join("")
                widestItem = Math.max(widestItem, measuredLineWidth(itemText, naturalTextMetrics) + 24)
            }
            return widestItem
        }
        case "quote": {
            const quoteHeader = (block.senderName || "Mensagem citada") + (block.time ? " · " + block.time : "")
            const naturalWidth = Math.max(
                measuredLineWidth(quoteHeader, quoteHeaderMetrics),
                measuredLineWidth(block.preview || "", quotePreviewMetrics)
            ) + 30 // 4px accent + 12px gap + 12px trailing inset + 2px outline
            return Math.min(root.quoteMaxWidth, naturalWidth)
        }
        case "code": {
            const lines = String(block.code || "").split(/\r?\n/)
            let widest = 320
            for (let i = 0; i < lines.length; ++i)
                widest = Math.max(widest, codeTextMetrics.advanceWidth(lines[i]) + 20)
            return widest
        }
        case "image":
            return sizeFor(block.width || 0, block.height || 0, 320, 240, 320, 126).width
        case "imageGallery":
            return (block.images || []).length > 1 ? 260 : 128
        case "richPreview":
            return Math.max(
                measuredLineWidth(block.title || "Vídeo compartilhado", naturalTextMetrics),
                measuredLineWidth(block.description || "", naturalTextMetrics),
                320
            )
        case "systemEvent": {
            const event = block.event || ({})
            return measuredLineWidth(event.detail || event.title || event.kind || "Atividade da conversa", naturalTextMetrics)
        }
        default:
            return measuredLineWidth(plainBlockText(block), naturalTextMetrics)
        }
    }

    function intrinsicContentWidth() {
        let widest = 0
        for (let i = 0; i < blocks.length; ++i)
            widest = Math.max(widest, intrinsicBlockWidth(blocks[i]))
        // The plain body may contain a flattened copy of quote and attachment
        // metadata. Measure only rendered blocks when they exist, otherwise
        // the fallback delegate created by readContent() is the visible source.
        if (widest === 0 && !hasMediaOnlyContent() && fallbackText.trim().length)
            widest = measuredLineWidth(localizeBackendText(fallbackText), naturalTextMetrics)
        if (attachments.length) widest = Math.max(widest, 230)
        return Math.min(800, Math.max(40, Math.ceil(widest)))
    }

    function updateNaturalWidth() {
        naturalWidth = intrinsicContentWidth()
    }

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
                blocks = [{ kind: "text", text: localizeBackendText(fallbackText) }]
            updateNaturalWidth()
        } catch (error) {
            blocks = fallbackText.length ? [{ kind: "text", text: localizeBackendText(fallbackText) }] : []
            attachments = []
            updateNaturalWidth()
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
            if (segment.kind === "mention") {
                const displayName = String(segment.text || "").replace(/^@/, "")
                const userId = String(segment.userId || "")
                const canOpenProfile = userId.length > 0 && !/^@?(everyone|todos)$/i.test(displayName)
                if (canOpenProfile) {
                    const href = "profile:" + encodeURIComponent(userId) + "?name=" + encodeURIComponent(displayName)
                    return "<a href=\"" + escapeHtml(href) + "\" style=\"color:#b4adff;font-weight:600;text-decoration:none\">" + text + "</a>"
                }
                return "<span style=\"color:#b4adff;font-weight:600\">" + text + "</span>"
            }
            if (segment.kind === "link") {
                const url = String(segment.url || "")
                if (/^https?:\/\//i.test(url) && !/@/.test(url.split("/")[2] || ""))
                    return "<a href=\"" + escapeHtml(url) + "\" style=\"color:#9b96ff;text-decoration:underline\">" + text + "</a>"
            }
            return text
        }).join("")
    }
    function handleInlineLink(link) {
        if (link.indexOf("profile:") === 0) {
            const nameMarker = link.indexOf("?name=")
            if (nameMarker < 0) return
            const userId = decodeURIComponent(link.slice(8, nameMarker))
            const displayName = decodeURIComponent(link.slice(nameMarker + 6))
            if (userId.length && displayName.length) profileRequested(userId, displayName)
            return
        }
        if (/^https?:\/\//i.test(link)) root.linkActivated(link)
    }
    function sharePointFileUrl(value) {
        return UrlSecurity.sharePointFileUrl(value)
    }
    function openSharedFile(value) {
        attachmentIssue = ""
        const safeUrl = sharePointFileUrl(value)
        if (!safeUrl) {
            attachmentIssue = tr("message-content.openFileFailed", "Não foi possível abrir este arquivo compartilhado.")
            return
        }
        if (!Qt.openUrlExternally(safeUrl))
            attachmentIssue = tr("message-content.openFileFailed", "Não foi possível abrir este arquivo compartilhado.")
    }
    Component.onCompleted: readContent()
    onContentJsonChanged: readContent()
    onFallbackTextChanged: readContent()

    // Keep intrinsic width independent of the assigned parent width. The
    // message bubble chooses its width from this value, then this item's
    // ColumnLayout wraps its children to that assigned width. Deriving width
    // from contentColumn.implicitWidth creates a feedback loop through wrapped
    // Text children and can repeatedly incubate delegates in Qt 6.
    implicitWidth: naturalWidth
    implicitHeight: contentColumn.implicitHeight

    FontMetrics {
        id: naturalTextMetrics
        font.family: root.fontFamily
        font.pixelSize: 14
    }

    onFontFamilyChanged: updateNaturalWidth()
    FontMetrics {
        id: codeTextMetrics
        font.family: Qt.platform.os === "osx" ? "Menlo" : "monospace"
        font.pixelSize: 12
    }
    FontMetrics {
        id: quoteHeaderMetrics
        font.family: root.fontFamily
        font.pixelSize: 11
        font.weight: Font.DemiBold
    }
    FontMetrics {
        id: quotePreviewMetrics
        font.family: root.fontFamily
        font.pixelSize: 14
    }

    ColumnLayout {
        id: contentColumn
        width: root.width
        spacing: 4

        Repeater {
            model: root.blocks
            delegate: Loader {
                id: blockLoader
                required property var modelData
                Layout.fillWidth: true
                Layout.minimumWidth: 0
                Layout.minimumHeight: {
                    const kind = modelData && modelData.kind
                    if (["inline", "text", "link", "mention"].includes(kind))
                        return root.textBlockHeight(item)
                    return 0
                }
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

        Text {
            visible: root.attachmentIssue.length > 0
            text: root.attachmentIssue
            color: root.warningColor
            font.pixelSize: 10
            wrapMode: Text.Wrap
            Layout.fillWidth: true
        }
    }

    Component {
        id: inlineBlock
        Text {
            id: inlineText
            property var block: ({})
            text: root.inlineHtml(block.segments)
            color: root.textColor
            font.family: root.fontFamily
            font.pixelSize: 14
            lineHeight: root.bodyLineHeight
            lineHeightMode: Text.FixedHeight
            wrapMode: Text.Wrap
            textFormat: Text.RichText
            onLinkActivated: function(link) { root.handleInlineLink(link) }
            HoverHandler {
                cursorShape: inlineText.hoveredLink.startsWith("profile:")
                    || inlineText.hoveredLink.length > 0
                    ? Qt.PointingHandCursor : Qt.ArrowCursor
            }
            Layout.fillWidth: true
            Layout.minimumWidth: 0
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
            lineHeight: root.bodyLineHeight
            lineHeightMode: Text.FixedHeight
            wrapMode: Text.Wrap
            textFormat: block.html ? Text.RichText : Text.PlainText
            Layout.fillWidth: true
            Layout.minimumWidth: 0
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
            implicitHeight: quoteColumn.implicitHeight + 12
            radius: 4
            color: root.quoteBackgroundColor
            border.width: 1
            border.color: root.quoteBorderColor
            Layout.fillWidth: true
            HoverHandler { cursorShape: Qt.PointingHandCursor }
            TapHandler { onTapped: root.quoteActivated(String(block.messageId || "")) }
            RowLayout {
                anchors.fill: parent
                anchors.rightMargin: 12
                spacing: 12
                Rectangle { Layout.fillHeight: true; Layout.preferredWidth: 4; Layout.minimumWidth: 4; Layout.maximumWidth: 4; radius: 2; color: root.quoteAccentColor }
                ColumnLayout {
                    id: quoteColumn
                    Layout.fillWidth: true
                    spacing: 2
                    Text { text: (block.senderName || "Mensagem citada") + (block.time ? " · " + block.time : ""); color: root.mutedColor; font.family: root.fontFamily; font.pixelSize: 11; font.weight: Font.DemiBold; lineHeight: 16; lineHeightMode: Text.FixedHeight; Layout.fillWidth: true; elide: Text.ElideRight }
                    Text { text: block.preview || ""; color: root.textColor; font.family: root.fontFamily; font.pixelSize: 14; lineHeight: root.bodyLineHeight; lineHeightMode: Text.FixedHeight; wrapMode: Text.Wrap; maximumLineCount: 2; elide: Text.ElideRight; Layout.fillWidth: true }
                }
            }
        }
    }
    Component {
        id: codeBlock
        Rectangle {
            id: codePanel
            property var block: ({})
            function measuredCodeWidth() {
                const lines = String(block.code || "").split(/\r?\n/)
                let widest = 0
                for (let i = 0; i < lines.length; ++i)
                    widest = Math.max(widest, codeFontMetrics.advanceWidth(lines[i]))
                return widest
            }
            // Code samples should retain a readable message width even when
            // their longest line is short. The containing message/layout still
            // caps this preferred size, so narrow windows remain responsive.
            implicitWidth: Math.min(800, Math.max(320, codeColumn.implicitWidth, measuredCodeWidth() + 20))
            implicitHeight: codeColumn.implicitHeight
            color: Qt.alpha(root.surfaceColor, 0.9)
            radius: 7
            border.color: root.borderColor
            Layout.fillWidth: true
            Layout.minimumWidth: 0
            Layout.preferredWidth: implicitWidth
            Layout.maximumWidth: root.width > 0 ? root.width : 800
            FontMetrics { id: codeFontMetrics; font: codeText.font }
            ColumnLayout {
                id: codeColumn
                anchors.fill: parent
                spacing: 0
                RowLayout {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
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
                Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.borderColor }
                Flickable {
                    Layout.fillWidth: true
                    Layout.minimumWidth: 0
                    Layout.preferredHeight: codeText.implicitHeight + 18
                    contentWidth: Math.max(width, codePanel.measuredCodeWidth() + 20)
                    contentHeight: codeText.implicitHeight + 18
                    flickableDirection: Flickable.HorizontalFlick
                    boundsBehavior: Flickable.StopAtBounds
                    clip: true
                    TextEdit { id: codeText; x: 10; y: 8; width: Math.max(parent.width - 20, codePanel.measuredCodeWidth()); text: block.code || ""; color: root.textColor; font.family: Qt.platform.os === "osx" ? "Menlo" : "monospace"; font.pixelSize: 12; wrapMode: TextEdit.NoWrap; readOnly: true; selectByMouse: true; selectByKeyboard: true }
                    ScrollBar.horizontal: ScrollBar { policy: ScrollBar.AsNeeded; height: 5 }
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
            sourceDescriptor: block.source || ({})
            messageChatId: root.messageChatId
            messageId: root.messageId
            altText: block.alt || ""
            naturalWidth: block.width || 0
            naturalHeight: block.height || 0
            galleryItems: [block]
            catalog: root.catalog
            surfaceColor: root.surfaceColor
            borderColor: root.borderColor
            iconTone: root.iconTone
            onDownloadRequested: function(url) { root.attachmentAction("download", url) }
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
                    sourceDescriptor: modelData.source || ({})
                    messageChatId: root.messageChatId
                    messageId: root.messageId
                    altText: modelData.alt || ""
                    naturalWidth: modelData.width || 0
                    naturalHeight: modelData.height || 0
                    gallery: true
                    galleryIndex: index
                    galleryItems: block.images || []
                    catalog: root.catalog
                    surfaceColor: root.surfaceColor
                    borderColor: root.borderColor
                    iconTone: root.iconTone
                    onDownloadRequested: function(url) { root.attachmentAction("download", url) }
                    Layout.preferredWidth: implicitWidth
                    Layout.preferredHeight: implicitHeight
                }
            }
        }
    }
    Component {
        id: attachmentBlock
        Rectangle {
            property var attachment: ({})
            readonly property string attachmentName: attachment.name || attachment.fileName || "Arquivo compartilhado"
            readonly property string contentType: (attachment.contentType || attachment.contenttype || "").toLowerCase()
            readonly property string path: attachment.path || attachment.url || ""
            readonly property string sharedUrl: attachment.webUrl || attachment.contentUrl || ""
            readonly property bool isReference: contentType === "reference"
            readonly property bool playableMedia: (contentType.startsWith("video/") || contentType.startsWith("audio/")) && /^(file:|qrc:|assets\/)/i.test(path)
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
                FluentIcon { name: contentType.startsWith("video/") ? "Video20Filled" : contentType === "application/pdf" || attachmentName.toLowerCase().endsWith(".pdf") ? "DocumentTextRegular" : "DocumentRegular"; tone: root.iconTone; iconSize: 17 }
                ColumnLayout { Layout.fillWidth: true; spacing: 1
                    Text { text: attachmentName; color: root.textColor; font.pixelSize: 12; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                    Text { text: contentType || "Arquivo compartilhado"; color: root.mutedColor; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                }
                ToolButton {
                    implicitWidth: 30
                    display: AbstractButton.IconOnly
                    contentItem: FluentIcon { name: isReference || contentType === "application/pdf" || attachmentName.toLowerCase().endsWith(".pdf") ? "OpenRegular" : contentType.startsWith("video/") || contentType.startsWith("audio/") ? "PlayFilled" : "ArrowDownloadRegular"; tone: root.iconTone; iconSize: 16 }
                    Accessible.name: isReference ? root.tr("message-content.openFile", "Abrir arquivo") : root.tr("message-content.download", "Baixar arquivo")
                    onClicked: {
                        if (isReference) root.openSharedFile(sharedUrl)
                        else if (contentType === "application/pdf" || attachmentName.toLowerCase().endsWith(".pdf")) pdfDialog.open()
                        else if (contentType.startsWith("video/") || contentType.startsWith("audio/")) mediaDialog.open()
                        else root.attachmentAction("download", attachmentName)
                    }
                }
            }
            Dialog {
                id: pdfDialog
                parent: Overlay.overlay
                anchors.centerIn: parent
                modal: true
                width: Math.min(root.width * 0.9, 1100)
                height: Math.min(root.height * 0.9, 760)
                title: attachmentName
                standardButtons: Dialog.Close
                background: Rectangle { color: root.surfaceColor; radius: 8; border.color: root.borderColor }
                contentItem: ColumnLayout {
                    spacing: 8
                    RowLayout {
                        Layout.fillWidth: true
                        Text { text: pdfDocument.status === PdfDocument.Ready ? (pdfView.currentPage + 1) + " / " + pdfDocument.pageCount : pdfDocument.error ? "Falha ao abrir o PDF" : "Carregando PDF…"; color: root.textColor; Layout.fillWidth: true }
                            ToolButton { text: "−"; onClicked: pdfView.renderScale = Math.max(0.5, pdfView.renderScale - 0.1) }
                            ToolButton { text: "+"; onClicked: pdfView.renderScale = Math.min(2.5, pdfView.renderScale + 0.1) }
                        ToolButton {
                            display: AbstractButton.IconOnly
                            Accessible.name: root.tr("message-content.download", "Baixar arquivo")
                            ToolTip.text: root.tr("message-content.download", "Baixar arquivo")
                            ToolTip.visible: hovered
                            contentItem: FluentIcon { name: "ArrowDownloadRegular"; tone: root.iconTone; iconSize: 16 }
                            onClicked: root.attachmentAction("download", attachmentName)
                        }
                    }
                    PdfMultiPageView { id: pdfView; Layout.fillWidth: true; Layout.fillHeight: true; document: pdfDocument; renderScale: 1.0 }
                }
                PdfDocument { id: pdfDocument; source: (contentType === "application/pdf" || attachmentName.toLowerCase().endsWith(".pdf")) && path.length ? Qt.resolvedUrl(path) : "" }
            }
            Dialog {
                id: mediaDialog
                parent: Overlay.overlay
                anchors.centerIn: parent
                modal: true
                width: Math.min(root.width * 0.85, 880)
                height: Math.min(root.height * 0.82, 560)
                title: attachmentName
                standardButtons: Dialog.Close
                background: Rectangle { color: root.surfaceColor; radius: 8; border.color: root.borderColor }
                contentItem: ColumnLayout {
                    spacing: 10
                    Item {
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        VideoOutput { id: videoOutput; anchors.fill: parent; visible: contentType.startsWith("video/") }
                        Text { anchors.centerIn: parent; visible: !playableMedia || mediaPlayer.error !== MediaPlayer.NoError; text: root.tr("message-content.mediaUnavailable", "Prévia de mídia indisponível."); color: root.mutedColor; font.pixelSize: 12 }
                    }
                    RowLayout {
                        Layout.fillWidth: true
                        ToolButton { text: mediaPlayer.playbackState === MediaPlayer.PlayingState ? "Ⅱ" : "▶"; onClicked: mediaPlayer.playbackState === MediaPlayer.PlayingState ? mediaPlayer.pause() : mediaPlayer.play() }
                        Slider { Layout.fillWidth: true; from: 0; to: Math.max(1, mediaPlayer.duration); value: mediaPlayer.position; onMoved: mediaPlayer.position = value }
                        Text { text: mediaPlayer.duration > 0 ? Math.floor(mediaPlayer.position / 1000) + "s" : "—"; color: root.mutedColor; font.pixelSize: 10 }
                    }
                }
                MediaPlayer { id: mediaPlayer; source: playableMedia ? Qt.resolvedUrl(path) : ""; videoOutput: videoOutput; audioOutput: AudioOutput {} }
                onClosed: mediaPlayer.stop()
            }
        }
    }
}
