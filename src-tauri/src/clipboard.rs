//! Windows のクリップボードへ、文字列と画像（PNG）を書き込む。
//!
//! 画像は、PNG のまま（"PNG" 形式）と、ふつうの画像（CF_DIB）の両方を入れる。
//! 貼り付け先によって読む形式が違うため。

use std::io;
use std::time::Duration;

use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

const CF_UNICODETEXT: u32 = 13;
const CF_DIB: u32 = 8;
const OPEN_ATTEMPTS: u32 = 10;
const OPEN_RETRY: Duration = Duration::from_millis(20);
const BITMAPINFOHEADER_SIZE: u32 = 40;

fn failed(message: &str) -> io::Error {
    io::Error::other(message.to_string())
}

/// 開いている間だけクリップボードを持つ。drop で閉じる。
struct OpenedClipboard;

impl OpenedClipboard {
    fn open() -> io::Result<Self> {
        // 他のアプリが開いている間は失敗するので、少し待って繰り返す
        for attempt in 0..OPEN_ATTEMPTS {
            if unsafe { OpenClipboard(None) }.is_ok() {
                return Ok(Self);
            }
            if attempt + 1 < OPEN_ATTEMPTS {
                std::thread::sleep(OPEN_RETRY);
            }
        }
        Err(failed("クリップボードを開けませんでした"))
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// data を移動できるメモリに写す。SetClipboardData に渡すまでは呼ぶ側が持つ。
fn global_copy(data: &[u8]) -> io::Result<HGLOBAL> {
    unsafe {
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len())
            .map_err(|_| failed("メモリを確保できませんでした"))?;
        let locked = GlobalLock(memory);
        if locked.is_null() {
            let _ = GlobalFree(Some(memory));
            return Err(failed("メモリを確保できませんでした"));
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), locked.cast::<u8>(), data.len());
        let _ = GlobalUnlock(memory);
        Ok(memory)
    }
}

/// 開いているクリップボードへ 1 つの形式を入れる。
fn put(_clipboard: &OpenedClipboard, format: u32, data: &[u8]) -> io::Result<()> {
    let memory = global_copy(data)?;
    // 成功すると memory の所有権は OS へ移る
    if unsafe { SetClipboardData(format, Some(HANDLE(memory.0))) }.is_err() {
        unsafe {
            let _ = GlobalFree(Some(memory));
        }
        return Err(failed("クリップボードへ書き込めませんでした"));
    }
    Ok(())
}

/// 文字列を書き込む。
pub fn copy_text(text: &str) -> io::Result<()> {
    let mut data: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    data.extend_from_slice(&[0, 0]);
    let clipboard = OpenedClipboard::open()?;
    unsafe {
        let _ = EmptyClipboard();
    }
    put(&clipboard, CF_UNICODETEXT, &data)
}

/// PNG を 32 ビットの DIB（BITMAPINFOHEADER + 下から上への BGRA）にする。
fn png_to_dib(png: &[u8]) -> io::Result<Vec<u8>> {
    let mut decoder = png::Decoder::new(io::Cursor::new(png));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|_| failed("画像を読めませんでした"))?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| failed("画像が大きすぎます"))?;
    let mut pixels = vec![0u8; size];
    let info = reader
        .next_frame(&mut pixels)
        .map_err(|_| failed("画像を読めませんでした"))?;
    let channels = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::Rgb => 3,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Grayscale => 1,
        png::ColorType::Indexed => return Err(failed("画像を読めませんでした")),
    };
    let width = info.width as usize;
    let height = info.height as usize;
    let stride = info.line_size;
    let image_size = width
        .checked_mul(height)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| failed("画像が大きすぎます"))?;
    let mut dib = Vec::with_capacity(BITMAPINFOHEADER_SIZE as usize + image_size);
    dib.extend_from_slice(&BITMAPINFOHEADER_SIZE.to_le_bytes());
    dib.extend_from_slice(&(info.width as i32).to_le_bytes());
    // 高さが正なら、行は下から上へ並ぶ
    dib.extend_from_slice(&(info.height as i32).to_le_bytes());
    dib.extend_from_slice(&1u16.to_le_bytes()); // planes
    dib.extend_from_slice(&32u16.to_le_bytes()); // bit count
    dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    dib.extend_from_slice(&(image_size as u32).to_le_bytes());
    dib.extend_from_slice(&[0u8; 16]); // 解像度と色数は使わない
    for y in (0..height).rev() {
        let row = &pixels[y * stride..y * stride + width * channels];
        for pixel in row.chunks_exact(channels) {
            let (r, g, b, a) = match channels {
                4 => (pixel[0], pixel[1], pixel[2], pixel[3]),
                3 => (pixel[0], pixel[1], pixel[2], 255),
                2 => (pixel[0], pixel[0], pixel[0], pixel[1]),
                _ => (pixel[0], pixel[0], pixel[0], 255),
            };
            dib.extend_from_slice(&[b, g, r, a]);
        }
    }
    Ok(dib)
}

/// PNG をクリップボードに入れる。PNG のままと、ふつうの画像（DIB）の両方を入れる。
pub fn copy_png(png: &[u8]) -> io::Result<()> {
    let dib = png_to_dib(png)?;
    let png_format = unsafe { RegisterClipboardFormatW(w!("PNG")) };
    if png_format == 0 {
        return Err(failed("クリップボードへ書き込めませんでした"));
    }
    let clipboard = OpenedClipboard::open()?;
    unsafe {
        let _ = EmptyClipboard();
    }
    put(&clipboard, CF_DIB, &dib)?;
    put(&clipboard, png_format, png)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(width: u32, height: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(color);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn dib_is_bottom_up_bgra() {
        // 2x2。上の行が赤と緑、下の行が青と白
        let rgba = [
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
        ];
        let dib = png_to_dib(&encode(2, 2, png::ColorType::Rgba, &rgba)).unwrap();
        assert_eq!(&dib[0..4], &40u32.to_le_bytes());
        assert_eq!(&dib[4..8], &2i32.to_le_bytes());
        assert_eq!(&dib[8..12], &2i32.to_le_bytes());
        assert_eq!(&dib[14..16], &32u16.to_le_bytes());
        assert_eq!(dib.len(), 40 + 16);
        // 最初の行は元の下の行（青、白）。並びは B, G, R, A
        assert_eq!(&dib[40..48], &[255, 0, 0, 255, 255, 255, 255, 255]);
        assert_eq!(&dib[48..56], &[0, 0, 255, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn dib_from_rgb_is_opaque() {
        let dib = png_to_dib(&encode(1, 1, png::ColorType::Rgb, &[10, 20, 30])).unwrap();
        assert_eq!(&dib[40..44], &[30, 20, 10, 255]);
    }

    #[test]
    fn broken_png_is_an_error() {
        assert!(png_to_dib(b"not a png").is_err());
    }
}
