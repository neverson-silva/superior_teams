use superiorteams_media_platform::linux_desktop_hint;
use superiorteams_media_platform::linux_model::Desktop;

#[test]
fn desktop_environment_is_only_classified_as_a_hint() {
    for (raw, expected) in [
        (Some("GNOME"), Desktop::Gnome),
        (Some("ubuntu:GNOME"), Desktop::Gnome),
        (Some("KDE:Plasma"), Desktop::Kde),
        (Some("sway"), Desktop::Wlroots),
        (Some("Hyprland"), Desktop::Wlroots),
        (Some("COSMIC"), Desktop::Other),
        (Some(""), Desktop::Unknown),
        (None, Desktop::Unknown),
    ] {
        assert_eq!(linux_desktop_hint(raw), expected, "input {raw:?}");
    }
}

#[test]
fn mixed_case_desktop_names_are_normalized() {
    assert_eq!(linux_desktop_hint(Some("KDE")), Desktop::Kde);
    assert_eq!(linux_desktop_hint(Some("sWaY")), Desktop::Wlroots);
}
