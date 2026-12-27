//! Pictures for Direct2D.
use fasthub_core::image::Image;
use windows::{
    core::Result,
    Win32::{
        Foundation::E_INVALIDARG,
        Graphics::{
            Direct2D::{
                Common::{D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT, D2D_SIZE_U},
                ID2D1Bitmap, ID2D1RenderTarget, D2D1_BITMAP_PROPERTIES,
            },
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
    },
};

/// The picture in this size, which must not be larger than its own.
pub fn bitmap(target: &ID2D1RenderTarget, image: &Image, width: usize, height: usize) -> Result<ID2D1Bitmap> {
    let rows = image.shrunk(width, height).ok_or(E_INVALIDARG)?;
    let about = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U { width: width as u32, height: height as u32 };
    // SAFETY: there are four bytes for each pixel, and Direct2D copies them during the call.
    unsafe { target.CreateBitmap(size, Some(rows.as_ptr().cast()), 4 * width as u32, &about) }
}
