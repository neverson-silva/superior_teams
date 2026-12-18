use superiorteams_media_platform::classify_linux_vulkan_vendor;

#[test]
fn known_pci_vendor_ids_are_named_without_claiming_acceleration() {
    for (vendor_id, expected) in [
        (0x1002, "AMD"),
        (0x10de, "NVIDIA"),
        (0x8086, "Intel"),
        (0x13b5, "Arm"),
        (0x5143, "Qualcomm"),
    ] {
        assert_eq!(classify_linux_vulkan_vendor(vendor_id), expected);
    }
}

#[test]
fn unrecognized_vendor_ids_remain_explicitly_unknown() {
    assert_eq!(classify_linux_vulkan_vendor(0xffff_ffff), "Unknown");
}
