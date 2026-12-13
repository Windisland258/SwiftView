//! WIC（Windows Imaging Component）兜底：HEIC/HEIF、AVIF、JPEG XR、RAW 等，
//! 取决于系统已安装的编解码扩展（如“HEIF 图像扩展”）。

use super::Rgba;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory, WICBitmapInterpolationModeFant,
    WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};

pub fn decode(data: &[u8]) -> Result<Rgba, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let f: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| crate::tf!("WIC 不可用：{0}", e))?;
        let stream = f.CreateStream().map_err(|e| e.to_string())?;
        stream.InitializeFromMemory(data).map_err(|e| e.to_string())?;
        let dec = f
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|_| crate::i18n::tr("系统没有可用的解码器（HEIC 需在 Microsoft Store 安装“HEIF 图像扩展”）").to_string())?;
        let frame = dec.GetFrame(0).map_err(|e| e.to_string())?;
        let conv = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &frame).map_err(|e| e.to_string())?;
        let (mut w, mut h) = (0u32, 0u32);
        conv.GetSize(&mut w, &mut h).map_err(|e| e.to_string())?;
        let mut px = vec![0u8; w as usize * h as usize * 4];
        conv.CopyPixels(std::ptr::null(), w * 4, &mut px).map_err(|e| e.to_string())?;
        Ok(Rgba { width: w, height: h, pixels: px })
    }
}

/// 快速缩小解码：WIC 的 JPEG 解码器支持 DCT 域缩放（1/2、1/4、1/8），
/// 1 亿像素的 JPEG 解成 2048 级预览只需几十毫秒。
pub fn decode_scaled(data: &[u8], max_side: u32) -> Result<Rgba, String> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let f: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let stream = f.CreateStream().map_err(|e| e.to_string())?;
        stream.InitializeFromMemory(data).map_err(|e| e.to_string())?;
        let dec = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).map_err(|e| e.to_string())?;
        let frame = dec.GetFrame(0).map_err(|e| e.to_string())?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).map_err(|e| e.to_string())?;
        let k = (w.max(h) as f32 / max_side as f32).max(1.0);
        let (sw, sh) = (((w as f32 / k).round() as u32).max(1), ((h as f32 / k).round() as u32).max(1));
        let scaler = f.CreateBitmapScaler().map_err(|e| e.to_string())?;
        scaler.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant).map_err(|e| e.to_string())?;
        let conv = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &scaler).map_err(|e| e.to_string())?;
        let mut px = vec![0u8; sw as usize * sh as usize * 4];
        conv.CopyPixels(std::ptr::null(), sw * 4, &mut px).map_err(|e| e.to_string())?;
        Ok(Rgba { width: sw, height: sh, pixels: px })
    }
}

/// JPEG 专用快速缩小：通过 IWICBitmapSourceTransform 让解码器在 DCT 域直接按 1/2、1/4、1/8 解码，
/// 跳过全尺寸 IDCT 与色彩转换。返回不小于目标尺寸的最近档位，由调用方再精确缩小。
pub fn decode_jpeg_scaled(data: &[u8], max_side: u32) -> Result<Rgba, String> {
    use windows::Win32::Graphics::Imaging::{
        GUID_WICPixelFormat8bppGray, GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGR, GUID_WICPixelFormat32bppBGRA,
        IWICBitmapSourceTransform, WICBitmapTransformRotate0,
    };
    use windows::core::Interface;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let f: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        let stream = f.CreateStream().map_err(|e| e.to_string())?;
        stream.InitializeFromMemory(data).map_err(|e| e.to_string())?;
        let dec = f.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).map_err(|e| e.to_string())?;
        let frame = dec.GetFrame(0).map_err(|e| e.to_string())?;
        let (mut w0, mut h0) = (0u32, 0u32);
        frame.GetSize(&mut w0, &mut h0).map_err(|e| e.to_string())?;
        let tr: IWICBitmapSourceTransform = frame.cast().map_err(|e| e.to_string())?;
        let k = (w0.max(h0) as f32 / max_side as f32).max(1.0);
        let (mut w, mut h) = (((w0 as f32 / k).ceil() as u32).max(1), ((h0 as f32 / k).ceil() as u32).max(1));
        tr.GetClosestSize(&mut w, &mut h).map_err(|e| e.to_string())?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        tr.GetClosestPixelFormat(&mut fmt).map_err(|e| e.to_string())?;
        let bpp = if fmt == GUID_WICPixelFormat24bppBGR {
            3
        } else if fmt == GUID_WICPixelFormat32bppBGR || fmt == GUID_WICPixelFormat32bppBGRA {
            4
        } else if fmt == GUID_WICPixelFormat8bppGray {
            1
        } else {
            return Err("unsupported transform format".into());
        };
        let stride = (w * bpp + 3) & !3;
        let mut buf = vec![0u8; stride as usize * h as usize];
        tr.CopyPixels(std::ptr::null(), w, h, &fmt, WICBitmapTransformRotate0, stride, &mut buf).map_err(|e| e.to_string())?;
        let mut px = Vec::with_capacity(w as usize * h as usize * 4);
        for row in buf.chunks_exact(stride as usize) {
            let row = &row[..(w * bpp) as usize];
            match bpp {
                3 => row.chunks_exact(3).for_each(|p| px.extend_from_slice(&[p[2], p[1], p[0], 255])),
                4 => row.chunks_exact(4).for_each(|p| px.extend_from_slice(&[p[2], p[1], p[0], 255])),
                _ => row.iter().for_each(|&g| px.extend_from_slice(&[g, g, g, 255])),
            }
        }
        Ok(Rgba { width: w, height: h, pixels: px })
    }
}
