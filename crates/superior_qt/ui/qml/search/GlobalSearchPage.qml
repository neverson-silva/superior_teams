import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Item {
    id: root
    required property var app
    required property var theme
    required property var messageResults
    required property var peopleModel
    required property var conversationsModel
    required property var teamsModel
    required property var channelsModel
    required property var filesModel
    required property var eventsModel
    required property var translate
    required property var resultCount
    required property var messageMatches
    required property var textMatches
    required property var teamHasMatchingChannel

    function messageCount() {
        if (!["all", "messages"].includes(root.app.globalSearchCategory)) return 0
        let count = 0
        for (let i = 0; i < messageResults.count; ++i) {
            const item = messageResults.get(i)
            if (messageMatches(item.author, item.body, item.date, item.chatTitle)) ++count
        }
        return count
    }
    function peopleCount() {
        if (!["all", "people"].includes(root.app.globalSearchCategory)) return 0
        let count = 0
        for (let i = 0; i < peopleModel.count; ++i) {
            const item = peopleModel.get(i)
            if (textMatches(item.displayName + " " + item.role)) ++count
        }
        return count
    }
    function groupCount() {
        if (!["all", "groups"].includes(root.app.globalSearchCategory)) return 0
        let count = 0
        for (let i = 0; i < conversationsModel.count; ++i) {
            const item = conversationsModel.get(i)
            if (item.group && textMatches(item.title + " " + item.preview)) ++count
        }
        return count
    }
    function channelCount() {
        if (!["all", "channels"].includes(root.app.globalSearchCategory)) return 0
        let count = 0
        for (let i = 0; i < teamsModel.count; ++i) {
            const team = teamsModel.get(i)
            if (textMatches(team.name)) ++count
        }
        for (let i = 0; i < channelsModel.count; ++i) {
            const channel = channelsModel.get(i)
            if (textMatches(channel.teamName + " " + channel.name)) ++count
        }
        return count
    }
    function fileCount() {
        let count = 0
        for (let i = 0; i < filesModel.count; ++i) {
            const file = filesModel.get(i)
            const eligible = root.app.globalSearchCategory === "all"
                || (root.app.globalSearchCategory === "files" && file.category !== "Imagem")
                || (root.app.globalSearchCategory === "images" && file.category === "Imagem")
            if (eligible && textMatches(file.fileName)) ++count
        }
        return count
    }
    function meetingCount() {
        let count = 0
        for (let i = 0; i < eventsModel.count; ++i) {
            const event = eventsModel.get(i)
            if (["all", "meetings"].includes(root.app.globalSearchCategory) && (textMatches(event.title) || textMatches(event.people))) ++count
        }
        return count
    }
    function highlight(value) {
        const escaped = String(value).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
        const terms = root.app.searchText.trim().split(/\s+/).filter(Boolean).sort((a, b) => b.length - a.length)
        if (!terms.length) return escaped
        const safeTerms = terms.map((term) => term.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"))
        const matcher = new RegExp("(" + safeTerms.join("|") + ")", "ig")
        const c = root.theme.warningSubtle
        const highlightColor = "rgba(" + Math.round(c.r * 255) + "," + Math.round(c.g * 255) + "," + Math.round(c.b * 255) + "," + c.a + ")"
        return escaped.replace(matcher, "<span style=\"background-color: " + highlightColor + "; color: inherit\">$1</span>")
    }

    signal openMessageRequested(string chatTitle, int messageIndex)
    signal openPersonRequested(string displayName)
    signal openConversationRequested(string title)
    signal openChannelRequested(string teamName, string channelName)
    signal openMeetingRequested(string title, string eventId, string startsAt)

ColumnLayout { anchors.fill: parent; spacing: 0
                            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 68; color: root.app.panel
                                RowLayout { anchors.fill: parent; anchors.leftMargin: 20; anchors.rightMargin: 20; spacing: 11
                                    ToolButton { icon.source: "../assets/fluent/ArrowLeftRegular-" + (root.app.themeChoice === "highContrast" ? "brand" : root.app.dark ? "muted" : "light") + ".svg"; icon.width: 18; icon.height: 18; display: AbstractButton.IconOnly; palette.buttonText: root.app.secondary; ToolTip.text: root.translate("search.global.back", "Voltar"); ToolTip.visible: hovered; onClicked: root.app.page = "Chat" }
                                    ColumnLayout { Layout.fillWidth: true; spacing: 2
                                        Text { text: root.translate("search.global.results", "Resultados da pesquisa"); color: root.app.secondary; font.pixelSize: 9 }
                                        Text { text: root.app.searchText.trim().length ? root.app.searchText : root.translate("search.global.results", "Resultados da pesquisa"); color: root.app.ink; font.pixelSize: 15; font.weight: Font.DemiBold; elide: Text.ElideRight; Layout.fillWidth: true }
                                    }
                                    Text { text: root.translate("search.categories." + root.app.globalSearchCategory, root.app.globalSearchCategory === "all" ? "Todas" : root.app.globalSearchCategory === "messages" ? "Mensagens" : root.app.globalSearchCategory === "people" ? "Pessoas" : root.app.globalSearchCategory === "files" ? "Arquivos" : root.app.globalSearchCategory === "channels" ? "Canais" : root.app.globalSearchCategory === "groups" ? "Grupos" : root.app.globalSearchCategory === "meetings" ? "Reuniões" : "Imagens"); color: root.app.secondary; font.pixelSize: 10 }
                                }
                            }
                            RowLayout { Layout.fillWidth: true; Layout.preferredHeight: 48; Layout.leftMargin: 20; Layout.rightMargin: 20; spacing: 6
                                Repeater { model: [ { key: "all", label: root.translate("search.categories.all", "Todas") }, { key: "messages", label: root.translate("search.categories.messages", "Mensagens") }, { key: "files", label: root.translate("search.categories.files", "Arquivos") }, { key: "people", label: root.translate("search.categories.people", "Pessoas") }, { key: "channels", label: root.translate("search.categories.channels", "Canais") }, { key: "groups", label: root.translate("search.categories.groups", "Chats em grupo") }, { key: "meetings", label: root.translate("search.categories.meetings", "Reuniões") }, { key: "images", label: root.translate("search.categories.images", "Imagens") } ]
                                    delegate: Button { required property var modelData; text: modelData.label; highlighted: root.app.globalSearchCategory === modelData.key; font.pixelSize: 9; onClicked: root.app.globalSearchCategory = modelData.key }
                                }
                            }
                            Rectangle { visible: ["all", "messages"].includes(root.app.globalSearchCategory); Layout.fillWidth: true; Layout.preferredHeight: visible ? 44 : 0; color: "transparent"
                                RowLayout { anchors.fill: parent; anchors.leftMargin: 20; anchors.rightMargin: 20; spacing: 7
                                    Text { text: root.translate("search.global.filterBy", "Filtrar por"); color: root.app.secondary; font.pixelSize: 9 }
                                    TextField { Layout.preferredWidth: 130; placeholderText: root.translate("search.global.sender", "Remetente"); text: root.app.globalSearchSender; onTextChanged: root.app.globalSearchSender = text; font.pixelSize: 9 }
                                    TextField { Layout.preferredWidth: 115; placeholderText: root.translate("search.global.from", "De") + " · AAAA-MM-DD"; inputMask: "9999-99-99"; text: root.app.globalSearchAfter; onTextChanged: root.app.globalSearchAfter = text; font.pixelSize: 9 }
                                    TextField { Layout.preferredWidth: 115; placeholderText: root.translate("search.global.to", "Até") + " · AAAA-MM-DD"; inputMask: "9999-99-99"; text: root.app.globalSearchBefore; onTextChanged: root.app.globalSearchBefore = text; font.pixelSize: 9 }
                                }
                            }
                            Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.app.stroke }
                            ScrollView { id: globalSearchScroll; Layout.fillWidth: true; Layout.fillHeight: true; clip: true
                                ColumnLayout { width: globalSearchScroll.availableWidth - 40; anchors.horizontalCenter: parent.horizontalCenter; spacing: 8
                                    Text { visible: root.app.searchText.trim().length === 0; Layout.topMargin: 20; text: root.translate("search.flyout.search", "Pesquisar") + "…"; color: root.app.secondary; font.pixelSize: 11 }
                                    Text { visible: root.app.searchText.trim().length > 0 && root.resultCount() === 0; Layout.topMargin: 20; text: root.translate("search.global.noResults", "Nenhum resultado em {category}.", { category: root.translate("search.categories." + root.app.globalSearchCategory, "Todas").toLocaleLowerCase() }); color: root.app.secondary; font.pixelSize: 11 }
                                    Text { visible: root.messageCount() > 0; text: root.translate("search.global.messages", "Mensagens"); color: root.app.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 8 }
                                    Repeater { model: root.messageResults
                                        delegate: Rectangle { required property int messageIndex; required property string chatTitle; required property string author; required property string body; required property string time; required property string date; required property bool hasAttachment
                                            property bool matched: root.messageMatches(author, body, date, chatTitle)
                                            visible: matched && ["all", "messages"].includes(root.app.globalSearchCategory); Layout.fillWidth: true; Layout.preferredHeight: visible ? 91 : 0; radius: 8; color: root.app.panel; border.color: root.app.stroke
                                            ColumnLayout { anchors.fill: parent; anchors.margins: 10; spacing: 5
                                                RowLayout { Layout.fillWidth: true
                                                    Text { text: root.app.localizeBackendText(chatTitle); color: root.app.secondary; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                                                    Text { text: date + " · " + time; color: root.app.secondary; font.pixelSize: 8 }
                                                }
                                                RowLayout { Layout.fillWidth: true; spacing: 9
                                                    Rectangle { width: 30; height: 30; radius: 15; color: "#55a9c8"; Text { anchors.centerIn: parent; text: author.split(/\\s+/).map((part) => part[0]).slice(0,2).join("").toUpperCase(); color: "white"; font.pixelSize: 8; font.bold: true } }
                                                    ColumnLayout { Layout.fillWidth: true; spacing: 2
                                                        Text { text: root.app.localizeBackendText(author); color: root.app.ink; font.pixelSize: 9; font.weight: Font.DemiBold }
                                                        Text { text: root.app.localizeBackendText(root.highlight(body)); textFormat: Text.RichText; color: root.app.ink; font.pixelSize: 10; elide: Text.ElideRight; maximumLineCount: 2; wrapMode: Text.Wrap; Layout.fillWidth: true }
                                                    }
                                                    FluentIcon { visible: hasAttachment; name: "AttachRegular"; tone: "muted"; iconSize: 15 }
                                                }
                                            }
                                            MouseArea { anchors.fill: parent; onClicked: { root.openMessageRequested(chatTitle, messageIndex) } }
                                        }
                                    }
                                    Text { visible: root.peopleCount() > 0; text: root.translate("search.global.people", "Pessoas"); color: root.app.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 12 }
                                    Repeater { model: root.peopleModel
                                        delegate: Rectangle { required property string displayName; required property string role; required property string initials; required property string tint
                                            property bool eligible: root.app.globalSearchCategory === "all" || root.app.globalSearchCategory === "people"
                                            visible: eligible && root.textMatches(displayName + " " + role); Layout.fillWidth: true; Layout.preferredHeight: visible ? 58 : 0; radius: 8; color: root.app.panel; border.color: root.app.stroke
                                            RowLayout { anchors.fill: parent; anchors.leftMargin: 11; anchors.rightMargin: 10; spacing: 9
                                                Rectangle { width: 34; height: 34; radius: 17; color: tint; Text { anchors.centerIn: parent; text: initials; color: "white"; font.pixelSize: 9; font.bold: true } }
                                                ColumnLayout { Layout.fillWidth: true; spacing: 2
                                                    Text { text: displayName; color: root.app.ink; font.pixelSize: 10; font.weight: Font.DemiBold }
                                                    Text { text: role; color: root.app.secondary; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                                                }
                                                FluentIcon { name: "PersonRegular"; tone: "muted"; iconSize: 15 }
                                            }
                                            MouseArea { anchors.fill: parent; onClicked: { root.openPersonRequested(displayName) } }
                                        }
                                    }
                                    Text { visible: root.groupCount() > 0; text: root.translate("search.global.groupChats", "Chats em grupo"); color: root.app.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 12 }
                                    Repeater { model: root.conversationsModel
                                        delegate: Rectangle { required property int index; required property string title; required property string preview; required property bool group
                                            property bool eligible: (root.app.globalSearchCategory === "all" || root.app.globalSearchCategory === "groups") && group
                                            visible: eligible && root.textMatches(title + " " + preview); Layout.fillWidth: true; Layout.preferredHeight: visible ? 60 : 0; radius: 8; color: root.app.panel; border.color: root.app.stroke
                                            RowLayout { anchors.fill: parent; anchors.leftMargin: 11; anchors.rightMargin: 10; spacing: 9
                                                Rectangle { width: 31; height: 31; radius: group ? 8 : 16; color: "#7772b4"; Text { anchors.centerIn: parent; text: title.split(/\\s+/).map((part) => part[0]).slice(0,2).join("").toUpperCase(); color: "white"; font.pixelSize: 8; font.bold: true } }
                                                ColumnLayout { Layout.fillWidth: true; spacing: 2
                                                    Text { text: root.app.localizeBackendText(title); color: root.app.ink; font.pixelSize: 10; font.weight: Font.DemiBold }
                                                    Text { text: root.app.localizeBackendText(preview); color: root.app.secondary; font.pixelSize: 9; elide: Text.ElideRight; Layout.fillWidth: true }
                                                }
                                                FluentIcon { name: group ? "PeopleRegular" : "PersonRegular"; tone: "muted"; iconSize: 15 }
                                            }
                                            MouseArea { anchors.fill: parent; onClicked: root.openConversationRequested(title) }
                                        }
                                    }
                                    Text { visible: root.channelCount() > 0; text: root.translate("search.categories.channels", "Canais"); color: root.app.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 12 }
                                    Repeater { model: root.teamsModel
                                        delegate: ColumnLayout { id: teamResult; required property string name; required property string tint; Layout.fillWidth: true; spacing: 3
                                            property bool teamMatches: root.textMatches(name)
                                            visible: (root.app.globalSearchCategory === "all" || root.app.globalSearchCategory === "channels") && (teamMatches || root.teamHasMatchingChannel(name))
                                            Layout.preferredHeight: visible ? implicitHeight : 0
                                            Rectangle { visible: teamMatches; Layout.fillWidth: true; Layout.preferredHeight: visible ? 48 : 0; radius: 8; color: root.app.panel; border.color: root.app.stroke
                                                RowLayout { anchors.fill: parent; anchors.leftMargin: 11; spacing: 9
                                                    Rectangle { width: 28; height: 28; radius: 7; color: tint; Text { anchors.centerIn: parent; text: name.slice(0, 1); color: "white"; font.pixelSize: 10; font.bold: true } }
                                                    Text { text: name; color: root.app.ink; font.pixelSize: 10; font.weight: Font.DemiBold; Layout.fillWidth: true }
                                                    FluentIcon { name: "PeopleTeamRegular"; tone: "muted"; iconSize: 15 }
                                                }
                                            }
                                            Repeater { id: channelsRepeater; model: root.channelsModel
                                                delegate: Rectangle { required property string teamName; required property string name
                                                    property bool channelMatches: teamName === teamResult.name && root.textMatches(teamName + " " + name)
                                                    visible: channelMatches && (root.app.globalSearchCategory === "all" || root.app.globalSearchCategory === "channels"); Layout.fillWidth: true; Layout.preferredHeight: visible ? 40 : 0; radius: 7; color: root.app.panel; border.color: root.app.stroke
                                                    RowLayout { anchors.fill: parent; anchors.leftMargin: 15; spacing: 9
                                                        FluentIcon { name: "NumberSymbolRegular"; tone: "muted"; iconSize: 14 }
                                                        ColumnLayout { Layout.fillWidth: true; spacing: 2
                                                            Text { text: name; color: root.app.ink; font.pixelSize: 10; font.weight: Font.DemiBold }
                                                            Text { text: teamName; color: root.app.secondary; font.pixelSize: 8 }
                                                        }
                                                    }
                                                    MouseArea { anchors.fill: parent; onClicked: { root.openChannelRequested(teamName, name) } }
                                                }
                                            }
                                        }
                                    }
                                    Text { visible: root.fileCount() > 0; text: root.translate("search.categories.files", "Arquivos"); color: root.app.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 12 }
                                    Repeater { model: root.filesModel
                                        delegate: Rectangle { required property string fileName; required property string sender; required property string date; required property string category; visible: (root.app.globalSearchCategory === "all" || root.app.globalSearchCategory === "files" && category !== "Imagem" || root.app.globalSearchCategory === "images" && category === "Imagem") && root.textMatches(fileName); Layout.fillWidth: true; Layout.preferredHeight: visible ? 52 : 0; radius: 8; color: root.app.panel; border.color: root.app.stroke
                                            RowLayout { anchors.fill: parent; anchors.leftMargin: 10; spacing: 8
                                                FluentIcon { name: category === "Imagem" ? "ImageAddRegular" : "DocumentRegular"; tone: "brand"; iconSize: 16 }
                                                ColumnLayout { Layout.fillWidth: true; spacing: 2
                                                    Text { text: fileName; color: root.app.ink; font.pixelSize: 10 }
                                                    Text { text: sender + " · " + date; color: root.app.secondary; font.pixelSize: 8 }
                                                }
                                            }
                                        }
                                    }
                                    Text { visible: root.meetingCount() > 0; text: root.translate("search.categories.meetings", "Reuniões"); color: root.app.ink; font.pixelSize: 12; font.weight: Font.DemiBold; Layout.topMargin: 12 }
                                    Repeater { model: root.eventsModel
                                        delegate: Rectangle { required property string title; required property string people; required property string hour; required property string eventId; required property string startsAt; required property string dateLabel; visible: ["all", "meetings"].includes(root.app.globalSearchCategory) && (root.textMatches(title) || root.textMatches(people)); Layout.fillWidth: true; Layout.preferredHeight: visible ? 54 : 0; radius: 8; color: root.app.panel; border.color: root.app.stroke
                                            RowLayout { anchors.fill: parent; anchors.leftMargin: 11; spacing: 8
                                                FluentIcon { name: "CalendarMonthRegular"; tone: "brand"; iconSize: 17 }
                                                ColumnLayout { Layout.fillWidth: true; spacing: 2
                                                    Text { text: root.app.localizeBackendText(title); color: root.app.ink; font.pixelSize: 10; font.weight: Font.DemiBold }
                                                    Text { text: dateLabel + " · " + hour + (people.length ? " · " + people : ""); color: root.app.secondary; font.pixelSize: 8; elide: Text.ElideRight; Layout.fillWidth: true }
                                                }
                                            }
                                            MouseArea { anchors.fill: parent; onClicked: { root.openMeetingRequested(title, eventId, startsAt) } }
                                        }
                                    }
                                    Item { Layout.preferredHeight: 18 }
                                }
                            }
                        }
}
