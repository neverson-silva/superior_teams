.pragma library

function rowsDiffer(existing, desired) {
    const roles = Object.keys(desired)
    for (let i = 0; i < roles.length; ++i) {
        const role = roles[i]
        if (existing[role] !== desired[role]) return true
    }
    return false
}

// Reconcile a ListModel by stable row key. This keeps unchanged delegates alive
// and avoids clearing/recreating the whole chat list for every data refresh.
function reconcileRows(model, desiredRows) {
    const desiredKeys = new Set()
    for (let i = 0; i < desiredRows.length; ++i)
        desiredKeys.add(desiredRows[i].rowKey)

    for (let i = model.count - 1; i >= 0; --i) {
        if (!desiredKeys.has(model.get(i).rowKey)) model.remove(i)
    }

    for (let targetIndex = 0; targetIndex < desiredRows.length; ++targetIndex) {
        const desired = desiredRows[targetIndex]
        if (targetIndex < model.count && model.get(targetIndex).rowKey === desired.rowKey) {
            if (rowsDiffer(model.get(targetIndex), desired)) model.set(targetIndex, desired)
            continue
        }

        let existingIndex = -1
        for (let searchIndex = targetIndex + 1; searchIndex < model.count; ++searchIndex) {
            if (model.get(searchIndex).rowKey === desired.rowKey) {
                existingIndex = searchIndex
                break
            }
        }
        if (existingIndex >= 0) {
            model.move(existingIndex, targetIndex, 1)
            if (rowsDiffer(model.get(targetIndex), desired)) model.set(targetIndex, desired)
        } else {
            model.insert(targetIndex, desired)
        }
    }

    while (model.count > desiredRows.length) model.remove(model.count - 1)
}
