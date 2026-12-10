import QtQuick
import QtTest
import "../../qml/chat/ChatSectionProjection.js" as SectionProjection

TestCase {
    name: "ChatSectionProjection"

    function test_empty_remote_snapshot_keeps_local_fallback_sections() {
        const sections = SectionProjection.withFallbackSections([], "Favoritos", "Conversas")
        compare(sections.length, 2)
        compare(sections[0].id, "local:favorites")
        compare(sections[0].kind, "favorites")
        compare(sections[0].title, "Favoritos")
        compare(sections[1].id, "local:conversations")
        compare(sections[1].kind, "conversations")
        compare(sections[1].title, "Conversas")
    }

    function test_custom_only_snapshot_is_wrapped_in_fallback_sections() {
        const remote = [{ id: "folder-1", title: "Dont", kind: "custom", expanded: false, chatIds: ["chat-1"] }]
        const sections = SectionProjection.withFallbackSections(remote, "Favoritos", "Conversas")
        compare(sections.map(section => section.id).join(","), "local:favorites,folder-1,local:conversations")
        compare(sections[1].expanded, false)
        compare(sections[1].chatIds.join(","), "chat-1")
    }

    function test_existing_remote_fallback_kinds_are_not_duplicated() {
        const remote = [
            { id: "favorites", title: "Favoritos", kind: "favorites", expanded: true, chatIds: ["48:notes"] },
            { id: "recent", title: "Conversas", kind: "conversations", expanded: true, chatIds: [] }
        ]
        const sections = SectionProjection.withFallbackSections(remote, "Favoritos", "Conversas")
        compare(sections.length, 2)
        compare(sections[0].chatIds.join(","), "48:notes")
        compare(sections.map(section => section.id).join(","), "favorites,recent")
    }

    function test_self_chat_is_materialized_only_when_a_section_references_it() {
        const ordinary = [{ chatId: "chat-1", title: "Grupo" }]
        const withMembership = SectionProjection.includeSelfChatRow(
            ordinary,
            [{ id: "favorites", kind: "favorites", chatIds: ["48:notes"] }],
            "Neverson Bento da Silva",
            "5e4c6338-00af-4ad6-a8a3-34513dcd2fd3"
        )
        compare(withMembership.length, 2)
        compare(withMembership[1].chatId, "48:notes")
        compare(withMembership[1].title, "Neverson Bento da Silva")
        compare(withMembership[1].preview, "")
        compare(withMembership[1].group, false)
        compare(withMembership[1].profileId, "5e4c6338-00af-4ad6-a8a3-34513dcd2fd3")

        const withoutMembership = SectionProjection.includeSelfChatRow(ordinary, [], "Neverson")
        compare(withoutMembership.length, 1)
        compare(withoutMembership[0].chatId, "chat-1")

        const alreadyLoaded = SectionProjection.includeSelfChatRow(
            ordinary.concat([{ chatId: "48:notes", title: "Neverson" }]),
            [{ id: "favorites", kind: "favorites", chatIds: ["48:notes"] }],
            "Neverson"
        )
        compare(alreadyLoaded.length, 2)
    }
}
