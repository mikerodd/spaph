//! LV2 host support for spaph (audio + MIDI + params + UI + state).

use lilv::World;
use spaph_plugin::{PluginFactory, PluginFormat, PluginInfo, PluginInstance, ParamInfo};
use spaph_types::{MidiEvent, Result, SpaphError};
use std::ffi::CString;
use std::os::raw::c_char;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

#[cfg(all(target_os = "linux", feature = "ui"))]
mod ui;
#[cfg(all(target_os = "linux", feature = "ui"))]
pub(crate) use ui::{Lv2EditorSession, ExternalUiSession};

// URID unmap support
extern "C" fn urid_unmap_fn(handle: *mut std::ffi::c_void, urid: u32) -> *const c_char {
    let _ = handle;
    let guard = URID_MAP.lock().unwrap();
    if let Some(map) = guard.as_ref() {
        for (uri, &id) in map.iter() {
            if id == urid {
                let s = CString::new(uri.as_str()).unwrap();
                return Box::into_raw(s.into_bytes_with_nul().into_boxed_slice()) as *const c_char;
            }
        }
    }
    std::ptr::null()
}

#[derive(Default)]
pub(crate) struct ParamBridge {
    pub pending: Vec<(u32, f32)>,
    pub suil_instance: *mut std::ffi::c_void,
}
unsafe impl Send for ParamBridge {}

#[cfg(all(target_os = "linux", feature = "ui"))]
#[derive(Clone)]
pub(crate) struct UiInfo {
    pub plugin_uri: String,
    pub ui_uri: String,
    pub ui_type_uri: String,
    pub bundle_path: String,
    pub binary_path: String,
    pub external: bool,
}

// URID map support
static URID_COUNTER: AtomicU32 = AtomicU32::new(1);
static URID_MAP: Mutex<Option<std::collections::HashMap<String, u32>>> = Mutex::new(None);

extern "C" fn urid_map(handle: *mut std::ffi::c_void, uri: *const c_char) -> u32 {
    let _ = handle;
    let uri = unsafe { std::ffi::CStr::from_ptr(uri).to_string_lossy().to_string() };
    let mut guard = URID_MAP.lock().unwrap();
    let map = guard.get_or_insert_with(std::collections::HashMap::new);
    if let Some(&id) = map.get(&uri) {
        id
    } else {
        let id = URID_COUNTER.fetch_add(1, Ordering::SeqCst);
        map.insert(uri, id);
        id
    }
}

unsafe impl Send for Lv2Instance {}

pub struct Lv2Instance {
    info: PluginInfo,
    _urid_map: lv2_raw::LV2UridMap,
    _feature: lv2_raw::LV2Feature,
    _bounded_feature: lv2_raw::LV2Feature,
    _options_feature: lv2_raw::LV2Feature,
    _instance_access_feature: lv2_raw::LV2Feature,
    active: Option<lilv::instance::ActiveInstance>,
    _world: World,
    _plugin: lilv::plugin::Plugin,
    #[cfg(all(target_os = "linux", feature = "ui"))]
    ui_info: Option<UiInfo>,
    param_bridge: std::sync::Arc<std::sync::Mutex<ParamBridge>>,
    sample_rate: f64,
    _block_size: usize,
    audio_inputs: Vec<usize>,
    audio_outputs: Vec<usize>,
    control_ports: Vec<usize>,
    midi_ports: Vec<usize>,
    port_buffers: Vec<Vec<f32>>,
    midi_buffers: Vec<Vec<u64>>,
    midi_urid: u32,
    _sequence_urid: u32,
    _frame_time_urid: u32,
    pending_midi: Vec<Vec<u8>>,
    _control_param_index: Vec<Option<usize>>,
}

pub struct Lv2Factory;

impl PluginFactory for Lv2Factory {
    fn format(&self) -> PluginFormat {
        PluginFormat::Lv2
    }

    fn can_load(&self, path: &Path) -> bool {
        if path.is_dir() {
            path.join("manifest.ttl").is_file()
        } else {
            path.file_name().and_then(|n| n.to_str()) == Some("manifest.ttl")
        }
    }

    fn load(&self, path: &Path) -> Result<Box<dyn PluginInstance>> {
        Lv2Instance::new(path).map(|i| Box::new(i) as Box<dyn PluginInstance>)
    }
}

impl Lv2Instance {
    fn new(path: &Path) -> Result<Self> {
        let world = World::new();

        let abs = path
            .canonicalize()
            .map_err(|e| SpaphError::Plugin(format!("cannot resolve path: {}", e)))?;
        let bundle_uri_str = format!("file://{}/", abs.display().to_string().replace(' ', "%20"));

        let bundle_node = world.new_uri(&bundle_uri_str);
        world.load_bundle(&bundle_node);
        world.load_all();

        let mut plugin = None;
        for p in world.plugins() {
            if p.bundle_uri().as_uri().map(|u| u == bundle_uri_str).unwrap_or(false) {
                plugin = Some(p);
                break;
            }
        }
        let plugin = plugin.or_else(|| world.plugins().into_iter().next())
            .ok_or_else(|| SpaphError::Plugin("no LV2 plugin found".into()))?;

        let name = plugin.name().as_str().unwrap_or("LV2 Plugin").to_string();

        #[cfg(all(target_os = "linux", feature = "ui"))]
        let ui_info = {
            struct X11Support;
            impl lilv::ui::UISupport for X11Support {
                fn supported(_container: &str, _ui: &str) -> lilv::ui::UISupportQuality {
                    lilv::ui::UISupportQuality(1)
                }
            }
            let x11_class = world.new_uri("http://lv2plug.in/ns/extensions/ui#X11UI");
            let ext_class = world.new_uri("http://kxstudio.sf.net/ns/lv2ext/external-ui#Widget");
            let container = world.new_uri("http://lv2plug.in/ns/extensions/ui#X11UI");
            let mut found = None;
            if let Some(uis) = plugin.uis() {
                for ui in uis.iter() {
                    if ui.is_a(&x11_class) {
                        let mut ui_type_opt = None;
                        let q = ui.is_supported::<X11Support>(&container, Some(&mut ui_type_opt));
                        if q.0 > 0 {
                            let ui_type_uri = ui_type_opt.as_ref().and_then(|n| n.as_uri()).map(|s| s.to_string()).unwrap_or_else(|| "http://lv2plug.in/ns/extensions/ui#X11UI".to_string());
                            let bundle_path = ui.bundle_uri().and_then(|n| n.path()).map(|(_, p)| p).unwrap_or_default();
                            let binary_path = ui.binary_uri().and_then(|n| n.path()).map(|(_, p)| p).unwrap_or_default();
                            let ui_uri = ui.uri().as_uri().map(|s| s.to_string()).unwrap_or_default();
                            let plugin_uri = plugin.uri().as_uri().map(|s| s.to_string()).unwrap_or_default();
                            found = Some(UiInfo { plugin_uri, ui_uri, ui_type_uri, bundle_path, binary_path, external: false });
                            break;
                        }
                    } else if ui.is_a(&ext_class) {
                        let bundle_path = ui.bundle_uri().and_then(|n| n.path()).map(|(_, p)| p).unwrap_or_default();
                        let binary_path = ui.binary_uri().and_then(|n| n.path()).map(|(_, p)| p).unwrap_or_default();
                        let ui_uri = ui.uri().as_uri().map(|s| s.to_string()).unwrap_or_default();
                        let plugin_uri = plugin.uri().as_uri().map(|s| s.to_string()).unwrap_or_default();
                        found = Some(UiInfo { plugin_uri, ui_uri, ui_type_uri: "http://kxstudio.sf.net/ns/lv2ext/external-ui#Widget".to_string(), bundle_path, binary_path, external: true });
                        break;
                    }
                }
            }
            found
        };

        let port_count = plugin.ports_count();
        let ranges = plugin.port_ranges_float();
        let audio_port_class = world.new_uri("http://lv2plug.in/ns/lv2core#AudioPort");
        let control_port_class = world.new_uri("http://lv2plug.in/ns/lv2core#ControlPort");
        let input_class = world.new_uri("http://lv2plug.in/ns/lv2core#InputPort");
        let _output_class = world.new_uri("http://lv2plug.in/ns/lv2core#OutputPort");

        let mut audio_inputs = Vec::new();
        let mut audio_outputs = Vec::new();
        let mut control_ports = Vec::new();
        let atom_port_class = world.new_uri("http://lv2plug.in/ns/ext/atom#AtomPort");
        let midi_event_uri = world.new_uri("http://lv2plug.in/ns/ext/midi#MidiEvent");
        let mut midi_ports = Vec::new();
        for i in 0..port_count {
            let port = plugin.port_by_index(i).unwrap();

            if port.is_a(&audio_port_class) {
                if port.is_a(&input_class) {
                    audio_inputs.push(i);
                } else {
                    audio_outputs.push(i);
                }
            } else if port.is_a(&control_port_class) {
                control_ports.push(i);
            } else if port.is_a(&atom_port_class) && port.is_a(&input_class) && port.supports_event(&midi_event_uri) {
                midi_ports.push(i);
            }
        }

        let mut params = Vec::new();
        let mut control_param_index = vec![None; port_count];
        for &port_idx in &control_ports {
            let port = plugin.port_by_index(port_idx).unwrap();
            let sym = port.symbol().map(|n| n.as_str().unwrap_or("").to_string()).unwrap_or_default();
            let pname = port.name().map(|n| n.as_str().unwrap_or("").to_string()).unwrap_or_else(|| sym.clone());
            let r = ranges.get(port_idx).copied().unwrap_or(lilv::port::FloatRanges { min: 0.0, max: 1.0, default: 0.0 });
            params.push(ParamInfo {
                index: port_idx as u32,
                name: if pname.is_empty() { sym.clone() } else { pname },
                default_value: r.default as f64,
                min: r.min as f64,
                max: r.max as f64,
            });
            control_param_index[port_idx] = Some(params.len() - 1);
        }

        let num_inputs = audio_inputs.len() as u32;
        let num_outputs = audio_outputs.len() as u32;

        let info = PluginInfo {
            name,
            vendor: String::new(),
            version: String::new(),
            format: spaph_plugin::PluginFormat::Lv2,
            num_inputs,
            num_outputs,
            params,
            presets: Vec::new(),
        };

        let sample_rate = 48000.0;
        let block_size = 512usize;

        // URID feature
        let mut urid_map_struct = lv2_raw::LV2UridMap {
            handle: std::ptr::null_mut(),
            map: urid_map,
        };
        let midi_urid = urid_map(std::ptr::null_mut(), std::ffi::CString::new("http://lv2plug.in/ns/ext/midi#MidiEvent").unwrap().as_ptr());
        let sequence_urid = urid_map(std::ptr::null_mut(), std::ffi::CString::new("http://lv2plug.in/ns/ext/atom#Sequence").unwrap().as_ptr());
        let frame_time_urid = urid_map(std::ptr::null_mut(), std::ffi::CString::new("http://lv2plug.in/ns/ext/atom#frameTime").unwrap().as_ptr());

        let feature_uri = CString::new("http://lv2plug.in/ns/ext/urid#map").unwrap();
        let feature_uri_ptr = feature_uri.as_ptr();
        Box::leak(Box::new(feature_uri));
        let feature = lv2_raw::LV2Feature {
            uri: feature_uri_ptr,
            data: &mut urid_map_struct as *mut _ as *mut std::ffi::c_void,
        };

        // buf-size boundedBlockLength
        let bounded_uri = CString::new("http://lv2plug.in/ns/ext/buf-size#boundedBlockLength").unwrap();
        let bounded_uri_ptr = bounded_uri.as_ptr();
        Box::leak(Box::new(bounded_uri));
        let bounded_feature = lv2_raw::LV2Feature {
            uri: bounded_uri_ptr,
            data: std::ptr::null_mut(),
        };

        // options feature
        #[repr(C)]
        struct Lv2OptionsOption {
            context: i32,
            subject: u32,
            key: u32,
            size: u32,
            type_: u32,
            value: *const std::ffi::c_void,
        }
        let max_uri = CString::new("http://lv2plug.in/ns/ext/buf-size#maxBlockLength").unwrap();
        let min_uri = CString::new("http://lv2plug.in/ns/ext/buf-size#minBlockLength").unwrap();
        let int_uri = CString::new("http://lv2plug.in/ns/ext/atom#Int").unwrap();
        let max_key = urid_map(std::ptr::null_mut(), max_uri.as_ptr());
        let min_key = urid_map(std::ptr::null_mut(), min_uri.as_ptr());
        let int_type = urid_map(std::ptr::null_mut(), int_uri.as_ptr());
        let min_block = Box::leak(Box::new(block_size as i32));
        let max_block = Box::leak(Box::new(block_size as i32));
        let sample_rate_value = Box::leak(Box::new(sample_rate as f32));
        let sequence_uri = CString::new("http://lv2plug.in/ns/ext/buf-size#sequenceSize").unwrap();
        let sequence_key = urid_map(std::ptr::null_mut(), sequence_uri.as_ptr());
        let sequence_value = Box::leak(Box::new(1024i32));
        let sample_rate_key = urid_map(std::ptr::null_mut(), CString::new("http://lv2plug.in/ns/ext/parameters#sampleRate").unwrap().as_ptr());
        let sample_rate_type = urid_map(std::ptr::null_mut(), CString::new("http://lv2plug.in/ns/ext/atom#Float").unwrap().as_ptr());
        #[repr(C)]
        struct OptionsData {
            options: [Lv2OptionsOption; 5],
        }
        let leaked = Box::leak(Box::new(OptionsData {
            options: [
                Lv2OptionsOption { context: 0, subject: 0, key: min_key, size: std::mem::size_of::<i32>() as u32, type_: int_type, value: min_block as *const i32 as *const std::ffi::c_void },
                Lv2OptionsOption { context: 0, subject: 0, key: max_key, size: std::mem::size_of::<i32>() as u32, type_: int_type, value: max_block as *const i32 as *const std::ffi::c_void },
                Lv2OptionsOption { context: 0, subject: 0, key: sample_rate_key, size: std::mem::size_of::<f32>() as u32, type_: sample_rate_type, value: sample_rate_value as *const f32 as *const std::ffi::c_void },
                Lv2OptionsOption { context: 0, subject: 0, key: sequence_key, size: std::mem::size_of::<i32>() as u32, type_: int_type, value: sequence_value as *const i32 as *const std::ffi::c_void },
                Lv2OptionsOption { context: 0, subject: 0, key: 0, size: 0, type_: 0, value: std::ptr::null() },
            ],
        }));
        let options_uri = CString::new("http://lv2plug.in/ns/ext/options#options").unwrap();
        let options_uri_ptr = options_uri.as_ptr();
        Box::leak(Box::new(options_uri));
        let options_feature = lv2_raw::LV2Feature {
            uri: options_uri_ptr,
            data: leaked as *mut _ as *mut std::ffi::c_void,
        };

        // instance-access feature
        let instance_access_uri = CString::new("http://lv2plug.in/ns/ext/instance-access").unwrap();
        let instance_access_uri_ptr = instance_access_uri.as_ptr();
        Box::leak(Box::new(instance_access_uri));
        let instance_access_feature = lv2_raw::LV2Feature {
            uri: instance_access_uri_ptr,
            data: std::ptr::null_mut(),
        };

        // required features check
        let provided = [
            "http://lv2plug.in/ns/ext/urid#map",
            "http://lv2plug.in/ns/ext/buf-size#boundedBlockLength",
            "http://lv2plug.in/ns/ext/options#options",
            "http://lv2plug.in/ns/ext/instance-access",
        ];
        let mut missing = Vec::new();
        for f in plugin.required_features() {
            let uri = f.as_uri().unwrap_or("").to_string();
            if !provided.contains(&uri.as_str()) {
                missing.push(uri);
            }
        }
        if !missing.is_empty() {
            return Err(SpaphError::Plugin(format!("missing required LV2 features: {:?}", missing)));
        }

        let features = [&feature, &bounded_feature, &options_feature, &instance_access_feature];
        let instance = unsafe {
            plugin.instantiate(sample_rate, features.into_iter())
        }.ok_or_else(|| SpaphError::Plugin("failed to instantiate LV2 plugin".into()))?;

        // Prepare buffers
        let mut port_buffers = vec![Vec::new(); port_count];
        for &i in &audio_inputs {
            port_buffers[i] = vec![0.0f32; block_size];
        }
        for &i in &audio_outputs {
            port_buffers[i] = vec![0.0f32; block_size];
        }
        for &i in &control_ports {
            port_buffers[i] = vec![0.0f32; 1];
            if let Some(pi) = control_param_index[i] {
                port_buffers[i][0] = info.params[pi].default_value as f32;
            }
        }
        let mut midi_buffers = vec![Vec::new(); port_count];
        for &i in &midi_ports {
            midi_buffers[i] = vec![0u64; 512];
            let seq = midi_buffers[i].as_mut_ptr() as *mut lv2_raw::LV2AtomSequence;
            unsafe {
                (*seq).atom.size = std::mem::size_of::<lv2_raw::LV2AtomSequenceBody>() as u32;
                (*seq).atom.type_ = sequence_urid;
                (*seq).body.unit = frame_time_urid;
                (*seq).body.pad = 0;
            }
        }

        // Connect ports
        let mut inst = instance;
        for i in 0..port_count {
            if audio_inputs.contains(&i) || audio_outputs.contains(&i) || control_ports.contains(&i) {
                unsafe { inst.connect_port_mut(i, port_buffers[i].as_mut_ptr()); }
            } else if midi_ports.contains(&i) {
                unsafe { inst.connect_port_mut(i, midi_buffers[i].as_mut_ptr()); }
            } else {
                midi_buffers[i] = vec![0u64; 512];
                unsafe { inst.connect_port_mut(i, midi_buffers[i].as_mut_ptr()); }
            }
        }

        let active = unsafe { inst.activate() };

        Ok(Lv2Instance {
            info,
            _urid_map: urid_map_struct,
            _feature: feature,
            _bounded_feature: bounded_feature,
            _options_feature: options_feature,
            _instance_access_feature: instance_access_feature,
            active: Some(active),
            _world: world,
            _plugin: plugin.clone(),
            #[cfg(all(target_os = "linux", feature = "ui"))]
            ui_info,
            param_bridge: std::sync::Arc::new(std::sync::Mutex::new(ParamBridge::default())),
            sample_rate,
            _block_size: block_size,
            audio_inputs,
            audio_outputs,
            control_ports,
            midi_ports,
            port_buffers,
            midi_buffers,
            midi_urid,
            _sequence_urid: sequence_urid,
            _frame_time_urid: frame_time_urid,
            pending_midi: Vec::new(),
            _control_param_index: control_param_index,
        })
    }
}

impl PluginInstance for Lv2Instance {
    fn info(&self) -> &PluginInfo { &self.info }
    fn set_sample_rate(&mut self, sr: f64) { self.sample_rate = sr; }
    fn process(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], num_frames: usize) {
        // Apply pending UI writes
        if let Ok(mut b) = self.param_bridge.lock() {
            for (idx, val) in b.pending.drain(..) {
                let pi = idx as usize;
                if self.control_ports.contains(&pi) && pi < self.port_buffers.len() {
                    self.port_buffers[pi][0] = val;
                }
            }
        }
        let active = match &mut self.active {
            Some(a) => a,
            None => return,
        };
        for &i in self.audio_inputs.iter().chain(self.audio_outputs.iter()) {
            if self.port_buffers[i].len() < num_frames {
                self.port_buffers[i].resize(num_frames, 0.0);
                unsafe { active.instance_mut().connect_port_mut(i, self.port_buffers[i].as_mut_ptr()); }
            }
        }
        // Build MIDI atom sequences
        for port_idx in self.midi_ports.clone() {
            let buf = &mut self.midi_buffers[port_idx];
            if buf.is_empty() { continue; }
            unsafe {
                let seq = buf.as_mut_ptr() as *mut lv2_raw::LV2AtomSequence;
                lv2_raw::atomutils::lv2_atom_sequence_clear(seq);
            }
            for data in &self.pending_midi {
                let words = (std::mem::size_of::<lv2_raw::LV2AtomEvent>() + data.len() + 7) / 8;
                let mut event_buf = vec![0u64; words];
                unsafe {
                    let ev = event_buf.as_mut_ptr() as *mut lv2_raw::LV2AtomEvent;
                    (*ev).time_in_frames = 0;
                    (*ev).body.size = data.len() as u32;
                    (*ev).body.type_ = self.midi_urid;
                    std::ptr::copy_nonoverlapping(data.as_ptr(), (ev as *mut u8).add(std::mem::size_of::<lv2_raw::LV2AtomEvent>()), data.len());
                }
                unsafe {
                    let seq = buf.as_mut_ptr() as *mut lv2_raw::LV2AtomSequence;
                    lv2_raw::atomutils::lv2_atom_sequence_append_event(seq, (buf.len() * 8) as u32, event_buf.as_ptr() as *const lv2_raw::LV2AtomEvent);
                }
            }
        }
        self.pending_midi.clear();

        for (ch, &port_idx) in self.audio_inputs.iter().enumerate() {
            let buf = &mut self.port_buffers[port_idx];
            for i in 0..num_frames {
                buf[i] = if ch < inputs.len() && i < inputs[ch].len() { inputs[ch][i] } else { 0.0 };
            }
        }
        unsafe { active.run(num_frames); }
        for (ch, &port_idx) in self.audio_outputs.iter().enumerate() {
            let buf = &self.port_buffers[port_idx];
            if ch < outputs.len() {
                let n = num_frames.min(buf.len()).min(outputs[ch].len());
                for i in 0..n { outputs[ch][i] = buf[i]; }
            }
        }
    }
    fn handle_midi(&mut self, event: &MidiEvent) { self.pending_midi.push(event.data.clone()); }
    fn handle_midi_events(&mut self, events: &[MidiEvent]) { for e in events { self.pending_midi.push(e.data.clone()); } }
    fn get_param(&self, index: u32) -> f64 {
        let port_idx = index as usize;
        if self.control_ports.contains(&port_idx) { self.port_buffers[port_idx][0] as f64 } else { 0.0 }
    }
    fn set_param(&mut self, index: u32, value: f64) {
        let port_idx = index as usize;
        if self.control_ports.contains(&port_idx) {
            self.port_buffers[port_idx][0] = value as f32;
            let suil = self.param_bridge.lock().ok().map(|b| b.suil_instance).unwrap_or(std::ptr::null_mut());
            if !suil.is_null() {
                let v = value as f32;
                unsafe {
                    #[link(name = "suil-0")]
                    unsafe extern "C" { fn suil_instance_port_event(instance: *mut std::ffi::c_void, port_index: u32, buffer_size: u32, format: u32, buffer: *const std::ffi::c_void); }
                    suil_instance_port_event(suil, index, 4, 0, &v as *const f32 as *const std::ffi::c_void);
                }
            }
        }
    }
    fn save_state(&self) -> Result<Vec<u8>> {
        let active = self.active.as_ref().ok_or_else(|| SpaphError::Plugin("not active".into()))?;
        let urid_map = unsafe { &mut (*(self as *const Self as *mut Self))._urid_map };
        let state = self._plugin.new_state_from_instance(
            active.instance(), urid_map, None, None, None, None, None,
            lv2_sys::LV2_State_Flags(0), std::iter::empty::<&lv2_raw::LV2Feature>(),
        ).ok_or_else(|| SpaphError::Plugin("failed to create state".into()))?;
        let mut unmap = lv2_sys::LV2_URID_Unmap { handle: std::ptr::null_mut(), unmap: Some(urid_unmap_fn) };
        let uri = "http://spaph/state";
        let s = state.to_string(urid_map, &mut unmap, uri, None)
            .ok_or_else(|| SpaphError::Plugin("failed to serialize state".into()))?;
        Ok(s.into_bytes())
    }
    fn load_state(&mut self, data: &[u8]) -> Result<()> {
        let s = std::str::from_utf8(data).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        let state = self._world.new_state_from_string(&mut self._urid_map, s)
            .ok_or_else(|| SpaphError::Plugin("failed to parse state".into()))?;
        let active = self.active.as_mut().ok_or_else(|| SpaphError::Plugin("not active".into()))?;
        state.restore(active.instance(), None, lv2_sys::LV2_State_Flags(0), std::iter::empty::<&lv2_raw::LV2Feature>());
        Ok(())
    }
    fn save_preset_file(&self, path: &Path) -> Result<()> {
        let data = self.save_state()?;
        std::fs::write(path, data).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        Ok(())
    }
    fn load_preset_file(&mut self, path: &Path) -> Result<()> {
        let data = std::fs::read(path).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        self.load_state(&data)
    }
    #[cfg(all(target_os = "linux", feature = "ui"))]
    fn has_editor(&self) -> bool { self.ui_info.is_some() }
    #[cfg(all(target_os = "linux", feature = "ui"))]
    fn open_editor_session(&mut self) -> Result<Box<dyn spaph_plugin::EditorSession>> {
        let info = self.ui_info.clone().ok_or_else(|| SpaphError::Plugin("no UI".into()))?;
        let handle = self.active.as_ref().map(|a| a.instance().handle()).unwrap_or(std::ptr::null_mut());
        let urid_ptr = &mut self._urid_map as *mut lv2_raw::LV2UridMap;
        let bridge = self.param_bridge.clone();
        if info.external {
            Ok(Box::new(ExternalUiSession::new(self.info.name.clone(), info, handle, bridge)?))
        } else {
            Ok(Box::new(Lv2EditorSession::new(self.info.name.clone(), info, handle, urid_ptr, bridge)?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn save_load_state_roundtrip_yoshimi() {
        let path = Path::new("/usr/lib/lv2/yoshimi.lv2");
        if !path.join("manifest.ttl").is_file() {
            return;
        }
        let mut inst = Lv2Instance::new(path).expect("load");
        inst.activate().ok();
        let data = inst.save_state().expect("save_state");
        assert!(!data.is_empty());
        let mut inst2 = Lv2Instance::new(path).expect("load2");
        inst2.activate().ok();
        inst2.load_state(&data).expect("load_state");
    }
}