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
