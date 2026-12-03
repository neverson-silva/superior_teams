use std::ptr;
use std::slice;
use superiorteams_media_core::capability::{
    CapabilityRecord, CapabilityReport, EvidenceLevel, ResourceKind,
};
use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_TRANSFORM_FLAGS_Attribute,
    MF_VERSION, MFCreateAttributes, MFEnumDeviceSources, MFMediaType_Video, MFSTARTUP_FULL,
    MFShutdown, MFStartup, MFT_CATEGORY_VIDEO_DECODER, MFT_CATEGORY_VIDEO_ENCODER,
    MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE, MFT_ENUM_FLAG_LOCALMFT,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_ENUM_FLAG_TRANSCODE_ONLY,
    MFT_FRIENDLY_NAME_Attribute, MFT_REGISTER_TYPE_INFO, MFT_TRANSFORM_CLSID_Attribute,
    MFVideoFormat_H264, MFVideoFormat_HEVC,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::{Error, GUID, Result};

mod camera_capture;
mod codec_sessions;

pub use camera_capture::{
    MediaFoundationCameraCapture, MediaFoundationCameraCaptureConfig,
    MediaFoundationCameraCaptureError, MediaFoundationCameraCaptureMetrics,
    MediaFoundationCameraFrame, MediaFoundationD3d11Buffer, MediaFoundationD3dDeviceManager,
    MediaFoundationD3dPolicy, MediaFoundationVideoFormatRequest,
};
pub use codec_sessions::{
    MediaFoundationCodecConfig, MediaFoundationCodecDirection, MediaFoundationCodecError,
    MediaFoundationCodecFrame, MediaFoundationCodecMetrics, MediaFoundationCodecOutput,
    MediaFoundationCodecPolicy, MediaFoundationCodecSession, MediaFoundationCodecType,
    MediaFoundationEncodedPacket, MediaFoundationMftSelection,
};

/// Probe Windows Media Foundation camera registrations and H.264/HEVC MFT
/// registrations without activating hardware or creating capture/codec streams.
pub fn collect_host_report() -> CapabilityReport {
    let mut report = CapabilityReport::new("windows", std::env::consts::ARCH);

    let apartment = match ComApartment::initialize() {
        Ok(apartment) => apartment,
        Err(error) => {
            push_initialization_failure(&mut report, "COM", &error);
            return report;
        }
    };

    let runtime = match MediaFoundationRuntime::initialize() {
        Ok(runtime) => runtime,
        Err(error) => {
            push_initialization_failure(&mut report, "Media Foundation startup", &error);
            drop(apartment);
            return report;
        }
    };

    match enumerate_cameras() {
        Ok(records) => report.capabilities.extend(records),
        Err(error) => report.push(failed_record(
            ResourceKind::Camera,
            "media-foundation-camera-inventory",
            "MFEnumDeviceSources failed",
            &error,
        )),
    }

    for (resource, direction, category) in [
        (
            ResourceKind::VideoEncoder,
            MftDirection::Encoder,
            MFT_CATEGORY_VIDEO_ENCODER,
        ),
        (
            ResourceKind::VideoDecoder,
            MftDirection::Decoder,
            MFT_CATEGORY_VIDEO_DECODER,
        ),
    ] {
        match enumerate_video_mfts(category, direction) {
            Ok(records) => report.capabilities.extend(records),
            Err(error) => report.push(failed_record(
                resource,
                direction.backend(),
                "MFTEnumEx failed",
                &error,
            )),
        }
    }

    drop(runtime);
    drop(apartment);
    report
}

fn push_initialization_failure(report: &mut CapabilityReport, stage: &str, error: &Error) {
    let detail = error_detail(stage, error);
    report.push(
        CapabilityRecord::new(
            ResourceKind::Session,
            "media-foundation-runtime",
            EvidenceLevel::Failed,
            Some(detail.clone()),
        )
        .with_fact("stage", stage)
        .with_fact("hresult", hresult_hex(error)),
    );
    for (resource, backend) in [
        (ResourceKind::Camera, "media-foundation-camera-inventory"),
        (ResourceKind::VideoEncoder, "media-foundation-video-encoder"),
        (ResourceKind::VideoDecoder, "media-foundation-video-decoder"),
    ] {
        report.push(
            CapabilityRecord::new(
                resource,
                backend,
                EvidenceLevel::Failed,
                Some(detail.clone()),
            )
            .with_fact("stage", stage)
            .with_fact("hresult", hresult_hex(error)),
        );
    }
}

fn enumerate_cameras() -> Result<Vec<CapabilityRecord>> {
    let attributes = create_attributes(1)?;
    unsafe {
        attributes.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
    }

    let mut activations = ptr::null_mut();
    let mut count = 0;
    unsafe { MFEnumDeviceSources(&attributes, &mut activations, &mut count)? };
    let mut activations = ActivationArray::new(activations, count)?;
    let devices = activations.take_all();

    let mut records = vec![
        CapabilityRecord::new(
            ResourceKind::Camera,
            "media-foundation-camera-inventory",
            EvidenceLevel::Probed,
            if devices.is_empty() {
                Some("MFEnumDeviceSources succeeded and returned no camera activation objects")
            } else {
                None
            },
        )
        .with_fact("device_count", devices.len().to_string())
        .with_fact("activation_created", "false")
        .with_fact("stream_started", "false"),
    ];

    for (index, activation) in devices.iter().enumerate() {
        let mut record = CapabilityRecord::new(
            ResourceKind::Camera,
            "media-foundation-camera",
            EvidenceLevel::Probed,
            None::<String>,
        )
        .with_fact("index", index.to_string())
        .with_fact("activation_created", "false")
        .with_fact("stream_started", "false");

        add_string_attribute(
            &mut record,
            activation,
            &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
            "friendly_name",
        );
        add_string_attribute(
            &mut record,
            activation,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            "symbolic_link",
        );
        records.push(record);
    }

    Ok(records)
}

fn add_string_attribute(
    record: &mut CapabilityRecord,
    attributes: &IMFAttributes,
    key: &GUID,
    name: &str,
) {
    match attribute_string(attributes, key) {
        Ok(value) => {
            record.facts.insert(name.to_owned(), value);
        }
        Err(error) => {
            record
                .facts
                .insert(format!("{name}_hresult"), hresult_hex(&error));
        }
    }
}

fn enumerate_video_mfts(category: GUID, direction: MftDirection) -> Result<Vec<CapabilityRecord>> {
    let flags = MFT_ENUM_FLAG_SYNCMFT
        | MFT_ENUM_FLAG_ASYNCMFT
        | MFT_ENUM_FLAG_HARDWARE
        | MFT_ENUM_FLAG_LOCALMFT
        | MFT_ENUM_FLAG_TRANSCODE_ONLY
        | MFT_ENUM_FLAG_SORTANDFILTER;
    let mut records = Vec::new();

    for (codec, subtype) in [("h264", MFVideoFormat_H264), ("hevc", MFVideoFormat_HEVC)] {
        let media_type = MFT_REGISTER_TYPE_INFO {
            guidMajorType: MFMediaType_Video,
            guidSubtype: subtype,
        };
        let (input, output) = match direction {
            MftDirection::Encoder => (None, Some(&media_type as *const _)),
            MftDirection::Decoder => (Some(&media_type as *const _), None),
        };

        let mut activations = ptr::null_mut();
        let mut count = 0;
        unsafe {
            windows::Win32::Media::MediaFoundation::MFTEnumEx(
                category,
                flags,
                input,
                output,
                &mut activations,
                &mut count,
            )?;
        }
        let mut activations = ActivationArray::new(activations, count)?;
        let mfts = activations.take_all();

        records.push(
            CapabilityRecord::new(
                direction.resource(),
                direction.backend(),
                EvidenceLevel::Probed,
                if mfts.is_empty() {
                    Some(format!(
                        "MFTEnumEx found no registered {} MFT matching {codec}",
                        direction.label()
                    ))
                } else {
                    None
                },
            )
            .with_fact("codec", codec)
            .with_fact("transform_count", mfts.len().to_string())
            .with_fact(
                "enumeration",
                "synchronous, asynchronous, hardware, local, and transcode-only MFTs",
            )
            .with_fact("activation_created", "false"),
        );

        for (index, activation) in mfts.iter().enumerate() {
            let mut record = CapabilityRecord::new(
                direction.resource(),
                direction.backend(),
                EvidenceLevel::Advertised,
                Some("registered Media Foundation transform; activation and codec session were not created"),
            )
            .with_fact("codec", codec)
            .with_fact("index", index.to_string())
            .with_fact("activation_created", "false");

            add_string_attribute(
                &mut record,
                activation,
                &MFT_FRIENDLY_NAME_Attribute,
                "friendly_name",
            );
            match unsafe { activation.GetGUID(&MFT_TRANSFORM_CLSID_Attribute) } {
                Ok(clsid) => {
                    record
                        .facts
                        .insert("class_id".to_owned(), format!("{clsid:?}"));
                }
                Err(error) => {
                    record
                        .facts
                        .insert("class_id_hresult".to_owned(), hresult_hex(&error));
                }
            }
            match unsafe { activation.GetUINT32(&MF_TRANSFORM_FLAGS_Attribute) } {
                Ok(raw_flags) => {
                    let mft_flags =
                        windows::Win32::Media::MediaFoundation::MFT_ENUM_FLAG(raw_flags as i32);
                    record
                        .facts
                        .insert("transform_flags".to_owned(), format!("0x{raw_flags:08X}"));
                    record.facts.insert(
                        "hardware".to_owned(),
                        MFT_ENUM_FLAG_HARDWARE.contains(mft_flags).to_string(),
                    );
                    record.facts.insert(
                        "asynchronous".to_owned(),
                        MFT_ENUM_FLAG_ASYNCMFT.contains(mft_flags).to_string(),
                    );
                }
                Err(error) => {
                    record
                        .facts
                        .insert("transform_flags_hresult".to_owned(), hresult_hex(&error));
                }
            }
            records.push(record);
        }
    }

    Ok(records)
}

pub(super) fn create_attributes(initial_size: u32) -> Result<IMFAttributes> {
    let mut attributes = None;
    unsafe { MFCreateAttributes(&mut attributes, initial_size)? };
    attributes.ok_or_else(|| Error::from_hresult(E_POINTER))
}

pub(super) fn attribute_string(attributes: &IMFAttributes, key: &GUID) -> Result<String> {
    let length = unsafe { attributes.GetStringLength(key)? };
    let mut buffer = vec![0; length as usize + 1];
    let mut written = 0;
    unsafe { attributes.GetString(key, &mut buffer, Some(&mut written))? };
    let actual_length = (written as usize).min(buffer.len()).min(length as usize);
    Ok(String::from_utf16_lossy(&buffer[..actual_length]))
}

fn failed_record(
    resource: ResourceKind,
    backend: &str,
    context: &str,
    error: &Error,
) -> CapabilityRecord {
    CapabilityRecord::new(
        resource,
        backend,
        EvidenceLevel::Failed,
        Some(error_detail(context, error)),
    )
    .with_fact("hresult", hresult_hex(error))
}

fn error_detail(context: &str, error: &Error) -> String {
    format!("{context}: {error} (HRESULT {})", hresult_hex(error))
}

fn hresult_hex(error: &Error) -> String {
    format!("0x{:08X}", error.code().0 as u32)
}

#[derive(Clone, Copy)]
enum MftDirection {
    Encoder,
    Decoder,
}

impl MftDirection {
    fn resource(self) -> ResourceKind {
        match self {
            Self::Encoder => ResourceKind::VideoEncoder,
            Self::Decoder => ResourceKind::VideoDecoder,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Encoder => "encoder",
            Self::Decoder => "decoder",
        }
    }

    fn backend(self) -> &'static str {
        match self {
            Self::Encoder => "media-foundation-video-encoder",
            Self::Decoder => "media-foundation-video-decoder",
        }
    }
}

pub(super) struct ComApartment {
    must_uninitialize: bool,
}

impl ComApartment {
    pub(super) fn initialize() -> Result<Self> {
        let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if result.0 == windows::Win32::Foundation::RPC_E_CHANGED_MODE.0 {
            return Ok(Self {
                must_uninitialize: false,
            });
        }
        if result.is_err() {
            return Err(Error::from_hresult(result));
        }
        Ok(Self {
            must_uninitialize: true,
        })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.must_uninitialize {
            unsafe { CoUninitialize() };
        }
    }
}

struct MediaFoundationRuntime;

impl MediaFoundationRuntime {
    fn initialize() -> Result<Self> {
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL)? };
        Ok(Self)
    }
}

impl Drop for MediaFoundationRuntime {
    fn drop(&mut self) {
        let _ = unsafe { MFShutdown() };
    }
}

pub(super) struct ActivationArray {
    pointer: *mut Option<IMFActivate>,
    count: usize,
}

impl ActivationArray {
    pub(super) fn new(pointer: *mut Option<IMFActivate>, count: u32) -> Result<Self> {
        let count = count as usize;
        if count > isize::MAX as usize / std::mem::size_of::<Option<IMFActivate>>()
            || (count > 0 && pointer.is_null())
        {
            if !pointer.is_null() {
                unsafe { CoTaskMemFree(Some(pointer.cast())) };
            }
            return Err(Error::from_hresult(E_POINTER));
        }
        Ok(Self { pointer, count })
    }

    pub(super) fn take_all(&mut self) -> Vec<IMFActivate> {
        if self.count == 0 {
            return Vec::new();
        }
        let slots = unsafe { slice::from_raw_parts_mut(self.pointer, self.count) };
        slots.iter_mut().filter_map(Option::take).collect()
    }
}

impl Drop for ActivationArray {
    fn drop(&mut self) {
        if !self.pointer.is_null() {
            if self.count > 0 {
                let slots = unsafe { slice::from_raw_parts_mut(self.pointer, self.count) };
                for slot in slots {
                    drop(slot.take());
                }
            }
            unsafe { CoTaskMemFree(Some(self.pointer.cast())) };
        }
    }
}
