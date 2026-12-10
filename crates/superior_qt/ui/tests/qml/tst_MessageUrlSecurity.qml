import QtQuick
import QtTest
import "../../qml/chat/MessageUrlSecurity.js" as UrlSecurity

TestCase {
    name: "MessageUrlSecurity"

    function test_trusted_sharepoint_hosts() {
        compare(UrlSecurity.sharePointFileUrl("https://tenant.sharepoint.com/sites/team/file.docx"), "https://tenant.sharepoint.com/sites/team/file.docx")
        compare(UrlSecurity.sharePointFileUrl("https://tenant.sharepoint.us/file"), "https://tenant.sharepoint.us/file")
        compare(UrlSecurity.sharePointFileUrl("https://1drv.ms/u/s!abc"), "https://1drv.ms/u/s!abc")
    }

    function test_rejects_untrusted_or_ambiguous_urls() {
        compare(UrlSecurity.sharePointFileUrl("http://tenant.sharepoint.com/file"), "")
        compare(UrlSecurity.sharePointFileUrl("https://sharepoint.com.attacker.example/file"), "")
        compare(UrlSecurity.sharePointFileUrl("https://tenant.sharepoint.com.attacker.example/file"), "")
        compare(UrlSecurity.sharePointFileUrl("https://user@tenant.sharepoint.com/file"), "")
        compare(UrlSecurity.sharePointFileUrl("https://tenant.sharepoint.com:443/file"), "")
        compare(UrlSecurity.sharePointFileUrl("javascript:alert(1)"), "")
    }
}
