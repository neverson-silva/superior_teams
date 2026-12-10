.pragma library

// The Rust/Qt bridge sends stable issue keys rather than localized prose.
// Resolve the key at the point of display so changing locale updates errors too.
function format(raw, catalog) {
    if (!raw) return ""
    let issue
    try { issue = JSON.parse(String(raw)) } catch (error) {
        return catalog && catalog["errors.generic"] ? catalog["errors.generic"] : ""
    }
    if (!issue || typeof issue.key !== "string")
        return catalog && catalog["errors.generic"] ? catalog["errors.generic"] : ""

    let message = catalog && catalog[issue.key]
            ? catalog[issue.key]
            : (catalog && catalog["errors.generic"] ? catalog["errors.generic"] : "")
    const params = issue.params || ({})
    for (const name in params)
        message = message.split("{" + name + "}").join(String(params[name]))
    return message
}
