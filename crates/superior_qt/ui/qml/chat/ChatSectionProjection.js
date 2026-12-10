.pragma library

// React's ChatSectionsList always presents these two local fallback sections,
// even when the account has no remote folder of that kind.
function withFallbackSections(rows, favoritesTitle, conversationsTitle) {
    const sections = (Array.isArray(rows) ? rows : []).map(function(row) {
        const kind = row.kind === "favorites" || row.kind === "conversations" ? row.kind : "custom"
        return {
            id: row.id,
            title: row.title,
            kind: kind,
            expanded: row.expanded !== false,
            chatIds: Array.isArray(row.chatIds) ? row.chatIds : []
        }
    })

    if (!sections.some(function(section) { return section.kind === "favorites" })) {
        sections.unshift({
            id: "local:favorites",
            title: favoritesTitle,
            kind: "favorites",
            expanded: true,
            chatIds: []
        })
    }
    if (!sections.some(function(section) { return section.kind === "conversations" })) {
        sections.push({
            id: "local:conversations",
            title: conversationsTitle,
            kind: "conversations",
            expanded: true,
            chatIds: []
        })
    }
    return sections
}

// The React chat screen materializes Teams' self chat from section membership;
// it is not part of the ordinary conversation catalog.
function includeSelfChatRow(rows, sections, displayName, profileId) {
    const items = Array.isArray(rows) ? rows : []
    const hasSelfChatMembership = (Array.isArray(sections) ? sections : []).some(function(section) {
        return Array.isArray(section.chatIds) && section.chatIds.indexOf("48:notes") >= 0
    })
    if (!hasSelfChatMembership || items.some(function(row) { return row.chatId === "48:notes" })) return items

    const title = String(displayName || "").trim() || "Conta"
    const initials = title.split(/\s+/).slice(0, 2).map(function(word) { return word.charAt(0) }).join("").toUpperCase()
    return items.concat([{
        chatId: "48:notes",
        title: title,
        preview: "",
        initials: initials || "?",
        tint: "#7772b4",
        time: "",
        unread: "",
        unreadKnown: false,
        lastMessageAt: "",
        group: false,
        muted: false,
        section: "",
        presence: "",
        draft: false,
        mention: false,
        meeting: false,
        activeMeeting: false,
        effectiveActivityAt: "",
        catalogOrder: Number.MAX_SAFE_INTEGER,
        hasCustomAvatar: false,
        membersJson: "[]",
        typingNames: "",
        profileId: String(profileId || "").trim()
    }])
}
