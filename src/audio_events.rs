//! Event-driven audio notifications: `IMMNotificationClient` for device
//! topology changes and `IAudioEndpointVolumeCallback` for mute/volume
//! changes on the watched input (microphone) and output endpoints.
//!
//! Runs on a dedicated MTA thread; callbacks arrive on COM threads and only
//! forward a small event through a sink closure (the runtime sends it into
//! its own channel). A slow poll in the runtime stays as a safety net.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::{
    IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
};
use windows::Win32::Media::Audio::{
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator,
    IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::core::{HRESULT, PCWSTR, Result};

use crate::audio::{self, Flow};

const RPC_E_CHANGED_MODE: HRESULT = HRESULT(0x80010106u32 as i32);

type Sink = Arc<dyn Fn(AudioEvent) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEvent {
    /// Endpoint topology changed (device added/removed/state/default).
    DevicesChanged(&'static str),
    /// The muted state of a watched microphone endpoint changed.
    InputMute(bool),
    /// A watched output endpoint changed its mute/volume state.
    OutputVolume { percent: u8, muted: bool },
}

pub struct WatchSpec {
    pub input: String,
    pub output: String,
}

enum WatchCmd {
    Resubscribe(WatchSpec),
    Stop,
}

pub struct AudioWatch {
    tx: Sender<WatchCmd>,
    join: Option<JoinHandle<()>>,
}

impl AudioWatch {
    pub fn start(sink: impl Fn(AudioEvent) + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel::<WatchCmd>();
        let sink: Sink = Arc::new(sink);
        let join = thread::Builder::new()
            .name("audio-events".to_string())
            .spawn(move || worker(rx, sink))
            .ok();
        Self { tx, join }
    }

    pub fn resubscribe(&self, spec: WatchSpec) {
        let _ = self.tx.send(WatchCmd::Resubscribe(spec));
    }
}

impl Drop for AudioWatch {
    fn drop(&mut self) {
        let _ = self.tx.send(WatchCmd::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[windows::core::implement(IMMNotificationClient)]
struct DeviceNotifier {
    sink: Mutex<Sink>,
}

impl DeviceNotifier {
    fn notify(&self, event: AudioEvent) {
        if let Ok(sink) = self.sink.lock() {
            (sink)(event);
        }
    }
}

impl IMMNotificationClient_Impl for DeviceNotifier_Impl {
    fn OnDeviceStateChanged(&self, _device_id: &PCWSTR, _new_state: DEVICE_STATE) -> Result<()> {
        self.notify(AudioEvent::DevicesChanged("device state changed"));
        Ok(())
    }

    fn OnDeviceAdded(&self, _device_id: &PCWSTR) -> Result<()> {
        self.notify(AudioEvent::DevicesChanged("device added"));
        Ok(())
    }

    fn OnDeviceRemoved(&self, _device_id: &PCWSTR) -> Result<()> {
        self.notify(AudioEvent::DevicesChanged("device removed"));
        Ok(())
    }

    fn OnDefaultDeviceChanged(&self, _flow: EDataFlow, _role: ERole, _id: &PCWSTR) -> Result<()> {
        self.notify(AudioEvent::DevicesChanged("default device changed"));
        Ok(())
    }

    fn OnPropertyValueChanged(&self, _device_id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

#[windows::core::implement(IAudioEndpointVolumeCallback)]
struct VolumeNotifier {
    sink: Mutex<Sink>,
    flow: Flow,
}

impl VolumeNotifier {
    fn notify(&self, event: AudioEvent) {
        if let Ok(sink) = self.sink.lock() {
            (sink)(event);
        }
    }
}

impl IAudioEndpointVolumeCallback_Impl for VolumeNotifier_Impl {
    fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if pnotify.is_null() {
            return Ok(());
        }
        // SAFETY: COM passes a valid pointer for the duration of the call;
        // only scalar fields are copied out immediately.
        let data = unsafe { &*pnotify };
        let muted = data.bMuted.as_bool();
        let percent = (data.fMasterVolume.clamp(0.0, 1.0) * 100.0).round() as u8;
        let event = match self.flow {
            Flow::Input => AudioEvent::InputMute(muted),
            Flow::Output => AudioEvent::OutputVolume { percent, muted },
        };
        self.notify(event);
        Ok(())
    }
}

struct Subscription {
    volume: IAudioEndpointVolume,
    callback: IAudioEndpointVolumeCallback,
}

fn subscribe(
    en: &IMMDeviceEnumerator,
    flow: Flow,
    spec: &str,
    sink: &Sink,
    subs: &mut Vec<Subscription>,
) {
    let devices = match audio::devices_for(en, flow, spec) {
        Ok(devices) => devices,
        Err(e) => {
            crate::log::warn(&format!(
                "audio events: cannot watch {} endpoint: {e}",
                flow.label()
            ));
            return;
        }
    };
    for device in devices {
        match audio::endpoint_volume(&device) {
            Ok(volume) => {
                let callback: IAudioEndpointVolumeCallback = VolumeNotifier {
                    sink: Mutex::new(Arc::clone(sink)),
                    flow,
                }
                .into();
                match unsafe { volume.RegisterControlChangeNotify(&callback) } {
                    Ok(()) => subs.push(Subscription { volume, callback }),
                    Err(e) => crate::log::warn(&format!(
                        "audio events: register {} volume callback failed: {e}",
                        flow.label()
                    )),
                }
            }
            Err(e) => crate::log::warn(&format!(
                "audio events: {} endpoint volume failed: {e}",
                flow.label()
            )),
        }
    }
}

fn worker(rx: Receiver<WatchCmd>, sink: Sink) {
    // MTA: COM calls our callbacks directly on RPC threads (no message pump
    // needed) and the worker can simply block on the command channel.
    let owns_com = match unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
        Ok(()) => true,
        Err(e) if e.code() == RPC_E_CHANGED_MODE => false,
        Err(e) => {
            crate::log::warn(&format!("audio events: CoInitializeEx failed: {e}"));
            return;
        }
    };
    let en: IMMDeviceEnumerator =
        match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
            Ok(en) => en,
            Err(e) => {
                crate::log::warn(&format!("audio events: MMDeviceEnumerator failed: {e}"));
                if owns_com {
                    unsafe { CoUninitialize() };
                }
                return;
            }
        };
    let notifier: IMMNotificationClient = DeviceNotifier {
        sink: Mutex::new(Arc::clone(&sink)),
    }
    .into();
    let registered = unsafe { en.RegisterEndpointNotificationCallback(&notifier) };
    if let Err(e) = &registered {
        crate::log::warn(&format!(
            "audio events: register notification client failed: {e}"
        ));
    }
    let mut subs: Vec<Subscription> = Vec::new();
    let mut current: Option<(String, String)> = None;
    loop {
        let cmd = match rx.recv() {
            Ok(cmd) => cmd,
            Err(_) => WatchCmd::Stop,
        };
        match cmd {
            WatchCmd::Stop => break,
            WatchCmd::Resubscribe(spec) => {
                // Slider drags re-apply the config many times with the same
                // endpoints; do not churn COM registrations for nothing.
                let key = (spec.input.clone(), spec.output.clone());
                if current.as_ref() == Some(&key) {
                    continue;
                }
                current = Some(key);
                for sub in subs.drain(..) {
                    unsafe {
                        let _ = sub.volume.UnregisterControlChangeNotify(&sub.callback);
                    }
                }
                subscribe(&en, Flow::Input, &spec.input, &sink, &mut subs);
                subscribe(&en, Flow::Output, &spec.output, &sink, &mut subs);
            }
        }
    }
    for sub in subs.drain(..) {
        unsafe {
            let _ = sub.volume.UnregisterControlChangeNotify(&sub.callback);
        }
    }
    if registered.is_ok() {
        unsafe {
            let _ = en.UnregisterEndpointNotificationCallback(&notifier);
        }
    }
    drop(en);
    drop(notifier);
    if owns_com {
        unsafe { CoUninitialize() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_event_variants_are_copyable_and_comparable() {
        let a = AudioEvent::DevicesChanged("device added");
        let b = a;
        assert_eq!(a, b);
        assert_ne!(AudioEvent::InputMute(true), AudioEvent::InputMute(false));
        assert_ne!(
            AudioEvent::OutputVolume {
                percent: 40,
                muted: false
            },
            AudioEvent::OutputVolume {
                percent: 40,
                muted: true
            }
        );
    }

    #[test]
    fn watch_start_and_stop_is_quick() {
        let watch = AudioWatch::start(|_| {});
        watch.resubscribe(WatchSpec {
            input: String::new(),
            output: String::new(),
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        let t = std::time::Instant::now();
        drop(watch);
        assert!(
            t.elapsed() < std::time::Duration::from_secs(3),
            "AudioWatch::drop took {:?}",
            t.elapsed()
        );
    }
}
