import QtQuick
import QtQuick.Controls
import QtQuick.Layouts
import "../"

Item {
    id: root
    required property var theme
    required property var catalog
    required property string localeCode
    required property string mockActionDescription
    required property bool dark
    required property string themeChoice
    required property bool showChatPreviews
    property string feedback: ""

    signal localeSelected(string localeCode)
    signal themeSelected(string themeChoice)
    signal chatPreviewsSelected(bool enabled)
    signal verifySessionRequested()
    signal connectAccountRequested()

    function tr(key, fallback, values) {
        let result = catalog && catalog[key] ? catalog[key] : fallback
        if (values) for (const name in values) result = result.split("{" + name + "}").join(String(values[name]))
        return result
    }

    ScrollView {
        id: settingsScroll
        anchors.fill: parent
        clip: true
        contentWidth: availableWidth
        ColumnLayout {
            width: Math.min(settingsScroll.availableWidth - 48, 900)
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 14
            ColumnLayout {
                Layout.fillWidth: true
                Layout.topMargin: 24
                spacing: 4
                Text { text: root.tr("settings.settings", "Configurações"); color: root.theme.appText; font.pixelSize: 21; font.weight: Font.DemiBold }
                Text { text: root.tr("settings.subtitle", "Conta e preferências do SuperiorTeams"); color: root.theme.muted; font.pixelSize: 11 }
            }
            Rectangle {
                Layout.fillWidth: true; Layout.preferredHeight: 94; radius: 10; color: root.theme.chatList; border.color: root.theme.line
                RowLayout {
                    anchors.fill: parent; anchors.margins: 16; spacing: 15
                    ColumnLayout {
                        Layout.fillWidth: true; spacing: 5
                        Text { text: root.tr("settings.language", "Idioma"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
                        Text { text: root.tr("settings.languageHelp", "Escolha o idioma da interface. A opção automática acompanha o idioma do sistema."); color: root.theme.muted; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
                    }
                    ComboBox {
                        Layout.preferredWidth: 205
                        model: [root.tr("settings.systemLanguage", "Automático (sistema)"), root.tr("settings.ptBR", "Português (Brasil)"), root.tr("settings.spanish", "Español"), root.tr("settings.english", "English (United States)"), root.tr("settings.french", "Français")]
                        currentIndex: ["Sistema", "pt-BR", "es", "en-US", "fr"].indexOf(root.localeCode)
                        onActivated: root.localeSelected(["Sistema", "pt-BR", "es", "en-US", "fr"][currentIndex])
                    }
                }
            }
            Rectangle {
                Layout.fillWidth: true; Layout.preferredHeight: 205; radius: 10; color: root.theme.chatList; border.color: root.theme.line
                ColumnLayout {
                    anchors.fill: parent; anchors.margins: 16; spacing: 10
                    RowLayout {
                        Layout.fillWidth: true; spacing: 10
                        FluentIcon { name: "ShieldCheckmarkRegular"; tone: "brand"; iconSize: 20 }
                        ColumnLayout {
                            Layout.fillWidth: true; spacing: 2
                            Text { text: root.tr("settings.account", "Conta e conexão"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
                            Text { text: root.mockActionDescription; color: root.theme.muted; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
                        }
                    }
                    Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 1; color: root.theme.line }
                    RowLayout {
                        Layout.fillWidth: true; spacing: 20
                        ColumnLayout {
                            Layout.fillWidth: true; spacing: 3
                            Text { text: root.tr("settings.sessionState", "Estado da sessão"); color: root.theme.muted; font.pixelSize: 9 }
                            Text { text: root.tr("settings.disconnected", "Desconectado"); color: root.theme.muted; font.pixelSize: 11; font.weight: Font.DemiBold }
                        }
                        ColumnLayout {
                            Layout.fillWidth: true; spacing: 3
                            Text { text: root.tr("settings.microsoftAccount", "Conta Microsoft"); color: root.theme.muted; font.pixelSize: 9 }
                            Text { text: "Neverson Bento · neverson@example.test"; color: root.theme.appText; font.pixelSize: 10; elide: Text.ElideRight; Layout.fillWidth: true }
                        }
                    }
                    Text { visible: root.feedback.length > 0; text: root.feedback; color: root.theme.muted; font.pixelSize: 9; wrapMode: Text.Wrap; Layout.fillWidth: true }
                    RowLayout {
                        spacing: 7
                        Button { text: root.tr("settings.verify", "Verificar sessão"); onClicked: root.verifySessionRequested() }
                        Button { text: root.tr("settings.signInAgain", "Entrar novamente"); onClicked: root.connectAccountRequested() }
                    }
                }
            }
            Rectangle {
                Layout.fillWidth: true; Layout.preferredHeight: 94; radius: 10; color: root.theme.chatList; border.color: root.theme.line
                RowLayout {
                    anchors.fill: parent; anchors.margins: 16; spacing: 12
                    FluentIcon { name: "DesktopToolboxRegular"; tone: "brand"; iconSize: 20 }
                    ColumnLayout {
                        Layout.fillWidth: true; spacing: 3
                        Text { text: root.tr("settings.appearance", "Aparência"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
                        Text { text: root.tr("settings.appearanceHelp", "Escolha o tema da interface."); color: root.theme.muted; font.pixelSize: 10 }
                    }
                    ComboBox {
                        Layout.preferredWidth: 180
                        model: [root.tr("settings.themeDark", "Escuro"), root.tr("settings.themeLight", "Claro"), root.tr("settings.themeClassic", "Clássico"), root.tr("settings.themeHighContrast", "Alto contraste"), root.tr("settings.themeSystem", "Automático (sistema)")]
                        currentIndex: ["dark", "light", "classic", "highContrast", "system"].indexOf(root.themeChoice)
                        onActivated: root.themeSelected(["dark", "light", "classic", "highContrast", "system"][currentIndex])
                    }
                }
            }
            Rectangle {
                Layout.fillWidth: true; Layout.preferredHeight: 100; radius: 10; color: root.theme.chatList; border.color: root.theme.line
                ColumnLayout {
                    anchors.fill: parent; anchors.margins: 16; spacing: 5
                    Text { text: root.tr("settings.chatMessages", "Chat e mensagens"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
                    Text { text: root.tr("settings.chatHelp", "Escolha se a lista de conversas deve exibir o conteúdo da mensagem mais recente."); color: root.theme.muted; font.pixelSize: 10 }
                    RowLayout {
                        Layout.fillWidth: true; Layout.topMargin: 3
                        ColumnLayout {
                            Layout.fillWidth: true; spacing: 2
                            Text { text: root.tr("settings.showPreviews", "Mostrar prévia das mensagens"); color: root.theme.appText; font.pixelSize: 10; font.weight: Font.DemiBold }
                            Text { text: root.tr("settings.showPreviewsHelp", "Controla o conteúdo mostrado nas conversas e seções."); color: root.theme.muted; font.pixelSize: 9 }
                        }
                        Switch { checked: root.showChatPreviews; onToggled: root.chatPreviewsSelected(checked) }
                    }
                }
            }
            Rectangle {
                Layout.fillWidth: true; Layout.preferredHeight: 94; Layout.bottomMargin: 24; radius: 10; color: root.theme.chatList; border.color: root.theme.line
                ColumnLayout {
                    anchors.fill: parent; anchors.margins: 16; spacing: 5
                    Text { text: root.tr("settings.dataPrivacy", "Dados e privacidade"); color: root.theme.appText; font.pixelSize: 13; font.weight: Font.DemiBold }
                    Text { text: root.mockActionDescription; color: root.theme.muted; font.pixelSize: 10; wrapMode: Text.Wrap; Layout.fillWidth: true }
                }
            }
        }
    }
}
