.pragma library

function sharePointFileUrl(value) {
    const candidate = String(value || "").trim()
    const match = /^https:\/\/([^/?#]+)(?:[/?#]|$)/i.exec(candidate)
    if (!match) return ""
    const authority = match[1]
    if (authority.indexOf("@") >= 0 || authority.indexOf(":") >= 0 || authority.endsWith(".")) return ""
    const host = authority.toLowerCase()
    const trustedDomains = ["sharepoint.com", "sharepoint.us", "sharepoint.cn", "sharepoint.de", "sharepoint-mil.us", "sharepoint-df.com", "1drv.ms"]
    const trusted = trustedDomains.some(function(domain) { return host === domain || host.endsWith("." + domain) })
    return trusted ? candidate : ""
}
