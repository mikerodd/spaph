//! LV2 host support for spaph (Phase 1: audio + parameters, no UI/state/presets).

use lilv::World;
use spaph_plugin::{PluginFactory, PluginFormat, PluginInfo, PluginInstance, ParamInfo};
use spaph_types::{MidiEvent, Result, SpaphError};
use std::ffi::CString;
use std::os::raw::c_char;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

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
    _feature_uri: CString,
    _feature: lv2_raw::LV2Feature,
    _bounded_uri: CString,
    _bounded_feature: lv2_raw::LV2Feature,
    _options_uri: CString,
    _options_feature: lv2_raw::LV2Feature,
    _instance_access_uri: CString,
    _instance_access_feature: lv2_raw::LV2Feature,
    _world: World,
    active: Option<lilv::instance::ActiveInstance>,
    sample_rate: f64,
    _block_size: usize,
    audio_inputs: Vec<usize>,
    audio_outputs: Vec<usize>,
    control_ports: Vec<usize>,
    port_buffers: Vec<Vec<f32>>,
    _control_param_index: Vec<Option<usize>>,
}

impl Lv2Instance {
    fn new(path: &Path) -> Result<Self> {
        let world = World::new();

        let abs = path
            .canonicalize()
            .map_err(|e| SpaphError::Plugin(format!("cannot resolve path: {}", e)))?;
        let bundle_uri_str = format!("file://{}/", abs.display());

        let bundle_node = world.new_uri(&bundle_uri_str);
        world.load_bundle(&bundle_node);
        world.load_all();

        // Find plugin provided by this bundle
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

        let port_count = plugin.ports_count();
        let ranges = plugin.port_ranges_float();
        let audio_port_class = world.new_uri("http://lv2plug.in/ns/lv2core#AudioPort");
        let control_port_class = world.new_uri("http://lv2plug.in/ns/lv2core#ControlPort");
        let input_class = world.new_uri("http://lv2plug.in/ns/lv2core#InputPort");
        let _output_class = world.new_uri("http://lv2plug.in/ns/lv2core#OutputPort");

        let mut audio_inputs = Vec::new();
        let mut audio_outputs = Vec::new();
        let mut control_ports = Vec::new();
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
        let feature_uri = CString::new("http://lv2plug.in/ns/ext/urid#map").unwrap();
        let feature = lv2_raw::LV2Feature {
            uri: feature_uri.as_ptr(),
            data: &mut urid_map_struct as *mut _ as *mut std::ffi::c_void,
        };

        // buf-size boundedBlockLength
        let bounded_uri = CString::new("http://lv2plug.in/ns/ext/buf-size#boundedBlockLength").unwrap();
        let bounded_feature = lv2_raw::LV2Feature {
            uri: bounded_uri.as_ptr(),
            data: std::ptr::null_mut(),
        };

        // options feature (empty)
        let options_uri = CString::new("http://lv2plug.in/ns/ext/options#options").unwrap();
        let options_feature = lv2_raw::LV2Feature {
            uri: options_uri.as_ptr(),
            data: std::ptr::null_mut(),
        };

        let instance_access_uri = CString::new("http://lv2plug.in/ns/ext/instance-access").unwrap();
        let instance_access_feature = lv2_raw::LV2Feature {
            uri: instance_access_uri.as_ptr(),
            data: std::ptr::null_mut(),
        };

        let features = [&feature, &bounded_feature, &options_feature, &instance_access_feature];
        // Check required features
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
            return Err(SpaphError::Plugin(format!(
                "LV2 plugin requires unsupported features: {}",
                missing.join(", ")
            )));
        }
        let instance = unsafe {
            plugin.instantiate(sample_rate, features.into_iter())
        }
        .ok_or_else(|| SpaphError::Plugin("failed to instantiate LV2 plugin".into()))?;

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

        // Connect ports
        let mut inst = instance;
        for i in 0..port_count {
            if audio_inputs.contains(&i) || audio_outputs.contains(&i) || control_ports.contains(&i) {
                unsafe {
                    inst.connect_port_mut(i, port_buffers[i].as_mut_ptr());
                }
            }
        }

        let active = unsafe { inst.activate() };

        Ok(Lv2Instance {
            info,
            _urid_map: urid_map_struct,
            _feature_uri: feature_uri,
            _feature: feature,
            _bounded_uri: bounded_uri,
            _bounded_feature: bounded_feature,
            _options_uri: options_uri,
            _options_feature: options_feature,
            _instance_access_uri: instance_access_uri,
            _instance_access_feature: instance_access_feature,
            _world: world,
            active: Some(active),
            sample_rate,
            _block_size: block_size,
            audio_inputs,
            audio_outputs,
            control_ports,
            port_buffers,
            _control_param_index: control_param_index,
        })
    }
}

impl PluginInstance for Lv2Instance {
    fn info(&self) -> &PluginInfo {
        &self.info
    }
    fn set_sample_rate(&mut self, sr: f64) {
        self.sample_rate = sr;
    }
    fn process(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], num_frames: usize) {
        let active = match &mut self.active {
            Some(a) => a,
            None => return,
        };
        for (ch, &port_idx) in self.audio_inputs.iter().enumerate() {
            let buf = &mut self.port_buffers[port_idx];
            for i in 0..num_frames {
                buf[i] = if ch < inputs.len() && i < inputs[ch].len() {
                    inputs[ch][i]
                } else {
                    0.0
                };
            }
        }
        unsafe {
            active.run(num_frames);
        }
        for (ch, &port_idx) in self.audio_outputs.iter().enumerate() {
            let buf = &self.port_buffers[port_idx];
            if ch < outputs.len() {
                for i in 0..num_frames {
                    outputs[ch][i] = buf[i];
                }
            }
        }
    }
    fn get_param(&self, index: u32) -> f64 {
        let port_idx = index as usize;
        if self.control_ports.contains(&port_idx) {
            self.port_buffers[port_idx][0] as f64
        } else {
            0.0
        }
    }
    fn set_param(&mut self, index: u32, value: f64) {
        let port_idx = index as usize;
        if self.control_ports.contains(&port_idx) {
            self.port_buffers[port_idx][0] = value as f32;
        }
    }
    fn save_state(&self) -> Result<Vec<u8>> {
        Ok(vec![])
    }
    fn load_state(&mut self, _data: &[u8]) -> Result<()> {
        Ok(())
    }
    fn handle_midi(&mut self, _event: &MidiEvent) {}
}