use std::{fmt, ptr::NonNull};

use metal::foreign_types::ForeignType;
use objc2::{rc::Retained, runtime::ProtocolObject};
use objc2_core_foundation::{
    CFDictionary, CFMutableDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_video::{
    CVMetalTexture, CVMetalTextureCache, CVMetalTextureGetTexture, kCVMetalTextureUsage,
    kCVReturnSuccess,
};
use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice, MTLPixelFormat};
use superiorteams_media_core::frame::{PixelFormat, VideoFrame, VideoFrameMetadata};

use super::core_video::MacCoreVideoPixelBuffer;

/// Imports retained Core Video pixel buffers into Metal plane textures.
pub struct MacMetalFrameImporter {
    _device: Retained<ProtocolObject<dyn MTLDevice>>,
    cache: CFRetained<CVMetalTextureCache>,
}

/// A Metal plane texture plus the Core Video object that keeps its source
/// buffer alive while GPU work may still reference it.
pub struct ImportedMetalPlane {
    _cv_texture: CFRetained<CVMetalTexture>,
    texture: metal::Texture,
    format: ImportedMetalPixelFormat,
}

pub struct ImportedMetalFrame {
    planes: Vec<ImportedMetalPlane>,
    metadata: VideoFrameMetadata,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImportedMetalPixelFormat {
    Bgra8Unorm,
    R8Unorm,
    Rg8Unorm,
    R16Unorm,
    Rg16Unorm,
    Gbgr422,
}

impl MacMetalFrameImporter {
    pub fn new() -> Result<Self, MacMetalFrameImportError> {
        Self::with_texture_usage(None)
    }

    /// Create an importer whose Core Video texture cache gives Metal textures
    /// the requested usage. Output surfaces need `ShaderWrite` in addition to
    /// the source path's `ShaderRead` usage.
    pub fn with_texture_usage(
        usage: Option<metal::MTLTextureUsage>,
    ) -> Result<Self, MacMetalFrameImportError> {
        let device =
            MTLCreateSystemDefaultDevice().ok_or(MacMetalFrameImportError::NoMetalDevice)?;
        let cache_attributes = usage.map(|usage| {
            let usage_number = CFNumber::new_i32(usage.bits() as i32);
            let attributes = CFMutableDictionary::<CFString, CFType>::with_capacity(1);
            // SAFETY: Core Video expects kCVMetalTextureUsage to contain an
            // NSNumber/CFNumber representing MTLTextureUsage bits.
            unsafe { attributes.set(kCVMetalTextureUsage, &usage_number) };
            // SAFETY: The dictionary retains its CFString key and CFNumber value.
            unsafe { CFRetained::cast_unchecked::<CFDictionary>(attributes) }
        });
        let mut cache_ptr = std::ptr::null_mut();
        // SAFETY: The Metal device is retained for at least as long as the
        // cache; the output pointer is valid and initially null.
        let status = unsafe {
            CVMetalTextureCache::create(
                None,
                cache_attributes.as_deref(),
                &device,
                None,
                NonNull::from(&mut cache_ptr),
            )
        };
        if status != kCVReturnSuccess {
            return Err(MacMetalFrameImportError::TextureCacheCreation(status));
        }
        let cache_ptr = NonNull::new(cache_ptr.cast::<CVMetalTextureCache>())
            .ok_or(MacMetalFrameImportError::MissingTextureCache)?;
        // SAFETY: CVMetalTextureCacheCreate follows the Create Rule and
        // returned a non-null +1 Core Foundation object.
        let cache = unsafe { CFRetained::from_raw(cache_ptr) };
        Ok(Self {
            _device: device,
            cache,
        })
    }

    pub fn import_frame(
        &self,
        frame: &VideoFrame,
    ) -> Result<ImportedMetalFrame, MacMetalFrameImportError> {
        let resource = frame
            .native_resource()
            .and_then(|resource| resource.as_any().downcast_ref::<MacCoreVideoPixelBuffer>())
            .ok_or(MacMetalFrameImportError::MissingCoreVideoPixelBuffer)?;
        if !resource.is_iosurface_backed() {
            return Err(MacMetalFrameImportError::PixelBufferNotIOSurfaceBacked);
        }
        resource.with_pixel_buffer(|pixel_buffer| {
            let format = &frame.metadata().format;
            let width = usize::try_from(format.width)
                .map_err(|_| MacMetalFrameImportError::InvalidDimensions)?;
            let height = usize::try_from(format.height)
                .map_err(|_| MacMetalFrameImportError::InvalidDimensions)?;
            let plane_specs = match format.pixel_format {
                PixelFormat::Bgra8 => vec![(
                    ImportedMetalPixelFormat::Bgra8Unorm,
                    MTLPixelFormat::BGRA8Unorm,
                    width,
                    height,
                )],
                PixelFormat::Nv12 => vec![
                    (
                        ImportedMetalPixelFormat::R8Unorm,
                        MTLPixelFormat::R8Unorm,
                        width,
                        height,
                    ),
                    (
                        ImportedMetalPixelFormat::Rg8Unorm,
                        MTLPixelFormat::RG8Unorm,
                        width / 2,
                        height / 2,
                    ),
                ],
                PixelFormat::P010 => vec![
                    (
                        ImportedMetalPixelFormat::R16Unorm,
                        MTLPixelFormat::R16Unorm,
                        width,
                        height,
                    ),
                    (
                        ImportedMetalPixelFormat::Rg16Unorm,
                        MTLPixelFormat::RG16Unorm,
                        width / 2,
                        height / 2,
                    ),
                ],
                PixelFormat::Yuyv => {
                    if !width.is_multiple_of(2) {
                        return Err(MacMetalFrameImportError::InvalidDimensions);
                    }
                    vec![(
                        ImportedMetalPixelFormat::Gbgr422,
                        MTLPixelFormat::GBGR422,
                        width,
                        height,
                    )]
                }
                PixelFormat::Gray8 => vec![(
                    ImportedMetalPixelFormat::R8Unorm,
                    MTLPixelFormat::R8Unorm,
                    width,
                    height,
                )],
                pixel_format => {
                    return Err(MacMetalFrameImportError::UnsupportedPixelFormat(
                        pixel_format,
                    ));
                }
            };

            let mut planes = Vec::with_capacity(plane_specs.len());
            for (plane_index, (pixel_format, metal_format, plane_width, plane_height)) in
                plane_specs.into_iter().enumerate()
            {
                let mut texture_ptr = std::ptr::null_mut();
                // SAFETY: The cache and source buffer are live for the call;
                // the output pointer is valid and initially null. The pixel
                // format and dimensions are derived from validated frame data.
                let status = unsafe {
                    CVMetalTextureCache::create_texture_from_image(
                        None,
                        &self.cache,
                        pixel_buffer,
                        None,
                        metal_format,
                        plane_width,
                        plane_height,
                        plane_index,
                        NonNull::from(&mut texture_ptr),
                    )
                };
                if status != kCVReturnSuccess {
                    return Err(MacMetalFrameImportError::TextureCreation {
                        plane: plane_index,
                        status,
                    });
                }
                let texture_ptr = NonNull::new(texture_ptr.cast::<CVMetalTexture>())
                    .ok_or(MacMetalFrameImportError::MissingTexture { plane: plane_index })?;
                // SAFETY: The Core Video Create function returned a non-null
                // +1 reference that must stay alive through GPU use.
                let cv_texture = unsafe { CFRetained::from_raw(texture_ptr) };
                let texture = CVMetalTextureGetTexture(&cv_texture)
                    .ok_or(MacMetalFrameImportError::MissingMetalTexture { plane: plane_index })?;
                let texture_ptr = Retained::into_raw(texture).cast::<metal::MTLTexture>();
                // SAFETY: CVMetalTextureGetTexture returned an owned +1 MTLTexture
                // reference. The Metal crate wrapper releases exactly that
                // reference when dropped; CVMetalTexture is retained separately
                // for the lifetime of the imported plane.
                let texture = unsafe { metal::Texture::from_ptr(texture_ptr) };
                planes.push(ImportedMetalPlane {
                    _cv_texture: cv_texture,
                    texture,
                    format: pixel_format,
                });
            }
            Ok(ImportedMetalFrame {
                planes,
                metadata: frame.metadata().clone(),
            })
        })
    }
}

impl ImportedMetalFrame {
    pub fn planes(&self) -> &[ImportedMetalPlane] {
        &self.planes
    }

    pub fn metadata(&self) -> &VideoFrameMetadata {
        &self.metadata
    }

    pub(crate) fn into_bgra_plane(self) -> Result<ImportedMetalPlane, MacMetalFrameImportError> {
        if self.metadata.format.pixel_format != PixelFormat::Bgra8 || self.planes.len() != 1 {
            return Err(MacMetalFrameImportError::UnexpectedBgraPlaneLayout);
        }
        let plane = self
            .planes
            .into_iter()
            .next()
            .ok_or(MacMetalFrameImportError::UnexpectedBgraPlaneLayout)?;
        if plane.pixel_format() != ImportedMetalPixelFormat::Bgra8Unorm {
            return Err(MacMetalFrameImportError::UnexpectedBgraPlaneLayout);
        }
        Ok(plane)
    }
}

impl ImportedMetalPlane {
    pub fn width(&self) -> usize {
        self.texture.width() as usize
    }

    pub fn height(&self) -> usize {
        self.texture.height() as usize
    }

    pub fn pixel_format(&self) -> ImportedMetalPixelFormat {
        self.format
    }

    pub fn texture(&self) -> &metal::TextureRef {
        &self.texture
    }

    pub(crate) fn into_parts(self) -> (CFRetained<CVMetalTexture>, metal::Texture) {
        (self._cv_texture, self.texture)
    }
}

#[derive(Debug)]
pub enum MacMetalFrameImportError {
    NoMetalDevice,
    TextureCacheCreation(i32),
    MissingTextureCache,
    NotCoreVideoFrame,
    MissingCoreVideoPixelBuffer,
    PixelBufferNotIOSurfaceBacked,
    InvalidDimensions,
    UnsupportedPixelFormat(PixelFormat),
    TextureCreation { plane: usize, status: i32 },
    MissingTexture { plane: usize },
    MissingMetalTexture { plane: usize },
    UnexpectedBgraPlaneLayout,
}

impl fmt::Display for MacMetalFrameImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoMetalDevice => formatter.write_str("Metal has no system default device"),
            Self::TextureCacheCreation(status) => {
                write!(
                    formatter,
                    "Core Video Metal texture cache creation failed ({status})"
                )
            }
            Self::MissingTextureCache => {
                formatter.write_str("Core Video returned no Metal texture cache")
            }
            Self::NotCoreVideoFrame => {
                formatter.write_str("frame storage is not a Core Video pixel buffer")
            }
            Self::MissingCoreVideoPixelBuffer => {
                formatter.write_str("frame does not contain the Mac Core Video buffer wrapper")
            }
            Self::PixelBufferNotIOSurfaceBacked => formatter.write_str(
                "Metal import requires an IOSurface-backed Core Video buffer; CPU-copy fallback is disabled",
            ),
            Self::InvalidDimensions => {
                formatter.write_str("frame dimensions do not fit this platform")
            }
            Self::UnsupportedPixelFormat(format) => {
                write!(formatter, "Metal import does not support {format:?}")
            }
            Self::TextureCreation { plane, status } => {
                write!(
                    formatter,
                    "Metal texture creation for plane {plane} failed ({status})"
                )
            }
            Self::MissingTexture { plane } => {
                write!(
                    formatter,
                    "Core Video returned no texture for plane {plane}"
                )
            }
            Self::MissingMetalTexture { plane } => {
                write!(formatter, "CVMetalTexture plane {plane} has no MTLTexture")
            }
            Self::UnexpectedBgraPlaneLayout => {
                formatter.write_str("Core Video BGRA output has an unexpected plane layout")
            }
        }
    }
}

impl std::error::Error for MacMetalFrameImportError {}
