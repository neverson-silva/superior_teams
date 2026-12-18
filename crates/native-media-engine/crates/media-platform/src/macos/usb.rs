use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString};
use objc2_io_kit::{
    IOIteratorNext, IOObjectRelease, IORegistryEntryCreateCFProperty, IOServiceGetMatchingServices,
    IOServiceMatching, io_iterator_t, io_object_t, kIOReturnSuccess,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct UsbCameraIdentity {
    location_id: u32,
    vendor_id: u32,
    product_id: u32,
}

impl UsbCameraIdentity {
    fn from_avfoundation_unique_id(unique_id: &str) -> Option<Self> {
        let packed = u64::from_str_radix(unique_id.strip_prefix("0x")?, 16).ok()?;
        // AVFoundation encodes USB cameras as locationID + vendorID + productID.
        // Keep this parser conservative: non-USB and differently formatted IDs
        // fall back to AVFoundation's own connection signals.
        let location_id = u32::try_from(packed >> 32).ok()?;
        let vendor_id = u32::try_from((packed >> 16) & 0xffff).ok()?;
        let product_id = u32::try_from(packed & 0xffff).ok()?;
        (location_id != 0 && vendor_id != 0 && product_id != 0).then_some(Self {
            location_id,
            vendor_id,
            product_id,
        })
    }
}

struct IoObject(io_object_t);

impl Drop for IoObject {
    fn drop(&mut self) {
        if self.0 != 0 {
            IOObjectRelease(self.0);
        }
    }
}

/// Returns whether an AVFoundation USB camera still exists in the live IOKit
/// registry. `None` means the unique ID is not a recognized USB ID or IOKit
/// could not enumerate devices, so callers should retain AVFoundation fallback
/// behavior.
pub(super) fn usb_camera_is_present(unique_id: &str) -> Option<bool> {
    let identity = UsbCameraIdentity::from_avfoundation_unique_id(unique_id)?;
    let matching = unsafe { IOServiceMatching(c"IOUSBHostDevice".as_ptr()) }?;
    let matching: CFRetained<CFDictionary> = unsafe { CFRetained::cast_unchecked(matching) };
    let mut iterator: io_iterator_t = 0;
    // SAFETY: IOKit consumes the matching dictionary. Port 0 is the documented
    // default main port, and `iterator` is a valid out pointer.
    let result = unsafe { IOServiceGetMatchingServices(0, Some(matching), &mut iterator) };
    if result != kIOReturnSuccess {
        return None;
    }
    if iterator == 0 {
        return Some(false);
    }
    let iterator = IoObject(iterator);

    loop {
        let service = IOIteratorNext(iterator.0);
        if service == 0 {
            return Some(false);
        }
        let service = IoObject(service);
        let service_location = registry_number(service.0, "locationID");
        let service_vendor = registry_number(service.0, "idVendor");
        let service_product = registry_number(service.0, "idProduct");
        if service_location == Some(identity.location_id)
            && service_vendor == Some(identity.vendor_id)
            && service_product == Some(identity.product_id)
        {
            return Some(true);
        }
    }
}

fn registry_number(service: io_object_t, name: &'static str) -> Option<u32> {
    let key = CFString::from_static_str(name);
    // SAFETY: IOKit returns a retained CF representation of the named registry
    // property. The result is checked as CFNumber before reading its value.
    let value = unsafe { IORegistryEntryCreateCFProperty(service, Some(&key), None, 0) }?;
    let value = value.downcast::<CFNumber>().ok()?;
    u32::try_from(value.as_i32()?).ok()
}
