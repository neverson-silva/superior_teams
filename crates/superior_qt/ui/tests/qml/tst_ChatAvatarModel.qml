import QtQuick
import QtTest
import "../../qml/chat/ChatAvatarModel.js" as AvatarModel

TestCase {
    name: "ChatAvatarModel"

    function test_excludes_signed_in_user_and_keeps_roster_order() {
        const members = [
            { userId: "8:orgid:me-1", displayName: "Eu" },
            { userId: "peer-1", displayName: "A" },
            { userId: "peer-2", displayName: "B" },
            { userId: "peer-3", displayName: "C" },
            { userId: "peer-4", displayName: "D" },
            { userId: "peer-5", displayName: "E" }
        ]
        const shown = AvatarModel.nonSelfMembers(members, "me-1", 4)
        compare(shown.map(member => member.userId).join(","), "peer-1,peer-2,peer-3,peer-4")
    }

    function test_waits_for_current_identity_and_normalizes_orgid_prefix() {
        const members = [{ userId: "8:orgid:me-1" }, { userId: "peer-1" }]
        compare(AvatarModel.nonSelfMembers(members, "", 4).length, 0)
        compare(AvatarModel.nonSelfMembers(members, "ME-1", 4).map(member => member.userId).join(","), "peer-1")
    }
}
