//! The GPU device for GPU layers (`docs/gpu-layers.md`, phase 2): one device for the
//! process, made only when a layer wants one, on a worker thread so the window never waits,
//! released when nothing has needed it for a while, and survived when the driver loses it.
//!
//! [`Devices`] is the platform-free part: a state machine over a [`Backend`] that makes the
//! real device (Direct2D on D3D11 on Windows, `d3d11.rs`; vello on wgpu later elsewhere).
//! Tests drive it with a fake backend; the window drives it once per frame:
//!
//! 1. `want(true)` while any paint node is `Wanting` or on the GPU: the first call starts
//!    the backend's `create` on a worker thread ([`crate::layers::Device::Creating`]).
//! 2. `poll(now)` picks up the result: `Ready`, or `Unavailable` when it failed or was
//!    refused (a software adapter, a remote session, the app turned the GPU off).
//! 3. A lost device (driver update, TDR, reset) drops every layer to the CPU at once; one
//!    new device is tried after [`RETRY_S`]; a second loss in the process turns the GPU off.
//! 4. `want(false)` for [`crate::layers::RELEASE_S`] seconds releases the device and its
//!    memory.

#[cfg(all(windows, feature = "gpu"))]
pub mod d3d11;
#[cfg(all(windows, feature = "gpu"))]
mod dll;

/// `DCompositionCreateDevice`, loaded on first use (for the window's GPU layers).
///
/// # Safety
/// `T` must be an interface `DCompositionCreateDevice` makes (`IDCompositionDevice`): the
/// pointer it returns is taken as a `T`.
#[cfg(all(windows, feature = "gpu"))]
pub unsafe fn dll_dcomp<T: windows::core::Interface>(dxgi: &windows::Win32::Graphics::Dxgi::IDXGIDevice) -> windows::core::Result<T> {
    unsafe { dll::dcomp_create_device(windows::core::Interface::as_raw(dxgi)) }
}
#[cfg(all(windows, feature = "gpu"))]
pub mod d2d;

use crate::layers::Device;
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// Seconds after a device loss before one new device is tried.
pub const RETRY_S: f32 = 2.0;

/// Why there is no device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// No hardware adapter, or only a software one (Microsoft Basic Render Driver, WARP).
    SoftwareAdapter,
    /// A remote desktop session: the GPU is the remote machine's problem, pixels go over the
    /// wire anyway.
    RemoteSession,
    /// The app or the user turned GPU layers off.
    TurnedOff,
    /// Creating it failed (the driver's error, as text).
    Failed(String),
    /// The device was lost twice in this process.
    LostTwice,
}

/// What a backend reports about its adapter, for logs, benches and the memory budget.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AdapterInfo {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    /// Bytes of GPU memory the adapter says this process may use now.
    pub budget: u64,
    /// Milliseconds the creation took (on the worker thread).
    pub create_ms: f64,
}

/// Makes and checks the real device. `create` runs on a worker thread.
pub trait Backend: Send + 'static {
    type Device: Send + 'static;
    fn create(&self) -> Result<(Self::Device, AdapterInfo), Refusal>;
    /// The device was lost (removed or reset by the driver).
    fn is_lost(device: &Self::Device) -> bool;
}

/// What the worker thread sends back: the device and what its adapter is, or why not.
type Created<B> = Result<(<B as Backend>::Device, AdapterInfo), Refusal>;

/// The device's lifetime: see the module's documentation.
pub struct Devices<B: Backend + Clone> {
    backend: B,
    device: Option<B::Device>,
    pub info: Option<AdapterInfo>,
    pub state: Device,
    pub refusal: Option<Refusal>,
    pending: Option<Receiver<Created<B>>>,
    losses: u32,
    retry_at: Option<Instant>,
    idle_since: Option<Instant>,
    wanted: bool,
}

impl<B: Backend + Clone> Devices<B> {
    pub fn new(backend: B) -> Devices<B> {
        Devices { backend, device: None, info: None, state: Device::None, refusal: None, pending: None, losses: 0, retry_at: None, idle_since: None, wanted: false }
    }

    /// The device, when ready.
    pub fn device(&self) -> Option<&B::Device> {
        self.device.as_ref()
    }

    /// Whether some layer wants the GPU this frame. Starts a device when needed.
    pub fn want(&mut self, wanted: bool, now: Instant) {
        self.wanted = wanted;
        if wanted {
            self.idle_since = None;
            if self.state == Device::None && self.retry_at.is_none_or(|t| now >= t) {
                self.start();
            }
        } else if self.idle_since.is_none() {
            self.idle_since = Some(now);
        }
    }

    fn start(&mut self) {
        let (tx, rx) = channel();
        let b = self.backend.clone();
        std::thread::Builder::new()
            .name("hyperpane-gpu-device".into())
            .spawn(move || {
                let _ = tx.send(b.create());
            })
            .ok();
        self.pending = Some(rx);
        self.state = Device::Creating;
        self.retry_at = None;
    }

    /// Once a frame: picks up a device being made, notices a lost one, releases an idle one.
    /// Returns true when the state changed (the window then lets the layer policy know).
    pub fn poll(&mut self, now: Instant) -> bool {
        let before = self.state;
        if let Some(rx) = &self.pending {
            if let Ok(r) = rx.try_recv() {
                self.pending = None;
                match r {
                    Ok((d, info)) => {
                        self.device = Some(d);
                        self.info = Some(info);
                        self.state = Device::Ready;
                    }
                    Err(why) => {
                        self.refusal = Some(why);
                        self.state = Device::Unavailable;
                    }
                }
            }
        }
        if let Some(d) = &self.device {
            if B::is_lost(d) {
                self.device = None;
                self.losses += 1;
                if self.losses >= 2 {
                    self.refusal = Some(Refusal::LostTwice);
                    self.state = Device::Unavailable;
                } else {
                    // The CPU draws every layer from this frame; one new device in a while.
                    self.state = Device::None;
                    self.retry_at = Some(now + Duration::from_secs_f32(RETRY_S));
                }
            }
        }
        if self.state == Device::None && self.wanted && self.retry_at.is_some_and(|t| now >= t) {
            self.start();
        }
        if !self.wanted && self.state == Device::Ready && self.idle_since.is_some_and(|t| now.duration_since(t).as_secs_f32() >= crate::layers::RELEASE_S) {
            self.device = None;
            self.state = Device::None;
        }
        self.state != before
    }

    /// Behaves as if the driver had lost the device (for self-tests: a real loss needs a
    /// driver reset): the device goes now, the next `poll` reports it, one retry follows.
    pub fn simulate_loss(&mut self, now: Instant) {
        if self.device.take().is_some() {
            self.losses += 1;
            self.state = if self.losses >= 2 { Device::Unavailable } else { Device::None };
            if self.losses >= 2 {
                self.refusal = Some(Refusal::LostTwice);
            } else {
                self.retry_at = Some(now + Duration::from_secs_f32(RETRY_S));
            }
        }
    }

    /// Turns GPU layers off for good (an app setting): the device goes, layers stay on the CPU.
    pub fn turn_off(&mut self) {
        self.device = None;
        self.pending = None;
        self.refusal = Some(Refusal::TurnedOff);
        self.state = Device::Unavailable;
    }

    /// Whether a layer of `w`×`h` device pixels (two buffers) fits what the adapter allows.
    pub fn fits(&self, w: u32, h: u32) -> bool {
        let need = w as u64 * h as u64 * 4 * 2;
        self.info.as_ref().is_none_or(|i| i.budget == 0 || need <= i.budget / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    /// A device that is lost when the shared flag says so.
    struct Fake {
        lost: Arc<AtomicU32>,
        id: u32,
    }

    #[derive(Clone)]
    struct FakeBackend {
        fail: bool,
        made: Arc<AtomicU32>,
        lost: Arc<AtomicU32>,
    }

    impl Backend for FakeBackend {
        type Device = Fake;
        fn create(&self) -> Result<(Fake, AdapterInfo), Refusal> {
            std::thread::sleep(Duration::from_millis(20));
            if self.fail {
                return Err(Refusal::SoftwareAdapter);
            }
            let id = self.made.fetch_add(1, Ordering::SeqCst) + 1;
            Ok((Fake { lost: self.lost.clone(), id }, AdapterInfo { name: "fake".into(), budget: 64 << 20, ..Default::default() }))
        }
        fn is_lost(d: &Fake) -> bool {
            d.lost.load(Ordering::SeqCst) >= d.id
        }
    }

    fn backend(fail: bool) -> (FakeBackend, Arc<AtomicU32>, Arc<AtomicU32>) {
        let (made, lost) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        (FakeBackend { fail, made: made.clone(), lost: lost.clone() }, made, lost)
    }

    /// Polls until the state leaves `Creating` (the worker thread answered).
    fn settle<B: Backend + Clone>(d: &mut Devices<B>, now: Instant) {
        for _ in 0..200 {
            d.poll(now);
            if d.state != Device::Creating {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the worker never answered");
    }

    #[test]
    fn a_device_is_made_on_a_worker_only_when_wanted_and_released_when_idle() {
        let (b, made, _) = backend(false);
        let mut d = Devices::new(b);
        let t0 = Instant::now();
        d.poll(t0);
        assert_eq!((d.state, made.load(Ordering::SeqCst)), (Device::None, 0), "nothing until a layer wants it");
        d.want(true, t0);
        assert_eq!(d.state, Device::Creating, "the window does not wait for it");
        settle(&mut d, t0);
        assert_eq!(d.state, Device::Ready);
        assert!(d.device().is_some() && d.info.as_ref().unwrap().name == "fake");
        // Idle: kept 10 s, then released.
        d.want(false, t0);
        d.poll(t0 + Duration::from_secs(9));
        assert_eq!(d.state, Device::Ready);
        d.poll(t0 + Duration::from_secs(10));
        assert_eq!(d.state, Device::None);
        assert!(d.device().is_none());
        // Wanted again: a new one.
        d.want(true, t0 + Duration::from_secs(11));
        settle(&mut d, t0 + Duration::from_secs(11));
        assert_eq!((d.state, made.load(Ordering::SeqCst)), (Device::Ready, 2));
    }

    #[test]
    fn a_refused_device_leaves_the_cpu_for_good() {
        let (b, _, _) = backend(true);
        let mut d = Devices::new(b);
        let t0 = Instant::now();
        d.want(true, t0);
        settle(&mut d, t0);
        assert_eq!((d.state, d.refusal.clone()), (Device::Unavailable, Some(Refusal::SoftwareAdapter)));
        d.want(true, t0 + Duration::from_secs(60));
        d.poll(t0 + Duration::from_secs(60));
        assert_eq!(d.state, Device::Unavailable, "not retried");
    }

    #[test]
    fn a_lost_device_falls_back_at_once_retries_once_and_gives_up_after_a_second_loss() {
        let (b, made, lost) = backend(false);
        let mut d = Devices::new(b);
        let t0 = Instant::now();
        d.want(true, t0);
        settle(&mut d, t0);
        assert_eq!(d.state, Device::Ready);
        // The driver resets: in the next poll the layers go back to the CPU.
        lost.store(1, Ordering::SeqCst);
        assert!(d.poll(t0 + Duration::from_millis(100)));
        assert_eq!(d.state, Device::None);
        // Not retried before 2 s, then once.
        d.want(true, t0 + Duration::from_secs(1));
        d.poll(t0 + Duration::from_secs(1));
        assert_eq!(d.state, Device::None);
        d.want(true, t0 + Duration::from_millis(2200));
        settle(&mut d, t0 + Duration::from_millis(2200));
        assert_eq!((d.state, made.load(Ordering::SeqCst)), (Device::Ready, 2));
        // A second loss: the GPU is off for this process.
        lost.store(2, Ordering::SeqCst);
        d.poll(t0 + Duration::from_secs(5));
        assert_eq!((d.state, d.refusal.clone()), (Device::Unavailable, Some(Refusal::LostTwice)));
    }

    #[test]
    fn the_budget_and_turning_it_off() {
        let (b, _, _) = backend(false);
        let mut d = Devices::new(b);
        let t0 = Instant::now();
        d.want(true, t0);
        settle(&mut d, t0);
        // 64 MB budget: half of it for one layer's two buffers.
        assert!(d.fits(1920, 1080));
        assert!(!d.fits(3840, 2160));
        d.turn_off();
        assert_eq!((d.state, d.refusal.clone()), (Device::Unavailable, Some(Refusal::TurnedOff)));
    }
}
