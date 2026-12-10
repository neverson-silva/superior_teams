import QtQuick
import QtTest
import "../../qml/chat"

TestCase {
    name: "ChatSectionManagerDialog"

    QtObject {
        id: testTheme
        property color panel: "#292929"
        property color line: "#525252"
        property color surface1: "#1f1f1f"
        property color surface2: "#333333"
        property color appText: "#ffffff"
        property color muted: "#aaaaaa"
        property color brand: "#7c79d8"
        property color danger: "#ff5b62"
    }

    ListModel {
        id: testSections
        ListElement { sectionId: "fav"; title: "Favoritos"; kind: "favorites"; expanded: true; chatIdsJson: "[]" }
        ListElement { sectionId: "custom"; title: "Projetos"; kind: "custom"; expanded: true; chatIdsJson: "[]" }
        ListElement { sectionId: "recent"; title: "Conversas"; kind: "conversations"; expanded: true; chatIdsJson: "[]" }
    }

    Component {
        id: managerComponent
        ChatSectionManagerDialog {
            theme: testTheme
            catalog: ({})
            sectionsModel: testSections
            saving: false
            issue: ""
        }
    }

    SignalSpy { id: changeSpy; signalName: "changeRequested" }

    function test_reorder_uses_the_adjacent_server_section() {
        const dialog = createTemporaryObject(managerComponent, this)
        verify(dialog !== null)
        changeSpy.target = dialog
        dialog.sectionId = "custom"
        dialog.moveTo(0)
        compare(changeSpy.count, 1)
        compare(changeSpy.signalArguments[0][0].kind, "moveSection")
        compare(changeSpy.signalArguments[0][0].sectionId, "custom")
        compare(changeSpy.signalArguments[0][0].targetId, "fav")
        dialog.destroy()
    }
}
