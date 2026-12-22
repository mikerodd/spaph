use super::*;
use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;

/// The `midi_stats` counters are process-wide, so the router tests run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

/// Fake backend: named ports that open (or fail to open), and a count of live feeds.
struct FakeSource {
    ports: Mutex<HashMap<String, bool>>,
    senders: Mutex<Vec<(String, Sender<MidiEvent>)>>,
    live: Arc<AtomicUsize>,
    opens: AtomicUsize,
}

impl FakeSource {
    fn set_openable(&self, device: &str, openable: bool) {
        self.ports
            .lock()
            .unwrap()
            .insert(device.to_string(), openable);
    }

    /// Deliver one message to every feed currently open on `device`.
    fn send(&self, device: &str, data: &[u8]) {
        for (name, tx) in self.senders.lock().unwrap().iter() {
            if name == device {
                let _ = tx.send(MidiEvent {
                    timestamp: 0,
                    data: data.to_vec(),
                });
            }
        }
    }

    fn live(&self) -> usize {
        self.live.load(Ordering::SeqCst)
    }

    fn opens(&self) -> usize {
        self.opens.load(Ordering::SeqCst)
    }
}

impl MidiInputSource for FakeSource {
    fn open(&self, device: &str) -> Result<Box<dyn MidiFeed>, String> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        let openable = self
            .ports
            .lock()
            .unwrap()
            .get(device)
            .copied()
            .unwrap_or(false);
        if !openable {
            return Err(format!("audio error: midi input port not found: {device}"));
        }
        let (tx, rx) = channel();
        self.senders.lock().unwrap().push((device.to_string(), tx));
        self.live.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(FakeFeed {
            rx,
            live: self.live.clone(),
        }))
    }
}

struct FakeFeed {
    rx: Receiver<MidiEvent>,
    live: Arc<AtomicUsize>,
}

impl MidiFeed for FakeFeed {
    fn recv(&self, timeout: Duration) -> Received {
        match self.rx.recv_timeout(timeout) {
            Ok(ev) => Received::Event(ev),
            Err(mpsc::RecvTimeoutError::Timeout) => Received::Timeout,
            Err(mpsc::RecvTimeoutError::Disconnected) => Received::Closed,
        }
    }
}

impl Drop for FakeFeed {
    fn drop(&mut self) {
        self.live.fetch_sub(1, Ordering::SeqCst);
    }
}

fn setup(ports: &[&str], buses: usize) -> (Arc<FakeSource>, MidiRouter) {
    let src = Arc::new(FakeSource {
        ports: Mutex::new(ports.iter().map(|p| (p.to_string(), true)).collect()),
        senders: Mutex::new(Vec::new()),
        live: Arc::new(AtomicUsize::new(0)),
        opens: AtomicUsize::new(0),
    });
    let router = MidiRouter::new(src.clone(), buses);
    (src, router)
}

type Queue = Arc<Mutex<Vec<MidiEvent>>>;

fn queue() -> Queue {
    Arc::new(Mutex::new(Vec::new()))
}

fn spec(bus: &str, plugin_id: u32, queue: &Queue) -> RouteSpec {
    RouteSpec {
        bus: bus.to_string(),
        plugin_id,
        queue: queue.clone(),
        channel: None,
        note_range: None,
        event_filter: MidiEventFilter::All,
        transpose: None,
    }
}

fn data_of(queue: &Queue) -> Vec<Vec<u8>> {
    queue
        .lock()
        .unwrap()
        .iter()
        .map(|e| e.data.clone())
        .collect()
}

/// Wait until `queue` holds at least `n` events, then return them.
fn wait_for(queue: &Queue, n: usize) -> Vec<Vec<u8>> {
    let start = Instant::now();
    while queue.lock().unwrap().len() < n {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "timed out waiting for {n} event(s)"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    data_of(queue)
}

fn disconnect_plugin(router: &MidiRouter, plugin_id: u32) -> Result<(), String> {
    router.disconnect(&RouteFilter {
        plugin_id: Some(plugin_id),
        ..Default::default()
    })
}

#[test]
fn failed_open_leaves_no_route_behind() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 3);
    router.bind("midi1", "devA").unwrap();
    src.set_openable("devA", false);
    let q = queue();

    let err = router.connect(spec("midi1", 1, &q)).unwrap_err();
    assert!(
        matches!(&err, ConnectError::Open(m) if m.contains("devA")),
        "{err:?}"
    );
    assert!(router.routes_for(1).is_empty());
    assert_eq!(src.live(), 0);

    // A retry is a fresh attempt, not an "updated" connection, and still leaves nothing.
    let err = router.connect(spec("midi1", 1, &q)).unwrap_err();
    assert!(matches!(err, ConnectError::Open(_)), "{err:?}");
    assert_eq!(src.opens(), 2);
    assert!(disconnect_plugin(&router, 1).is_err());
}

#[test]
fn connect_requires_a_configured_and_bound_bus() {
    let _serial = SERIAL.lock().unwrap();
    let (_src, router) = setup(&["devA"], 2);
    let q = queue();
    assert_eq!(
        router.connect(spec("midi1", 1, &q)).unwrap_err(),
        ConnectError::Bus(
            "virtual midi device 'midi1' is not connected to a device (use: midi device midi1 <device>)"
                .to_string()
        )
    );
    assert_eq!(
        router.connect(spec("midi9", 1, &q)).unwrap_err(),
        ConnectError::Bus(
            "unknown virtual midi device 'midi9' ('midi1'..='midi2' are configured)".to_string()
        )
    );
}

#[test]
fn duplicate_connect_updates_transpose_in_place() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();

    assert_eq!(
        router.connect(spec("midi1", 1, &q)).unwrap(),
        Connected::Added {
            device: "devA".into()
        }
    );
    let mut again = spec("midi1", 1, &q);
    again.transpose = Some(5);
    assert_eq!(router.connect(again).unwrap(), Connected::Updated);

    assert_eq!(src.opens(), 1);
    assert_eq!(router.routes_for(1).len(), 1);
    assert_eq!(router.routes_for(1)[0].transpose, Some(5));
    src.send("devA", &[0x90, 60, 100]);
    assert_eq!(wait_for(&q, 1), vec![vec![0x90, 65, 100]]);
}

#[test]
fn channel_and_event_type_filters_apply_before_queueing() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();
    let mut s = spec("midi1", 1, &q);
    s.channel = Some(1);
    s.event_filter = MidiEventFilter::NotesOnly;
    router.connect(s).unwrap();

    src.send("devA", &[0x91, 60, 100]); // wrong channel
    src.send("devA", &[0xB0, 7, 100]); // CC, filtered by NOCC
    src.send("devA", &[0x90, 60, 100]); // passes
    assert_eq!(wait_for(&q, 1), vec![vec![0x90, 60, 100]]);
}

#[test]
fn conflicting_routes_on_one_bus_are_rejected() {
    let _serial = SERIAL.lock().unwrap();
    let (_src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();

    router.connect(spec("midi1", 1, &q)).unwrap();
    assert!(matches!(
        router.connect(spec("midi1", 1, &q)),
        Ok(Connected::Updated)
    ));
    let mut specific = spec("midi1", 1, &q);
    specific.channel = Some(2);
    assert!(matches!(
        router.connect(specific),
        Err(ConnectError::Conflict(_))
    ));

    let mut other_plugin = spec("midi1", 2, &q);
    other_plugin.channel = Some(2);
    assert!(router.connect(other_plugin).is_ok());
}

#[test]
fn specific_channels_coexist_and_all_channels_conflicts() {
    let _serial = SERIAL.lock().unwrap();
    let (_src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();

    let mut ch1 = spec("midi1", 1, &q);
    ch1.channel = Some(1);
    let mut ch2 = spec("midi1", 1, &q);
    ch2.channel = Some(2);
    assert!(router.connect(ch1).is_ok());
    assert!(router.connect(ch2).is_ok());
    assert_eq!(router.routes_for(1).len(), 2);

    assert!(matches!(
        router.connect(spec("midi1", 1, &q)),
        Err(ConnectError::Conflict(_))
    ));
}

#[test]
fn exact_channel_filter_only_stops_that_route() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();
    let mut ch1 = spec("midi1", 1, &q);
    ch1.channel = Some(1);
    let mut ch2 = spec("midi1", 1, &q);
    ch2.channel = Some(2);
    router.connect(ch1).unwrap();
    router.connect(ch2).unwrap();
    assert_eq!(src.live(), 2);

    router
        .disconnect(&RouteFilter {
            bus: Some("midi1".into()),
            plugin_id: Some(1),
            channel: Some(1),
            channel_exact: true,
        })
        .unwrap();

    assert_eq!(src.live(), 1);
    let left = router.routes_for(1);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].channel, Some(2));

    // The all-channels route is only matched by an exact `None`.
    let q2 = queue();
    router.connect(spec("midi1", 2, &q2)).unwrap();
    assert!(
        router
            .disconnect(&RouteFilter {
                bus: Some("midi1".into()),
                plugin_id: Some(2),
                channel: Some(1),
                channel_exact: true,
            })
            .is_err()
    );
    router
        .disconnect(&RouteFilter {
            bus: Some("midi1".into()),
            plugin_id: Some(2),
            channel: None,
            channel_exact: true,
        })
        .unwrap();
    assert!(router.routes_for(2).is_empty());
}

#[test]
fn rebind_moves_routes_to_new_device_keeping_their_settings() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA", "devB"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();
    let mut s = spec("midi1", 1, &q);
    s.channel = Some(3);
    s.note_range = Some((55, 67));
    s.event_filter = MidiEventFilter::NotesOnly;
    s.transpose = Some(2);
    router.connect(s).unwrap();

    router.bind("midi1", "devB").unwrap();

    assert_eq!(router.binding("midi1").as_deref(), Some("devB"));
    let routes = router.routes_for(1);
    assert_eq!(routes.len(), 1);
    assert_eq!(routes[0].port, "midi1");
    assert_eq!(routes[0].channel, Some(3));
    assert_eq!(routes[0].note_range, Some((55, 67)));
    assert_eq!(routes[0].event_filter, MidiEventFilter::NotesOnly);
    assert_eq!(routes[0].transpose, Some(2));
    assert_eq!(src.live(), 1, "the old port must be closed");

    src.send("devA", &[0x92, 60, 100]);
    src.send("devB", &[0x92, 60, 100]);
    assert_eq!(wait_for(&q, 1), vec![vec![0x92, 62, 100]]);
}

#[test]
fn rebind_to_unopenable_device_keeps_binding_and_routes() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA", "devB"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();
    router.connect(spec("midi1", 1, &q)).unwrap();
    src.set_openable("devB", false);

    let err = router.bind("midi1", "devB").unwrap_err();
    assert!(err.contains("devB"), "{err}");
    assert_eq!(router.binding("midi1").as_deref(), Some("devA"));
    assert_eq!(router.routes_for(1).len(), 1);
    assert_eq!(src.live(), 1);

    src.send("devA", &[0x90, 60, 100]);
    assert_eq!(wait_for(&q, 1), vec![vec![0x90, 60, 100]]);
}

#[test]
fn unbind_stops_routes_and_drops_the_binding() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();
    router.connect(spec("midi1", 1, &q)).unwrap();
    assert_eq!(src.live(), 1);

    assert!(router.unbind("midi1"));
    assert_eq!(router.binding("midi1"), None);
    assert!(router.routes_for(1).is_empty());
    assert_eq!(src.live(), 0);
    assert!(!router.unbind("midi1"));
    assert!(router.connect(spec("midi1", 1, &q)).is_err());
}

#[test]
fn disconnecting_one_plugin_leaves_the_others_running() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q1 = queue();
    let q2 = queue();
    router.connect(spec("midi1", 1, &q1)).unwrap();
    router.connect(spec("midi1", 2, &q2)).unwrap();
    assert_eq!(src.live(), 2);

    disconnect_plugin(&router, 1).unwrap();

    assert_eq!(src.live(), 1);
    assert!(router.routes_for(1).is_empty());
    assert_eq!(router.routes_for(2).len(), 1);
    src.send("devA", &[0x90, 60, 100]);
    assert_eq!(wait_for(&q2, 1), vec![vec![0x90, 60, 100]]);
    assert!(q1.lock().unwrap().is_empty());
}

#[test]
fn pool_move_drops_routes_but_keeps_device_bindings() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();
    router.connect(spec("midi1", 1, &q)).unwrap();
    assert_eq!(src.live(), 1);

    // `plugin unload all` in scene mode moves armed plugins to the pool: it removes each
    // plugin's routes but treats the virtual-device binding as rig state.
    disconnect_plugin(&router, 1).unwrap();

    assert_eq!(src.live(), 0);
    assert!(router.routes_for(1).is_empty());
    assert_eq!(router.binding("midi1").as_deref(), Some("devA"));

    // The retained binding remains usable without rebinding.
    let q2 = queue();
    router.connect(spec("midi1", 2, &q2)).unwrap();
    src.send("devA", &[0x90, 60, 100]);
    assert_eq!(wait_for(&q2, 1), vec![vec![0x90, 60, 100]]);
}

#[test]
fn disconnect_without_a_match_reports_no_connection() {
    let _serial = SERIAL.lock().unwrap();
    let (_src, router) = setup(&["devA"], 2);
    let err = router
        .disconnect(&RouteFilter {
            bus: Some("midi2".into()),
            ..Default::default()
        })
        .unwrap_err();
    assert_eq!(err, "no matching MIDI connection");
}

#[test]
fn route_transpose_overrides_the_global_transpose() {
    let _serial = SERIAL.lock().unwrap();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    router.set_global_transpose(12);
    let inherit = queue();
    let own = queue();
    let zero = queue();
    router.connect(spec("midi1", 1, &inherit)).unwrap();
    let mut own_spec = spec("midi1", 2, &own);
    own_spec.transpose = Some(-12);
    router.connect(own_spec).unwrap();
    let mut zero_spec = spec("midi1", 3, &zero);
    zero_spec.transpose = Some(0);
    router.connect(zero_spec).unwrap();

    src.send("devA", &[0x90, 60, 100]);

    assert_eq!(wait_for(&inherit, 1), vec![vec![0x90, 72, 100]]);
    assert_eq!(wait_for(&own, 1), vec![vec![0x90, 48, 100]]);
    assert_eq!(wait_for(&zero, 1), vec![vec![0x90, 60, 100]]);
    assert_eq!(router.global_transpose(), 12);
}

#[test]
fn stats_count_received_filtered_and_queued() {
    let _serial = SERIAL.lock().unwrap();
    spaph_types::midi_stats::reset();
    let (src, router) = setup(&["devA"], 1);
    router.bind("midi1", "devA").unwrap();
    let q = queue();
    let mut s = spec("midi1", 1, &q);
    s.channel = Some(1);
    router.connect(s).unwrap();

    src.send("devA", &[0x91, 60, 100]); // filtered by channel
    src.send("devA", &[0x90, 60, 100]);
    src.send("devA", &[0xB0, 7, 100]);
    wait_for(&q, 2);

    let start = Instant::now();
    while spaph_types::midi_stats::snapshot().received < 3 {
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "stats not updated"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    let snap = spaph_types::midi_stats::snapshot();
    assert_eq!(snap.received, 3);
    assert_eq!(snap.filtered, 1);
    assert_eq!(snap.queued, 2);
}
