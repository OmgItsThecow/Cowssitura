//! Cross-platform audio device discovery via `cpal` (WASAPI on Windows, ALSA/PipeWire/JACK on Linux).

use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};

use crate::error::{AudioEngineError, Result};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub is_input: bool,
    pub default_sample_rate: u32,
    pub channels: u16,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioDeviceList {
    pub inputs: Vec<AudioDeviceInfo>,
    pub outputs: Vec<AudioDeviceInfo>,
}

/// Enumerate available input and output audio devices on the current host.
pub fn list_audio_devices() -> Result<AudioDeviceList> {
    let host = cpal::default_host();
    let default_in_name = host
        .default_input_device()
        .and_then(|d| d.name().ok());
    let default_out_name = host
        .default_output_device()
        .and_then(|d| d.name().ok());

    let mut inputs = Vec::new();
    if let Ok(devs) = host.input_devices() {
        for dev in devs {
            if let Ok(name) = dev.name() {
                let cfg = dev.default_input_config().ok();
                inputs.push(AudioDeviceInfo {
                    is_default: default_in_name.as_deref() == Some(name.as_str()),
                    is_input: true,
                    default_sample_rate: cfg.as_ref().map(|c| c.sample_rate().0).unwrap_or(48_000),
                    channels: cfg.as_ref().map(|c| c.channels()).unwrap_or(1),
                    name,
                });
            }
        }
    }

    let mut outputs = Vec::new();
    if let Ok(devs) = host.output_devices() {
        for dev in devs {
            if let Ok(name) = dev.name() {
                let cfg = dev.default_output_config().ok();
                outputs.push(AudioDeviceInfo {
                    is_default: default_out_name.as_deref() == Some(name.as_str()),
                    is_input: false,
                    default_sample_rate: cfg.as_ref().map(|c| c.sample_rate().0).unwrap_or(48_000),
                    channels: cfg.as_ref().map(|c| c.channels()).unwrap_or(2),
                    name,
                });
            }
        }
    }

    Ok(AudioDeviceList { inputs, outputs })
}

pub fn find_input_device(name: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    match name {
        Some(target) => {
            let devs = host
                .input_devices()
                .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
            for dev in devs {
                if dev.name().ok().as_deref() == Some(target) {
                    return Ok(dev);
                }
            }
            Err(AudioEngineError::DeviceNotFound(target.to_string()))
        }
        None => host
            .default_input_device()
            .ok_or_else(|| AudioEngineError::DeviceNotFound("default input".into())),
    }
}

pub fn find_output_device(name: Option<&str>) -> Result<cpal::Device> {
    let host = cpal::default_host();
    match name {
        Some(target) => {
            let devs = host
                .output_devices()
                .map_err(|e| AudioEngineError::Stream(e.to_string()))?;
            for dev in devs {
                if dev.name().ok().as_deref() == Some(target) {
                    return Ok(dev);
                }
            }
            Err(AudioEngineError::DeviceNotFound(target.to_string()))
        }
        None => host
            .default_output_device()
            .ok_or_else(|| AudioEngineError::DeviceNotFound("default output".into())),
    }
}

/// Configure `AVAudioSession` on iOS for low-latency full-duplex studio practice
/// (`PlayAndRecord`, `Measurement` mode to bypass OS AGC/noise-suppression, and
/// `DefaultToSpeaker` + Bluetooth routing). No-op on desktop platforms.
pub fn configure_ios_audio_session() {
    #[cfg(target_os = "ios")]
    unsafe {
        use std::ffi::{c_char, c_void};

        #[link(name = "objc", kind = "dylib")]
        #[link(name = "Foundation", kind = "framework")]
        #[link(name = "AVFoundation", kind = "framework")]
        extern "C-unwind" {
            fn objc_getClass(name: *const c_char) -> *mut c_void;
            fn sel_registerName(name: *const c_char) -> *mut c_void;
            fn objc_msgSend();
            fn objc_autoreleasePoolPush() -> *mut c_void;
            fn objc_autoreleasePoolPop(pool: *mut c_void);
        }

        type MsgId = unsafe extern "C-unwind" fn(*mut c_void, *mut c_void) -> *mut c_void;
        type MsgStr =
            unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, *const c_char) -> *mut c_void;
        type MsgCat = unsafe extern "C-unwind" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
            usize,
            *mut *mut c_void,
        ) -> c_char;
        type MsgF64 =
            unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, f64, *mut *mut c_void) -> c_char;
        type MsgBool =
            unsafe extern "C-unwind" fn(*mut c_void, *mut c_void, c_char, *mut *mut c_void)
                -> c_char;

        let pool = objc_autoreleasePoolPush();
        let send_id: MsgId = std::mem::transmute(objc_msgSend as *const ());
        let send_str: MsgStr = std::mem::transmute(objc_msgSend as *const ());
        let send_cat: MsgCat = std::mem::transmute(objc_msgSend as *const ());
        let send_f64: MsgF64 = std::mem::transmute(objc_msgSend as *const ());
        let send_bool: MsgBool = std::mem::transmute(objc_msgSend as *const ());

        let log_ns_error = |label: &str, err: *mut c_void| {
            if !err.is_null() {
                let desc_obj = send_id(err, sel_registerName(b"localizedDescription\0".as_ptr().cast()));
                if !desc_obj.is_null() {
                    let utf8 = send_id(desc_obj, sel_registerName(b"UTF8String\0".as_ptr().cast()))
                        as *const c_char;
                    if !utf8.is_null() {
                        let msg = std::ffi::CStr::from_ptr(utf8).to_string_lossy();
                        eprintln!("[cowssitura] AVAudioSession {label} error: {msg}");
                        return;
                    }
                }
                eprintln!("[cowssitura] AVAudioSession {label} failed with NSError");
            }
        };

        let av_cls = objc_getClass(b"AVAudioSession\0".as_ptr().cast());
        let ns_str_cls = objc_getClass(b"NSString\0".as_ptr().cast());
        if av_cls.is_null() || ns_str_cls.is_null() {
            objc_autoreleasePoolPop(pool);
            return;
        }

        let session = send_id(av_cls, sel_registerName(b"sharedInstance\0".as_ptr().cast()));
        if session.is_null() {
            objc_autoreleasePoolPop(pool);
            return;
        }

        let sel_utf8 = sel_registerName(b"stringWithUTF8String:\0".as_ptr().cast());
        let category = send_str(
            ns_str_cls,
            sel_utf8,
            b"AVAudioSessionCategoryPlayAndRecord\0".as_ptr().cast(),
        );
        let mode = send_str(
            ns_str_cls,
            sel_utf8,
            b"AVAudioSessionModeMeasurement\0".as_ptr().cast(),
        );
        if category.is_null() || mode.is_null() {
            objc_autoreleasePoolPop(pool);
            return;
        }

        let mut err: *mut c_void = std::ptr::null_mut();
        // Options: AllowBluetooth (0x4) | DefaultToSpeaker (0x8).
        // Deliberately omit AllowBluetoothA2DP (0x20) to avoid 150–300 ms A2DP output latency.
        if send_cat(
            session,
            sel_registerName(b"setCategory:mode:options:error:\0".as_ptr().cast()),
            category,
            mode,
            0x04 | 0x08,
            &mut err,
        ) == 0
        {
            log_ns_error("setCategory", err);
        }
        err = std::ptr::null_mut();
        if send_f64(
            session,
            sel_registerName(b"setPreferredSampleRate:error:\0".as_ptr().cast()),
            48_000.0,
            &mut err,
        ) == 0
        {
            log_ns_error("setPreferredSampleRate", err);
        }
        err = std::ptr::null_mut();
        if send_f64(
            session,
            sel_registerName(b"setPreferredIOBufferDuration:error:\0".as_ptr().cast()),
            0.005333,
            &mut err,
        ) == 0
        {
            log_ns_error("setPreferredIOBufferDuration", err);
        }
        err = std::ptr::null_mut();
        if send_bool(
            session,
            sel_registerName(b"setActive:error:\0".as_ptr().cast()),
            1,
            &mut err,
        ) == 0
        {
            log_ns_error("setActive", err);
        }
        objc_autoreleasePoolPop(pool);
    }
}
