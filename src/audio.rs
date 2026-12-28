//! Minimal Core Audio wrapper: endpoint enumeration, mute and volume control.
//!
//! All functions initialize a COM apartment (STA) on the calling thread and
//! drop it on return, so they are safe to call from a CLI or from a dedicated
//! worker thread. No global state is kept here.

use std::ffi::c_void;

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, EDataFlow, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
    eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, STGM_READ,
};
use windows::core::{HSTRING, PWSTR};

const NO_EVENT: *const windows::core::GUID = std::ptr::null();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Input,
    Output,
}

impl Flow {
    fn data_flow(self) -> EDataFlow {
        match self {
            Flow::Input => eCapture,
            Flow::Output => eRender,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Flow::Input => "input",
            Flow::Output => "output",
        }
    }
}

/// Snapshot of an audio endpoint, enough for CLI output and future UI.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub muted: Option<bool>,
    pub volume: Option<f32>,
}

impl Endpoint {
    /// Compact one-line status, e.g. `[MUTED]  82.4%  Microphone (USB)`.
    pub fn describe(&self) -> String {
        let mute = match self.muted {
            Some(true) => "MUTED",
            Some(false) => "live ",
            None => "  ?  ",
        };
        let vol = match self.volume {
            Some(v) => format!("{:>5.1}%", v * 100.0),
            None => "    ? ".into(),
        };
        format!("[{mute}] {vol}  {}", self.name)
    }
}

/// RAII guard for a COM apartment initialized on the current thread.
struct ComApartment;

impl ComApartment {
    fn init() -> Result<Self, String> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok() }
            .map_err(|e| format!("CoInitializeEx failed: {e}"))?;
        Ok(ComApartment)
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

/// Takes ownership of a COM-allocated wide string and frees it.
fn take_pwstr(p: PWSTR) -> String {
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as *const c_void)) };
    s
}

fn enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|e| format!("failed to create MMDeviceEnumerator: {e}"))
}

fn endpoint_volume(device: &IMMDevice) -> Result<IAudioEndpointVolume, String> {
    unsafe { device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) }
        .map_err(|e| format!("failed to activate IAudioEndpointVolume: {e}"))
}

fn endpoint_name(device: &IMMDevice) -> String {
    unsafe {
        device
            .OpenPropertyStore(STGM_READ)
            .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
            .map(|value| value.to_string())
            .unwrap_or_else(|_| "(unknown device)".to_string())
    }
}

fn endpoint_id(device: &IMMDevice) -> Result<String, String> {
    let id = unsafe { device.GetId() }.map_err(|e| format!("GetId failed: {e}"))?;
    Ok(take_pwstr(id))
}

fn snapshot(device: &IMMDevice, id: String, is_default: bool) -> Endpoint {
    let name = endpoint_name(device);
    let (muted, volume) = match endpoint_volume(device) {
        Ok(vol) => unsafe {
            (
                vol.GetMute().ok().map(|b| b.as_bool()),
                vol.GetMasterVolumeLevelScalar().ok(),
            )
        },
        Err(_) => (None, None),
    };
    Endpoint {
        id,
        name,
        is_default,
        muted,
        volume,
    }
}

fn is_default_endpoint(en: &IMMDeviceEnumerator, flow: Flow, id: &str) -> bool {
    unsafe {
        en.GetDefaultAudioEndpoint(flow.data_flow(), eConsole)
            .ok()
            .and_then(|d| d.GetId().ok())
            .map(|p| take_pwstr(p) == id)
            .unwrap_or(false)
    }
}

struct Target {
    id: String,
    device: IMMDevice,
}

/// Resolves `None`/`default` to the default endpoint of `flow`; otherwise
/// matches an active endpoint by exact id or by case-insensitive substring of
/// its friendly name (must be unambiguous).
fn resolve(en: &IMMDeviceEnumerator, flow: Flow, spec: Option<&str>) -> Result<Target, String> {
    let spec = spec.map(str::trim).filter(|s| !s.is_empty());
    match spec {
        None | Some("default") => {
            let device = unsafe { en.GetDefaultAudioEndpoint(flow.data_flow(), eConsole) }
                .map_err(|e| format!("no default {} audio endpoint: {e}", flow.label()))?;
            let id = endpoint_id(&device)?;
            Ok(Target { id, device })
        }
        Some(spec) => {
            let collection =
                unsafe { en.EnumAudioEndpoints(flow.data_flow(), DEVICE_STATE_ACTIVE) }
                    .map_err(|e| format!("EnumAudioEndpoints failed: {e}"))?;
            let count =
                unsafe { collection.GetCount() }.map_err(|e| format!("GetCount failed: {e}"))?;
            let needle = spec.to_lowercase();
            let mut exact: Option<String> = None;
            let mut by_name: Vec<(String, String)> = Vec::new();
            for index in 0..count {
                let device = unsafe { collection.Item(index) }
                    .map_err(|e| format!("Item({index}) failed: {e}"))?;
                let id = endpoint_id(&device)?;
                if id == spec {
                    exact = Some(id);
                    break;
                }
                let name = endpoint_name(&device);
                if name.to_lowercase().contains(&needle) {
                    by_name.push((id, name));
                }
            }
            let id = match exact {
                Some(id) => id,
                None => match by_name.len() {
                    0 => {
                        return Err(format!(
                            "no active {} endpoint matches `{spec}`",
                            flow.label()
                        ));
                    }
                    1 => by_name.remove(0).0,
                    _ => {
                        let list = by_name
                            .iter()
                            .map(|(id, name)| format!("  {name}\n    {id}"))
                            .collect::<Vec<_>>()
                            .join("\n");
                        return Err(format!(
                            "`{spec}` matches several {} endpoints, be more specific:\n{list}",
                            flow.label()
                        ));
                    }
                },
            };
            let device = unsafe { en.GetDevice(&HSTRING::from(id.as_str())) }
                .map_err(|e| format!("GetDevice failed: {e}"))?;
            Ok(Target { id, device })
        }
    }
}

/// Lists all active endpoints of the given flow.
pub fn list(flow: Flow) -> Result<Vec<Endpoint>, String> {
    let _com = ComApartment::init()?;
    let en = enumerator()?;
    let collection = unsafe { en.EnumAudioEndpoints(flow.data_flow(), DEVICE_STATE_ACTIVE) }
        .map_err(|e| format!("EnumAudioEndpoints failed: {e}"))?;
    let count = unsafe { collection.GetCount() }.map_err(|e| format!("GetCount failed: {e}"))?;
    let mut endpoints = Vec::with_capacity(count as usize);
    for index in 0..count {
        let device =
            unsafe { collection.Item(index) }.map_err(|e| format!("Item({index}) failed: {e}"))?;
        let id = endpoint_id(&device)?;
        let is_default = is_default_endpoint(&en, flow, &id);
        endpoints.push(snapshot(&device, id, is_default));
    }
    Ok(endpoints)
}

/// Runs `f` with the endpoint of `flow` inside an initialized COM apartment.
/// The device reference must not outlive the closure.
pub(crate) fn with_device<T>(
    flow: Flow,
    spec: Option<&str>,
    f: impl FnOnce(&IMMDevice) -> Result<T, String>,
) -> Result<T, String> {
    let _com = ComApartment::init()?;
    let en = enumerator()?;
    let target = resolve(&en, flow, spec)?;
    f(&target.device)
}

/// Reads the state of a single endpoint (default one when `spec` is `None`).
pub fn state(flow: Flow, spec: Option<&str>) -> Result<Endpoint, String> {
    let _com = ComApartment::init()?;
    let en = enumerator()?;
    let target = resolve(&en, flow, spec)?;
    let is_default = is_default_endpoint(&en, flow, &target.id);
    Ok(snapshot(&target.device, target.id, is_default))
}

fn with_volume<F>(flow: Flow, spec: Option<&str>, action: F) -> Result<Endpoint, String>
where
    F: FnOnce(&IAudioEndpointVolume) -> windows::core::Result<()>,
{
    let _com = ComApartment::init()?;
    let en = enumerator()?;
    let target = resolve(&en, flow, spec)?;
    let volume = endpoint_volume(&target.device)?;
    action(&volume).map_err(|e| format!("audio operation failed: {e}"))?;
    let is_default = is_default_endpoint(&en, flow, &target.id);
    Ok(snapshot(&target.device, target.id, is_default))
}

/// Sets the mute state of an endpoint and returns its resulting state.
pub fn set_mute(flow: Flow, spec: Option<&str>, muted: bool) -> Result<Endpoint, String> {
    with_volume(flow, spec, |vol| unsafe { vol.SetMute(muted, NO_EVENT) })
}

/// Flips the mute state of an endpoint and returns its resulting state.
pub fn toggle_mute(flow: Flow, spec: Option<&str>) -> Result<Endpoint, String> {
    with_volume(flow, spec, |vol| {
        let current = unsafe { vol.GetMute() }?;
        unsafe { vol.SetMute(!current.as_bool(), NO_EVENT) }
    })
}

/// Sets the master volume of an endpoint (`scalar` in `0.0..=1.0`).
pub fn set_volume(flow: Flow, spec: Option<&str>, scalar: f32) -> Result<Endpoint, String> {
    let scalar = scalar.clamp(0.0, 1.0);
    with_volume(flow, spec, |vol| unsafe {
        vol.SetMasterVolumeLevelScalar(scalar, NO_EVENT)
    })
}

/// Steps the volume of the default endpoint of `flow` by `delta` every
/// `interval` while `keep_going()` stays true. The endpoint is resolved once
/// (no per-step COM setup), so the repeat loop stays responsive. Returns the
/// final scalar volume.
pub fn repeat_volume(
    flow: Flow,
    delta: f32,
    interval: std::time::Duration,
    keep_going: impl Fn() -> bool,
) -> Result<f32, String> {
    let _com = ComApartment::init()?;
    let en = enumerator()?;
    let target = resolve(&en, flow, None)?;
    let volume = endpoint_volume(&target.device)?;
    let mut current = unsafe { volume.GetMasterVolumeLevelScalar() }
        .map_err(|e| format!("failed to read volume: {e}"))?;
    while keep_going() {
        let next = (current + delta).clamp(0.0, 1.0);
        if (next - current).abs() > f32::EPSILON {
            unsafe { volume.SetMasterVolumeLevelScalar(next, NO_EVENT) }
                .map_err(|e| format!("failed to set volume: {e}"))?;
            current = next;
        }
        let deadline = std::time::Instant::now() + interval;
        while std::time::Instant::now() < deadline {
            if !keep_going() {
                return Ok(current);
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    Ok(current)
}
