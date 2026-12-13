//! 视频 / 音频流参数：用 Media Foundation 的 SourceReader 只读容器头，不解码。

use std::path::Path;

#[derive(Default)]
pub struct MediaInfo {
    pub native: Option<(u32, u32)>,
    pub duration: Option<f64>,
    pub video: Vec<(&'static str, String)>,
    pub audio: Vec<(&'static str, String)>,
}

pub fn fmt_bitrate(bps: f64) -> String {
    if bps >= 1e6 { format!("{:.1} Mbps", bps / 1e6) } else { format!("{:.0} kbps", bps / 1e3) }
}

#[cfg(not(windows))]
pub fn read(_path: &Path) -> MediaInfo {
    if std::env::var_os("SV_FAKE_VIDEO").is_none() {
        return MediaInfo::default();
    }
    MediaInfo {
        native: Some((1280, 720)),
        duration: Some(60.0),
        video: vec![(crate::i18n::tr("编码"), "H.264 / AVC · High".into()), (crate::i18n::tr("帧率"), "30 fps".into()), (crate::i18n::tr("码率"), "8.0 Mbps".into()), (crate::i18n::tr("位深"), "8 bit".into())],
        audio: vec![(crate::i18n::tr("编码"), "AAC".into()), (crate::i18n::tr("声道"), crate::i18n::tr("2（立体声）").into()), (crate::i18n::tr("采样率"), "48 kHz".into())],
    }
}

#[cfg(windows)]
pub fn read(path: &Path) -> MediaInfo {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
    use windows::core::PCWSTR;

    const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
    const SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;

    let mut info = MediaInfo::default();
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_err() {
            return info;
        }
        let w: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        if let Ok(reader) = MFCreateSourceReaderFromURL(PCWSTR(w.as_ptr()), None) {
            if let Ok(pv) = reader.GetPresentationAttribute(SOURCE, &MF_PD_DURATION)
                && let Ok(d) = u64::try_from(&pv)
                && d > 0
            {
                info.duration = Some(d as f64 / 1e7);
            }
            if let Ok(t) = reader.GetNativeMediaType(VIDEO, 0) {
                let u32_ = |k: &windows::core::GUID| t.GetUINT32(k).ok();
                let u64_ = |k: &windows::core::GUID| t.GetUINT64(k).ok();
                let sub = t.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
                let profile = u32_(&MF_MT_MPEG2_PROFILE);
                let (codec, prof, ten_bit) = video_codec(&sub, profile);
                info.video.push((crate::i18n::tr("编码"), if prof.is_empty() { codec } else { format!("{codec} · {prof}") }));
                if let Some(fs) = u64_(&MF_MT_FRAME_SIZE) {
                    let (w, h) = ((fs >> 32) as u32, fs as u32);
                    if w > 0 && h > 0 {
                        info.native = Some((w, h));
                    }
                }
                if let Some(fr) = u64_(&MF_MT_FRAME_RATE) {
                    let (n, d) = ((fr >> 32) as f64, (fr & 0xFFFF_FFFF) as f64);
                    if n > 0.0 && d > 0.0 {
                        let f = n / d;
                        let s = if (f - f.round()).abs() < 0.005 { format!("{:.0} fps", f) } else { format!("{f:.3} fps") };
                        let interlaced = u32_(&MF_MT_INTERLACE_MODE).is_some_and(|m| m != 2 && m != 7);
                        info.video.push((crate::i18n::tr("帧率"), if interlaced { crate::tf!("{0}（隔行）", s) } else { s }));
                    }
                }
                if let Some(b) = u32_(&MF_MT_AVG_BITRATE).filter(|b| *b > 0) {
                    info.video.push((crate::i18n::tr("码率"), fmt_bitrate(b as f64)));
                }
                info.video.push((crate::i18n::tr("位深"), if ten_bit { "10 bit" } else { "8 bit" }.into()));
                let transfer = u32_(&MF_MT_TRANSFER_FUNCTION);
                let prim = u32_(&MF_MT_VIDEO_PRIMARIES);
                let hdr = match transfer {
                    Some(15) => Some("HDR10 / PQ"),
                    Some(16) => Some("HLG"),
                    _ => None,
                };
                let gamut = match prim {
                    Some(9) => "BT.2020",
                    Some(2) => "BT.709",
                    Some(4) | Some(5) | Some(6) => "BT.601",
                    Some(12) => "Display P3",
                    _ => "",
                };
                let dyn_ = hdr.unwrap_or("SDR");
                info.video.push((crate::i18n::tr("动态范围"), if gamut.is_empty() { dyn_.to_string() } else { format!("{dyn_} · {gamut}") }));
                if let Some(r) = u32_(&MF_MT_VIDEO_ROTATION).filter(|r| *r != 0) {
                    info.video.push((crate::i18n::tr("旋转"), format!("{r}°")));
                }
            }
            if let Ok(t) = reader.GetNativeMediaType(AUDIO, 0) {
                let u32_ = |k: &windows::core::GUID| t.GetUINT32(k).ok();
                let sub = t.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
                info.audio.push((crate::i18n::tr("编码"), audio_codec(&sub)));
                if let Some(c) = u32_(&MF_MT_AUDIO_NUM_CHANNELS) {
                    let name = match c {
                        1 => crate::i18n::tr("（单声道）"),
                        2 => crate::i18n::tr("（立体声）"),
                        6 => crate::i18n::tr("（5.1）"),
                        8 => crate::i18n::tr("（7.1）"),
                        _ => "",
                    };
                    info.audio.push((crate::i18n::tr("声道"), format!("{c}{name}")));
                }
                if let Some(sr) = u32_(&MF_MT_AUDIO_SAMPLES_PER_SECOND) {
                    let k = sr as f64 / 1000.0;
                    info.audio.push((crate::i18n::tr("采样率"), if k.fract() == 0.0 { format!("{k:.0} kHz") } else { format!("{k:.1} kHz") }));
                }
                if let Some(b) = u32_(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND).filter(|b| *b > 0) {
                    info.audio.push((crate::i18n::tr("码率"), fmt_bitrate(b as f64 * 8.0)));
                }
                if let Some(bits) = u32_(&MF_MT_AUDIO_BITS_PER_SAMPLE).filter(|b| *b > 0) {
                    info.audio.push((crate::i18n::tr("位深"), format!("{bits} bit")));
                }
            }
        }
        let _ = MFShutdown();
        if com {
            CoUninitialize();
        }
    }
    info
}

#[cfg(windows)]
fn fourcc(g: &windows::core::GUID) -> String {
    let b = g.data1.to_le_bytes();
    if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
        String::from_utf8_lossy(&b).trim().to_string()
    } else {
        format!("0x{:08X}", g.data1)
    }
}

/// (编码名, 档次, 是否 10 bit)
#[cfg(windows)]
fn video_codec(g: &windows::core::GUID, profile: Option<u32>) -> (String, String, bool) {
    use windows::Win32::Media::MediaFoundation::*;
    let p = profile.unwrap_or(0);
    if *g == MFVideoFormat_H264 || *g == MFVideoFormat_H264_ES {
        let (name, ten) = match p {
            66 => ("Baseline", false),
            77 => ("Main", false),
            88 => ("Extended", false),
            100 => ("High", false),
            110 => ("High 10", true),
            122 => ("High 4:2:2", true),
            244 => ("High 4:4:4", true),
            _ => ("", false),
        };
        return ("H.264 / AVC".into(), name.into(), ten);
    }
    if *g == MFVideoFormat_HEVC || *g == MFVideoFormat_HEVC_ES || *g == MFVideoFormat_H265 {
        let (name, ten) = match p {
            1 => ("Main", false),
            2 => ("Main 10", true),
            _ => ("", false),
        };
        return ("H.265 / HEVC".into(), name.into(), ten);
    }
    let name = if *g == MFVideoFormat_AV1 {
        "AV1"
    } else if *g == MFVideoFormat_VP90 {
        "VP9"
    } else if *g == MFVideoFormat_VP80 {
        "VP8"
    } else if *g == MFVideoFormat_MPEG2 {
        "MPEG-2"
    } else if *g == MFVideoFormat_MP4V || *g == MFVideoFormat_MP4S || *g == MFVideoFormat_M4S2 {
        "MPEG-4 Part 2"
    } else if *g == MFVideoFormat_MJPG {
        "Motion JPEG"
    } else if *g == MFVideoFormat_WMV3 {
        "WMV 9"
    } else if *g == MFVideoFormat_WVC1 {
        "VC-1"
    } else if *g == MFVideoFormat_DVSD || *g == MFVideoFormat_DV25 || *g == MFVideoFormat_DV50 {
        "DV"
    } else {
        return (fourcc(g), String::new(), false);
    };
    (name.into(), String::new(), false)
}

#[cfg(windows)]
fn audio_codec(g: &windows::core::GUID) -> String {
    use windows::Win32::Media::MediaFoundation::*;
    let n = if *g == MFAudioFormat_AAC || *g == MFAudioFormat_ADTS {
        "AAC"
    } else if *g == MFAudioFormat_MP3 {
        "MP3"
    } else if *g == MFAudioFormat_Dolby_AC3 {
        "Dolby AC-3"
    } else if *g == MFAudioFormat_Dolby_DDPlus {
        "Dolby E-AC-3"
    } else if *g == MFAudioFormat_PCM || *g == MFAudioFormat_LPCM {
        "PCM"
    } else if *g == MFAudioFormat_Float {
        crate::i18n::tr("PCM（浮点）")
    } else if *g == MFAudioFormat_FLAC {
        "FLAC"
    } else if *g == MFAudioFormat_ALAC {
        "ALAC"
    } else if *g == MFAudioFormat_Opus {
        "Opus"
    } else if *g == MFAudioFormat_Vorbis {
        "Vorbis"
    } else if *g == MFAudioFormat_WMAudioV8 || *g == MFAudioFormat_WMAudioV9 || *g == MFAudioFormat_WMAudio_Lossless {
        "WMA"
    } else if *g == MFAudioFormat_DTS || *g == MFAudioFormat_DTS_HD || *g == MFAudioFormat_DTS_RAW {
        "DTS"
    } else if *g == MFAudioFormat_AMR_NB || *g == MFAudioFormat_AMR_WB {
        "AMR"
    } else {
        return fourcc(g);
    };
    n.into()
}
