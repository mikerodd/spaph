//! Virtual MIDI buses (`midi1`..`midiN`): their bindings to real input ports, and the
//! routes that feed plugin MIDI queues from a bus. The router is the only owner of
//! route records and of the worker threads that pump events.

mod filter;
#[cfg(test)]
mod tests;

pub use filter::{
    midi_channel_of, midi_event_passes, midi_matches, note_name, parse_midi_channel, parse_note,
    parse_note_range, transpose_midi_event,
};

use spaph_types::{MidiConnection, MidiEvent, MidiEventFilter};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

/// How long opening a real input port may take before the route is refused. On
/// Windows the MIDI backend can hang, so opening never blocks the caller unbounded.
pub const OPEN_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

/// What a feed produced while waiting for its next message.
pub enum Received {
    Event(MidiEvent),
    Timeout,
    Closed,
}

/// One open input port. Used only on the thread that opened it.
pub trait MidiFeed {
    fn recv(&self, timeout: Duration) -> Received;
}

/// Opens real input ports by name. Called on a worker thread, never on the caller's.
pub trait MidiInputSource: Send + Sync {
    fn open(&self, device: &str) -> Result<Box<dyn MidiFeed>, String>;
}

/// The system MIDI backend, through `spaph-midi`.
pub struct SystemMidiSource;

struct SystemFeed(spaph_midi::MidiListener);

impl MidiFeed for SystemFeed {
    fn recv(&self, timeout: Duration) -> Received {
        match self.0.rx.recv_timeout(timeout) {
            Ok(ev) => Received::Event(ev),
            Err(mpsc::RecvTimeoutError::Timeout) => Received::Timeout,
            Err(mpsc::RecvTimeoutError::Disconnected) => Received::Closed,
        }
    }
}

impl MidiInputSource for SystemMidiSource {
    fn open(&self, device: &str) -> Result<Box<dyn MidiFeed>, String> {
        spaph_midi::open_input_by_name(device)
            .map(|l| Box::new(SystemFeed(l)) as Box<dyn MidiFeed>)
            .map_err(|e| e.to_string())
    }
}

/// A requested route: bus `bus` feeds `queue` (the plugin's MIDI queue) through the filters.
#[derive(Clone)]
pub struct RouteSpec {
    pub bus: String,
    pub plugin_id: u32,
    pub queue: Arc<Mutex<Vec<MidiEvent>>>,
    pub channel: Option<u8>,
    pub note_range: Option<(u8, u8)>,
    pub event_filter: MidiEventFilter,
    pub transpose: Option<i8>,
}

/// Which routes `disconnect` stops. Unset fields match everything.
#[derive(Debug, Clone, Default)]
pub struct RouteFilter {
    pub bus: Option<String>,
    pub plugin_id: Option<u32>,
    pub channel: Option<u8>,
    /// When true, `channel` is compared exactly, including `None` (the all-channels route).
    pub channel_exact: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connected {
    /// A new route; `device` is the real port the bus is bound to.
    Added { device: String },
    /// An identical route already existed; only its transpose was updated.
    Updated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    /// The bus is not configured, or not bound to a device.
    Bus(String),
    /// The route conflicts with an existing route of the same plugin and bus.
    Conflict(String),
    /// The bound device could not be opened. No route was created.
    Open(String),
}

pub struct MidiRouter {
    source: Arc<dyn MidiInputSource>,
    state: Mutex<State>,
    global_transpose: Arc<AtomicI8>,
}

struct State {
    bus_count: usize,
    /// bus name -> real port name it is currently bound to
    bindings: HashMap<String, String>,
    routes: Vec<Route>,
}

struct Route {
    spec: RouteSpec,
    transpose_override: Arc<AtomicI8>,
    has_override: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Route {
    fn close(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }

    fn same_route(&self, spec: &RouteSpec) -> bool {
        self.spec.plugin_id == spec.plugin_id
            && self.spec.bus == spec.bus
            && self.spec.channel == spec.channel
            && self.spec.note_range == spec.note_range
            && self.spec.event_filter == spec.event_filter
    }

    fn conflicts_with(&self, spec: &RouteSpec) -> bool {
        self.spec.plugin_id == spec.plugin_id
            && self.spec.bus == spec.bus
            && (self.spec.channel.is_none()
                || spec.channel.is_none()
                || self.spec.channel == spec.channel)
    }

    fn matches(&self, filter: &RouteFilter) -> bool {
        filter.bus.as_ref().is_none_or(|b| self.spec.bus == *b)
            && filter.plugin_id.is_none_or(|id| self.spec.plugin_id == id)
            && if filter.channel_exact {
                self.spec.channel == filter.channel
            } else {
                filter
                    .channel
                    .is_none_or(|ch| self.spec.channel == Some(ch))
            }
    }
}

/// Everything a route's worker thread needs. Moved onto the thread.
struct Worker {
    source: Arc<dyn MidiInputSource>,
    device: String,
    spec: RouteSpec,
    stop: Arc<AtomicBool>,
    transpose_override: Arc<AtomicI8>,
    has_override: Arc<AtomicBool>,
    global_transpose: Arc<AtomicI8>,
}

impl Worker {
    fn run(self, ready: mpsc::SyncSender<Result<(), String>>) {
        let feed = match self.source.open(&self.device) {
            Ok(feed) => feed,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        // The caller may have timed out and gone away; then this route must not run.
        if ready.send(Ok(())).is_err() {
            return;
        }
        while !self.stop.load(Ordering::Relaxed) {
            match feed.recv(POLL_INTERVAL) {
                Received::Event(ev) => self.deliver(ev),
                Received::Timeout => {}
                Received::Closed => break,
            }
        }
    }

    fn deliver(&self, ev: MidiEvent) {
        spaph_types::midi_stats::on_received();
        let spec = &self.spec;
        if !(midi_matches(&ev.data, spec.channel)
            && midi_event_passes(&ev.data, spec.note_range, spec.event_filter))
        {
            spaph_types::midi_stats::on_filtered();
            return;
        }
        spaph_types::midi_stats::on_queued();
        let offset = if self.has_override.load(Ordering::Relaxed) {
            self.transpose_override.load(Ordering::Relaxed)
        } else {
            self.global_transpose.load(Ordering::Relaxed)
        };
        let mut ev = ev;
        if offset != 0 {
            ev.data = transpose_midi_event(&ev.data, offset);
        }
        spec.queue.lock().unwrap().push(ev);
    }
}

/// Check that `name` is one of the configured buses `midi1`..=`midi{count}`.
/// Strictly lowercase, no leading zeros: `midi0`, `midi01`, `MIDI1` are not buses.
pub fn is_virtual_midi_device(name: &str, count: usize) -> bool {
    let Some(digits) = name.strip_prefix("midi") else {
        return false;
    };
    let Ok(n) = digits.parse::<usize>() else {
        return false;
    };
    (1..=count).contains(&n) && name == format!("midi{n}")
}

fn check_bus(count: usize, name: &str) -> Result<(), String> {
    if is_virtual_midi_device(name, count) {
        return Ok(());
    }
    Err(if count == 0 {
        format!("unknown virtual midi device '{name}' (no virtual midi devices configured)")
    } else if count == 1 {
        format!("unknown virtual midi device '{name}' (only 'midi1' is configured)")
    } else {
        format!("unknown virtual midi device '{name}' ('midi1'..='midi{count}' are configured)")
    })
}

impl Drop for MidiRouter {
    fn drop(&mut self) {
        self.disconnect_all();
    }
}

impl MidiRouter {
    pub fn new(source: Arc<dyn MidiInputSource>, bus_count: usize) -> Self {
        Self {
            source,
            state: Mutex::new(State {
                bus_count,
                bindings: HashMap::new(),
                routes: Vec::new(),
            }),
            global_transpose: Arc::new(AtomicI8::new(0)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn bus_count(&self) -> usize {
        self.lock().bus_count
    }

    pub fn set_bus_count(&self, count: usize) {
        self.lock().bus_count = count;
    }

    /// Error unless `name` is a configured bus.
    pub fn check_bus(&self, name: &str) -> Result<(), String> {
        check_bus(self.bus_count(), name)
    }

    /// The real port `bus` is bound to, or why it cannot be used right now.
    pub fn bound_device(&self, bus: &str) -> Result<String, String> {
        let st = self.lock();
        bound_device(&st, bus)
    }

    /// The real port `bus` is bound to, if any.
    pub fn binding(&self, bus: &str) -> Option<String> {
        self.lock().bindings.get(bus).cloned()
    }

    /// Bind `bus` to the real port `device`. Routes already on `bus` move to the new
    /// port. The port is opened first: if it cannot be opened, the existing binding and
    /// routes are left unchanged.
    pub fn bind(&self, bus: &str, device: &str) -> Result<(), String> {
        let mut st = self.lock();
        check_bus(st.bus_count, bus)?;
        let moved: Vec<RouteSpec> = st
            .routes
            .iter()
            .filter(|r| r.spec.bus == bus)
            .map(|r| r.spec.clone())
            .collect();
        if let Some(first) = moved.first() {
            let probe = RouteSpec {
                queue: Arc::new(Mutex::new(Vec::new())),
                ..first.clone()
            };
            self.spawn(probe, device.to_string())?.close();
        }
        let (stopped, kept): (Vec<Route>, Vec<Route>) = std::mem::take(&mut st.routes)
            .into_iter()
            .partition(|r| r.spec.bus == bus);
        st.routes = kept;
        for r in stopped {
            r.close();
        }
        st.bindings.insert(bus.to_string(), device.to_string());
        for spec in moved {
            let route = self.spawn(spec, device.to_string())?;
            st.routes.push(route);
        }
        Ok(())
    }

    /// Unbind `bus`: stop its routes and drop the binding. Returns whether it was bound.
    pub fn unbind(&self, bus: &str) -> bool {
        let mut st = self.lock();
        let was_bound = st.bindings.remove(bus).is_some();
        let routes = std::mem::take(&mut st.routes);
        for r in routes {
            if r.spec.bus == bus {
                r.close();
            } else {
                st.routes.push(r);
            }
        }
        was_bound
    }

    /// Add a route from a bound bus to a plugin. The port is opened before the route is
    /// recorded, so a failed open leaves no route behind.
    pub fn connect(&self, spec: RouteSpec) -> Result<Connected, ConnectError> {
        let mut st = self.lock();
        let device = bound_device(&st, &spec.bus).map_err(ConnectError::Bus)?;
        if let Some(route) = st.routes.iter().find(|r| r.same_route(&spec)) {
            route
                .has_override
                .store(spec.transpose.is_some(), Ordering::Relaxed);
            route
                .transpose_override
                .store(spec.transpose.unwrap_or(0), Ordering::Relaxed);
            return Ok(Connected::Updated);
        }
        if st.routes.iter().any(|r| r.conflicts_with(&spec)) {
            return Err(ConnectError::Conflict(format!(
                "plugin {} is already connected to '{}' in a conflicting way (all-channels or same channel)",
                spec.plugin_id, spec.bus
            )));
        }
        let route = self
            .spawn(spec, device.clone())
            .map_err(ConnectError::Open)?;
        st.routes.push(route);
        Ok(Connected::Added { device })
    }

    /// Stop every route matching `filter`. Errors when nothing matched.
    pub fn disconnect(&self, filter: &RouteFilter) -> Result<(), String> {
        let mut st = self.lock();
        let (stopped, kept): (Vec<Route>, Vec<Route>) = std::mem::take(&mut st.routes)
            .into_iter()
            .partition(|r| r.matches(filter));
        st.routes = kept;
        if stopped.is_empty() {
            return Err("no matching MIDI connection".to_string());
        }
        for r in stopped {
            r.close();
        }
        Ok(())
    }

    /// Stop every route. Bindings are rig state and are kept.
    pub fn disconnect_all(&self) {
        let routes = std::mem::take(&mut self.lock().routes);
        for r in routes {
            r.close();
        }
    }

    /// The routes feeding `plugin_id`, in the order they were added.
    pub fn routes_for(&self, plugin_id: u32) -> Vec<MidiConnection> {
        self.lock()
            .routes
            .iter()
            .filter(|r| r.spec.plugin_id == plugin_id)
            .map(|r| MidiConnection {
                port: r.spec.bus.clone(),
                channel: r.spec.channel,
                note_range: r.spec.note_range,
                event_filter: r.spec.event_filter,
                transpose: r
                    .has_override
                    .load(Ordering::Relaxed)
                    .then(|| r.transpose_override.load(Ordering::Relaxed)),
            })
            .collect()
    }

    /// Transpose applied to routes without their own transpose.
    pub fn global_transpose(&self) -> i8 {
        self.global_transpose.load(Ordering::Relaxed)
    }

    pub fn set_global_transpose(&self, offset: i8) {
        self.global_transpose.store(offset, Ordering::Relaxed);
    }

    /// Start a worker for `spec` on `device` and wait, up to `OPEN_TIMEOUT`, for the
    /// port to open. On error no worker is left running.
    fn spawn(&self, spec: RouteSpec, device: String) -> Result<Route, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let transpose_override = Arc::new(AtomicI8::new(spec.transpose.unwrap_or(0)));
        let has_override = Arc::new(AtomicBool::new(spec.transpose.is_some()));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let worker = Worker {
            source: self.source.clone(),
            device: device.clone(),
            spec: spec.clone(),
            stop: stop.clone(),
            transpose_override: transpose_override.clone(),
            has_override: has_override.clone(),
            global_transpose: self.global_transpose.clone(),
        };
        let handle = std::thread::spawn(move || worker.run(ready_tx));
        match ready_rx.recv_timeout(OPEN_TIMEOUT) {
            Ok(Ok(())) => Ok(Route {
                spec,
                transpose_override,
                has_override,
                stop,
                handle: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err(format!("timed out opening midi input '{}'", device))
            }
        }
    }
}

fn bound_device(st: &State, bus: &str) -> Result<String, String> {
    check_bus(st.bus_count, bus)?;
    st.bindings.get(bus).cloned().ok_or_else(|| {
        format!("virtual midi device '{bus}' is not connected to a device (use: midi device {bus} <device>)")
    })
}
