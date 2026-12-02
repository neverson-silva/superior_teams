//! System-output capture through the native CoreAudio process-tap API.
//!
//! The tap is attached to a private aggregate input device. Audio is captured
//! by the same preallocated HAL Audio Unit pipeline as microphone input, but
//! this path never opens a physical microphone device.

use std::{
    ffi::{CStr, c_void},
    fmt,
    ptr::NonNull,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use coreaudio::audio_unit::macos_helpers::get_default_device_id;
use objc2::{AnyThread, available};
use objc2_core_audio::{
    AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap,
    AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress, CATapDescription,
    CATapMuteBehavior, kAudioAggregateDeviceClockDeviceKey, kAudioAggregateDeviceIsPrivateKey,
    kAudioAggregateDeviceMainSubDeviceKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceSubDeviceListKey, kAudioAggregateDeviceTapAutoStartKey,
    kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey,
    kAudioDevicePropertyDeviceIsAlive, kAudioDevicePropertyDeviceUID,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal, kAudioSubDeviceUIDKey,
    kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, kAudioTapPropertyFormat,
};
use objc2_core_audio_types::AudioStreamBasicDescription;
use objc2_core_foundation::{
    CFArray, CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_foundation::{NSArray, NSNumber, NSString};

use super::capture::{
    MacAudioBlock, MacAudioCapture, MacAudioCaptureConfig, MacAudioCaptureError,
    MacAudioCaptureMetrics,
};
use superiorteams_media_core::audio::AudioFormat;

static NEXT_AGGREGATE_UID: AtomicU64 = AtomicU64::new(1);

/// Captures the mixed output of processes playing through the system.
///
/// macOS 14.2 or later is required. Starting this capture may cause macOS to
/// present its system-audio recording privacy prompt. Merely constructing the
/// engine or inspecting its capabilities does not request that permission.
pub struct MacSystemAudioCapture {
    capture: MacAudioCapture,
    tap: Option<SystemAudioTap>,
}

impl MacSystemAudioCapture {
    /// Create a global stereo process tap and begin capturing its aggregate
    /// device. The captured signal remains unmuted at the output device.
    pub fn start(config: MacAudioCaptureConfig) -> Result<Self, MacSystemAudioCaptureError> {
        if !available!(macos = 14.2) {
            return Err(MacSystemAudioCaptureError::UnsupportedMacOsVersion);
        }

        let tap = SystemAudioTap::create()?;
        let input_format = tap.input_format()?;
        let capture = MacAudioCapture::start_system_audio_device(
            tap.aggregate_device_id,
            input_format,
            config,
        )
        .map_err(MacSystemAudioCaptureError::AudioCapture)?;
        Ok(Self {
            capture,
            tap: Some(tap),
        })
    }

    pub fn format(&self) -> AudioFormat {
        self.capture.format()
    }

    pub fn try_next_block(&self) -> Option<MacAudioBlock> {
        self.capture.try_next_block()
    }

    pub fn metrics(&self) -> MacAudioCaptureMetrics {
        self.capture.metrics()
    }

    /// Stop capture and destroy the private aggregate device and process tap.
    /// Repeated calls are safe.
    pub fn stop(&mut self) -> Result<(), MacSystemAudioCaptureError> {
        let capture_result = self
            .capture
            .stop()
            .map_err(MacSystemAudioCaptureError::AudioCapture);
        if !self.capture.is_stopped() {
            return capture_result.and(Err(MacSystemAudioCaptureError::AudioCapture(
                MacAudioCaptureError::CoreAudio {
                    operation: "retain system-audio tap because its IOProc is still registered",
                    status: -1,
                },
            )));
        }
        let tap_result = self.tap.as_mut().map_or(Ok(()), SystemAudioTap::stop);
        capture_result.and(tap_result)
    }
}

impl Drop for MacSystemAudioCapture {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct SystemAudioTap {
    tap_id: Option<AudioObjectID>,
    aggregate_device_id: AudioObjectID,
}

impl SystemAudioTap {
    fn create() -> Result<Self, MacSystemAudioCaptureError> {
        let output_device_id =
            get_default_device_id(false).ok_or(MacSystemAudioCaptureError::CoreAudio {
                operation: "find default output device for system-audio aggregate",
                status: -1,
            })?;
        let output_device_uid = device_uid(output_device_id)?;
        let excluded_processes = NSArray::<NSNumber>::new();
        // SAFETY: CoreAudio documents this initializer as accepting an array
        // of process object IDs to exclude. An empty list taps all output.
        let description = unsafe {
            CATapDescription::initStereoGlobalTapButExcludeProcesses(
                CATapDescription::alloc(),
                &excluded_processes,
            )
        };
        // SAFETY: These setters mutate the newly allocated tap description.
        // `Unmuted` keeps the device's normal audible output unchanged.
        unsafe {
            description.setName(&NSString::from_str("SuperiorTeams Native Media Engine"));
            description.setPrivate(true);
            description.setExclusive(true);
            description.setMuteBehavior(CATapMuteBehavior::Unmuted);
        }

        let mut tap_id = 0;
        // SAFETY: `description` remains alive for the call and `tap_id` is a
        // valid writable AudioObjectID slot.
        let status = unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut tap_id) };
        check_status("create system-audio process tap", status)?;
        if tap_id == 0 {
            return Err(MacSystemAudioCaptureError::CoreAudio {
                operation: "create system-audio process tap returned an invalid object ID",
                status: -1,
            });
        }

        let mut tap = Self {
            tap_id: Some(tap_id),
            aggregate_device_id: 0,
        };
        // SAFETY: The description is a valid Objective-C object returned by
        // its initializer; UUIDString returns an owned NSString.
        let tap_uid = unsafe { description.UUID().UUIDString() };
        let aggregate_uid = format!(
            "com.superiorteams.mediaengine.system-audio.{}.{}",
            std::process::id(),
            NEXT_AGGREGATE_UID.fetch_add(1, Ordering::Relaxed)
        );
        let aggregate_properties =
            aggregate_properties(&tap_uid, &aggregate_uid, &output_device_uid);
        let mut aggregate_device_id = 0;
        // SAFETY: The dictionary contains CoreFoundation objects under the
        // documented aggregate-device keys; output points to a valid slot.
        let status = unsafe {
            AudioHardwareCreateAggregateDevice(
                &aggregate_properties,
                NonNull::from(&mut aggregate_device_id),
            )
        };
        if let Err(error) = check_status("create system-audio aggregate device", status) {
            let _ = tap.stop();
            return Err(error);
        }
        if aggregate_device_id == 0 {
            let _ = tap.stop();
            return Err(MacSystemAudioCaptureError::CoreAudio {
                operation: "create system-audio aggregate device returned an invalid object ID",
                status: -1,
            });
        }
        tap.aggregate_device_id = aggregate_device_id;
        tap.wait_until_aggregate_alive()?;
        Ok(tap)
    }

    fn stop(&mut self) -> Result<(), MacSystemAudioCaptureError> {
        if self.aggregate_device_id != 0 {
            // SAFETY: This ID was returned by AudioHardwareCreateAggregateDevice.
            check_status("destroy system-audio aggregate device", unsafe {
                AudioHardwareDestroyAggregateDevice(self.aggregate_device_id)
            })?;
            self.aggregate_device_id = 0;
        }
        if let Some(tap_id) = self.tap_id {
            // SAFETY: This ID was returned by AudioHardwareCreateProcessTap.
            check_status("destroy system-audio process tap", unsafe {
                AudioHardwareDestroyProcessTap(tap_id)
            })?;
            self.tap_id = None;
        }
        Ok(())
    }

    fn input_format(&self) -> Result<AudioStreamBasicDescription, MacSystemAudioCaptureError> {
        let tap_id = self.tap_id.ok_or(MacSystemAudioCaptureError::CoreAudio {
            operation: "read system-audio tap format after tap destruction",
            status: -1,
        })?;
        let mut address = AudioObjectPropertyAddress {
            mSelector: kAudioTapPropertyFormat,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let mut description = AudioStreamBasicDescription {
            mSampleRate: 0.0,
            mFormatID: 0,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: 0,
            mBytesPerFrame: 0,
            mChannelsPerFrame: 0,
            mBitsPerChannel: 0,
            mReserved: 0,
        };
        let mut data_size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
        // SAFETY: The property address selects the tap's documented ASBD;
        // output storage and byte size match that structure exactly.
        let status = unsafe {
            AudioObjectGetPropertyData(
                tap_id,
                NonNull::from(&mut address),
                0,
                std::ptr::null(),
                NonNull::from(&mut data_size),
                NonNull::from(&mut description).cast(),
            )
        };
        check_status("read system-audio tap format", status)?;
        if data_size as usize != std::mem::size_of::<AudioStreamBasicDescription>() {
            return Err(MacSystemAudioCaptureError::CoreAudio {
                operation: "read system-audio tap format returned an unexpected size",
                status: -1,
            });
        }
        Ok(description)
    }

    fn wait_until_aggregate_alive(&self) -> Result<(), MacSystemAudioCaptureError> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut address = AudioObjectPropertyAddress {
            mSelector: kAudioDevicePropertyDeviceIsAlive,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        loop {
            let mut is_alive = 0_u32;
            let mut data_size = std::mem::size_of::<u32>() as u32;
            // SAFETY: `is_alive` and its byte size are valid storage for the
            // documented UInt32 device-alive property.
            let status = unsafe {
                AudioObjectGetPropertyData(
                    self.aggregate_device_id,
                    NonNull::from(&mut address),
                    0,
                    std::ptr::null(),
                    NonNull::from(&mut data_size),
                    NonNull::from(&mut is_alive).cast(),
                )
            };
            check_status("query system-audio aggregate readiness", status)?;
            if data_size as usize == std::mem::size_of::<u32>() && is_alive != 0 {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(MacSystemAudioCaptureError::CoreAudio {
                    operation: "wait for system-audio aggregate to become alive",
                    status: -1,
                });
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for SystemAudioTap {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

fn device_uid(device_id: AudioObjectID) -> Result<String, MacSystemAudioCaptureError> {
    let mut address = AudioObjectPropertyAddress {
        mSelector: kAudioDevicePropertyDeviceUID,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut uid: *const CFString = std::ptr::null();
    let mut data_size = std::mem::size_of::<*const CFString>() as u32;
    // SAFETY: CoreAudio writes the UID CFString reference into valid pointer
    // storage and reports the size through `data_size`.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device_id,
            NonNull::from(&mut address),
            0,
            std::ptr::null(),
            NonNull::from(&mut data_size),
            NonNull::from(&mut uid).cast(),
        )
    };
    check_status("read default output device UID", status)?;
    let uid = NonNull::new(uid.cast_mut()).ok_or(MacSystemAudioCaptureError::CoreAudio {
        operation: "read default output device UID returned null",
        status: -1,
    })?;
    // SAFETY: CoreAudio returned a live CFString reference; retain it before
    // converting to an owned Rust string.
    let uid = unsafe { CFRetained::retain(uid) };
    Ok(uid.to_string())
}

fn aggregate_properties(
    tap_uid: &NSString,
    aggregate_uid: &str,
    output_device_uid: &str,
) -> CFRetained<CFDictionary> {
    let sub_tap = CFMutableDictionary::<CFString, CFType>::with_capacity(2);
    let drift_compensation = CFNumber::new_i32(1);
    set_cf_value(
        &sub_tap,
        kAudioSubTapUIDKey,
        tap_uid as *const NSString as *const c_void,
    );
    set_cf_value(
        &sub_tap,
        kAudioSubTapDriftCompensationKey,
        CFRetained::as_ptr(&drift_compensation)
            .cast::<c_void>()
            .as_ptr(),
    );
    let taps = CFArray::<CFMutableDictionary<CFString, CFType>>::from_objects(&[
        sub_tap.as_ref() as &CFMutableDictionary<CFString, CFType>
    ]);

    let output_device = CFMutableDictionary::<CFString, CFType>::with_capacity(1);
    set_cf_string(&output_device, kAudioSubDeviceUIDKey, output_device_uid);
    let output_devices = CFArray::<CFMutableDictionary<CFString, CFType>>::from_objects(&[
        output_device.as_ref() as &CFMutableDictionary<CFString, CFType>,
    ]);

    let properties = CFMutableDictionary::<CFString, CFType>::with_capacity(8);
    let private = CFNumber::new_i32(1);
    let tap_auto_start = CFNumber::new_i32(0);
    set_cf_string(
        &properties,
        kAudioAggregateDeviceNameKey,
        "SuperiorTeams System Audio Capture",
    );
    set_cf_string(&properties, kAudioAggregateDeviceUIDKey, aggregate_uid);
    set_cf_value(
        &properties,
        kAudioAggregateDeviceTapListKey,
        CFRetained::as_ptr(&taps).cast::<c_void>().as_ptr(),
    );
    // Apple's HAL header documents that a true tap-auto-start value makes
    // AudioDeviceStart wait until a tapped process first emits audio. Capture
    // must start before the loopback test submits its tone, so opt out of that
    // wait and let the IOProc receive silence until audio arrives.
    set_cf_value(
        &properties,
        kAudioAggregateDeviceTapAutoStartKey,
        CFRetained::as_ptr(&tap_auto_start)
            .cast::<c_void>()
            .as_ptr(),
    );
    set_cf_value(
        &properties,
        kAudioAggregateDeviceSubDeviceListKey,
        CFRetained::as_ptr(&output_devices)
            .cast::<c_void>()
            .as_ptr(),
    );
    set_cf_string(
        &properties,
        kAudioAggregateDeviceMainSubDeviceKey,
        output_device_uid,
    );
    set_cf_string(
        &properties,
        kAudioAggregateDeviceClockDeviceKey,
        output_device_uid,
    );
    set_cf_value(
        &properties,
        kAudioAggregateDeviceIsPrivateKey,
        CFRetained::as_ptr(&private).cast::<c_void>().as_ptr(),
    );
    // SAFETY: This dictionary uses CF type callbacks and all keys/values are
    // valid toll-free bridged CoreFoundation objects.
    unsafe { CFRetained::cast_unchecked::<CFDictionary>(properties) }
}

fn set_cf_string(dictionary: &CFMutableDictionary<CFString, CFType>, key: &CStr, value: &str) {
    let key = CFString::from_str(key.to_str().expect("CoreAudio keys are UTF-8"));
    let value = CFString::from_str(value);
    insert_cf_value(
        dictionary,
        key.as_ref(),
        &*value as *const CFString as *const c_void,
    );
}

fn set_cf_value(
    dictionary: &CFMutableDictionary<CFString, CFType>,
    key: &CStr,
    value: *const c_void,
) {
    let key = CFString::from_str(key.to_str().expect("CoreAudio keys are UTF-8"));
    insert_cf_value(dictionary, &key, value);
}

fn insert_cf_value(
    dictionary: &CFMutableDictionary<CFString, CFType>,
    key: &CFString,
    value: *const c_void,
) {
    // SAFETY: Both pointers refer to live CF objects, and the dictionary was
    // created with the standard retain/release callbacks for keys and values.
    unsafe {
        CFMutableDictionary::set_value(
            Some(dictionary.as_ref()),
            key as *const _ as *const c_void,
            value,
        );
    }
}

fn check_status(operation: &'static str, status: i32) -> Result<(), MacSystemAudioCaptureError> {
    if status == 0 {
        Ok(())
    } else {
        Err(MacSystemAudioCaptureError::CoreAudio { operation, status })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum MacSystemAudioCaptureError {
    UnsupportedMacOsVersion,
    CoreAudio {
        operation: &'static str,
        status: i32,
    },
    AudioCapture(MacAudioCaptureError),
}

impl fmt::Display for MacSystemAudioCaptureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedMacOsVersion => {
                formatter.write_str("system-audio capture requires macOS 14.2 or later")
            }
            Self::CoreAudio { operation, status } => {
                write!(
                    formatter,
                    "CoreAudio failed to {operation} (OSStatus {status})"
                )
            }
            Self::AudioCapture(error) => write!(formatter, "system-audio stream failed: {error}"),
        }
    }
}

impl std::error::Error for MacSystemAudioCaptureError {}
