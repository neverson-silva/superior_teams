.pragma library

function nonSelfMembers(members, currentUserId, limit) {
    const currentId = normalizeUserId(currentUserId)
    if (!currentId || !Array.isArray(members)) return []
    return members.filter(function(member) {
        return normalizeUserId(member && member.userId) !== currentId
    }).slice(0, Math.max(0, Number(limit) || 4))
}

function normalizeUserId(value) {
    return String(value || "").trim().replace(/^8:orgid:/i, "").toLowerCase()
}
