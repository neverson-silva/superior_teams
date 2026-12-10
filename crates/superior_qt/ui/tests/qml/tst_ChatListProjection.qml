import QtQuick
import QtTest
import "../../qml/chat/ChatListProjection.js" as ChatListProjection

TestCase {
    name: "ChatListProjection"

    ListModel { id: rows }
    SignalSpy { id: dataChangedSpy; target: rows; signalName: "dataChanged" }

    function test_reconciles_without_replacing_unchanged_rows() {
        const initial = [
            { rowKey: "chat:a", chatId: "a", title: "A", preview: "one" },
            { rowKey: "chat:b", chatId: "b", title: "B", preview: "two" }
        ]
        ChatListProjection.reconcileRows(rows, initial)
        compare(rows.count, 2)
        dataChangedSpy.clear()

        ChatListProjection.reconcileRows(rows, initial)
        compare(rows.count, 2)
        compare(dataChangedSpy.count, 0)

        ChatListProjection.reconcileRows(rows, [
            { rowKey: "chat:b", chatId: "b", title: "B", preview: "updated" },
            { rowKey: "chat:c", chatId: "c", title: "C", preview: "three" }
        ])
        compare(rows.count, 2)
        compare(rows.get(0).rowKey, "chat:b")
        compare(rows.get(0).preview, "updated")
        compare(rows.get(1).rowKey, "chat:c")
    }
}
