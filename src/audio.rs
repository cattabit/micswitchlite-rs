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
/// If the thread was already initialized in another mode (e.g. the MTA
/// audio-events worker), COM is still usable and the guard simply does not
/// call CoUninitialize.
struct ComApartment {
    owns: bool,
}

const RPC_E_CHANGED_MODE: windows::core::HRESULT = windows::core::HRESULT(0x80010106u32 as i32);

impl ComApartment {
    fn init() -> Result<Self, String> {
        match unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok() {
            Ok(()) => Ok(ComApartment { owns: true }),
            Err(e) if e.code() == RPC_E_CHANGED_MODE => Ok(ComApartment { owns: false }),
            Err(e) => Err(format!("CoInitializeEx failed: {e}")),
        }
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.owns {
            unsafe { CoUninitialize() };
        }
    }
}

/// Takes ownership of a COM-allocated wide string and frees it.
fn take_pwstr(p: PWSTR) -> String {
    let s = unsafe { p.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(p.0 as *const c_void)) };
    s
}

pub(crate) fn enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
        .map_err(|e| format!("failed to create MMDeviceEnumerator: {e}"))
}

pub(crate) fn endpoint_volume(device: &IMMDevice) -> Result<IAudioEndpointVolume, String> {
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
    spec: &str,
    delta: f32,
    interval: std::time::Duration,
    keep_going: impl Fn() -> bool,
) -> Result<f32, String> {
    let _com = ComApartment::init()?;
    let en = enumerator()?;
    let target = resolve(&en, flow, single_spec(spec))?;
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

/// Resolves the watched endpoint(s) for the event-driven audio watcher:
/// `all` -> every active endpoint, otherwise the single resolved endpoint.
pub(crate) fn devices_for(
    en: &IMMDeviceEnumerator,
    flow: Flow,
    spec: &str,
) -> Result<Vec<IMMDevice>, String> {
    if is_all(spec) {
        active_devices(en, flow)
    } else {
        resolve(en, flow, single_spec(spec)).map(|target| vec![target.device])
    }
}

/// True when `spec` means "every active endpoint of the flow".
pub fn is_all(spec: &str) -> bool {
    spec.trim().eq_ignore_ascii_case("all")
}

/// Maps a config spec to the single-endpoint resolver argument:
/// empty / "default" => None, otherwise Some(spec).
pub fn single_spec(spec: &str) -> Option<&str> {
    let s = spec.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("default") {
        None
    } else {
        Some(s)
    }
}

fn active_devices(en: &IMMDeviceEnumerator, flow: Flow) -> Result<Vec<IMMDevice>, String> {
    let collection = unsafe { en.EnumAudioEndpoints(flow.data_flow(), DEVICE_STATE_ACTIVE) }
        .map_err(|e| format!("EnumAudioEndpoints failed: {e}"))?;
    let count = unsafe { collection.GetCount() }.map_err(|e| format!("GetCount failed: {e}"))?;
    let mut devices = Vec::with_capacity(count as usize);
    for index in 0..count {
        devices.push(
            unsafe { collection.Item(index) }.map_err(|e| format!("Item({index}) failed: {e}"))?,
        );
    }
    Ok(devices)
}

fn all_endpoint(
    flow: Flow,
    devices_count: usize,
    muted: Option<bool>,
    volume: Option<f32>,
) -> Endpoint {
    let label = match flow {
        Flow::Input => "microphones",
        Flow::Output => "output devices",
    };
    Endpoint {
        id: "all".to_string(),
        name: format!("All {label} ({devices_count})"),
        is_default: false,
        muted,
        volume,
    }
}

/// State of an endpoint spec; "all" aggregates every active endpoint of the flow.
pub fn state_any(flow: Flow, spec: &str) -> Result<Endpoint, String> {
    if is_all(spec) {
        let _com = ComApartment::init()?;
        let en = enumerator()?;
        let devices = active_devices(&en, flow)?;
        if devices.is_empty() {
            return Err(format!("no active {} endpoints", flow.label()));
        }
        let mut muted_any = false;
        let mut volume = None;
        for device in &devices {
            if let Ok(vol) = endpoint_volume(device) {
                if let Ok(muted) = unsafe { vol.GetMute() } {
                    if muted.as_bool() {
                        muted_any = true;
                    }
                }
                if volume.is_none() {
                    volume = unsafe { vol.GetMasterVolumeLevelScalar() }.ok();
                }
            }
        }
        return Ok(all_endpoint(flow, devices.len(), Some(muted_any), volume));
    }
    state(flow, single_spec(spec))
}

/// Sets mute on every active endpoint ("all") or on a single one.
pub fn set_mute_any(flow: Flow, spec: &str, muted: bool) -> Result<Endpoint, String> {
    if is_all(spec) {
        let _com = ComApartment::init()?;
        let en = enumerator()?;
        let devices = active_devices(&en, flow)?;
        if devices.is_empty() {
            return Err(format!("no active {} endpoints", flow.label()));
        }
        let mut ok = 0usize;
        let mut last_err = None;
        let mut volume = None;
        for device in &devices {
            match endpoint_volume(device) {
                Ok(vol) => match unsafe { vol.SetMute(muted, NO_EVENT) } {
                    Ok(()) => {
                        ok += 1;
                        if volume.is_none() {
                            volume = unsafe { vol.GetMasterVolumeLevelScalar() }.ok();
                        }
                    }
                    Err(e) => last_err = Some(format!("SetMute failed: {e}")),
                },
                Err(e) => last_err = Some(e),
            }
        }
        if ok == 0 {
            return Err(last_err.unwrap_or_else(|| "failed to set mute".to_string()));
        }
        return Ok(all_endpoint(flow, devices.len(), Some(muted), volume));
    }
    set_mute(flow, single_spec(spec), muted)
}

/// Toggles mute: for "all", mutes everything unless something is muted, in
/// which case everything gets unmuted.
pub fn toggle_mute_any(flow: Flow, spec: &str) -> Result<Endpoint, String> {
    if is_all(spec) {
        let current = state_any(flow, "all")?;
        let target = !current.muted.unwrap_or(false);
        set_mute_any(flow, "all", target)
    } else {
        toggle_mute(flow, single_spec(spec))
    }
}

/// Sets volume on every active endpoint ("all") or on a single one.
pub fn set_volume_any(flow: Flow, spec: &str, scalar: f32) -> Result<Endpoint, String> {
    if is_all(spec) {
        let scalar = scalar.clamp(0.0, 1.0);
        let _com = ComApartment::init()?;
        let en = enumerator()?;
        let devices = active_devices(&en, flow)?;
        if devices.is_empty() {
            return Err(format!("no active {} endpoints", flow.label()));
        }
        let mut ok = 0usize;
        let mut last_err = None;
        let mut muted_any = false;
        for device in &devices {
            match endpoint_volume(device) {
                Ok(vol) => match unsafe { vol.SetMasterVolumeLevelScalar(scalar, NO_EVENT) } {
                    Ok(()) => {
                        ok += 1;
                        if let Ok(muted) = unsafe { vol.GetMute() } {
                            if muted.as_bool() {
                                muted_any = true;
                            }
                        }
                    }
                    Err(e) => last_err = Some(format!("SetMasterVolumeLevelScalar failed: {e}")),
                },
                Err(e) => last_err = Some(e),
            }
        }
        if ok == 0 {
            return Err(last_err.unwrap_or_else(|| "failed to set volume".to_string()));
        }
        return Ok(all_endpoint(
            flow,
            devices.len(),
            Some(muted_any),
            Some(scalar),
        ));
    }
    set_volume(flow, single_spec(spec), scalar)
}
