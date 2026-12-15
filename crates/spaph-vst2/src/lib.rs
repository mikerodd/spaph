//! VST2 host support for spaph, built on the `vst` crate (VST 2.4 ABI).

#![allow(deprecated)]

use spaph_plugin::{
    EditorSession, ParamInfo, PluginFactory, PluginInfo as SpaphPluginInfo,
    PluginInstance as SpaphPluginInstance,
};
use spaph_types::{MidiEvent, PluginFormat, Result, SpaphError};
use std::path::Path;
use std::sync::{Arc, Mutex};

mod editor;
mod fxp;

use fxp::{Body, Fxp};
use vst::editor::Editor;
use vst::host::{Host, PluginLoader};
use vst::plugin::{Info as VstInfo, Plugin, PluginParameters};

pub struct Vst2Host {
    pub block_size: std::sync::Mutex<isize>,
    /// Rate reported to the plugin. Defaults to the rate the plugin is opened at, so a plugin
    /// that asks during `effOpen` does not see 0 Hz (some divide by it or allocate nothing).
    /// Written through the surrounding `Mutex<Vst2Host>`.
    pub sample_rate: f32,
}
impl Host for Vst2Host {
    fn get_block_size(&self) -> isize {
        *self.block_size.lock().unwrap()
    }
    fn get_sample_rate(&self) -> f32 {
        self.sample_rate
    }
}

/// Input pointers for a VST2 `processReplacing` call: at least `declared` channels and never
/// fewer than two, each either the caller's channel or `silent` when the caller has none.
/// The result is never empty, so the plugin always gets valid pointers.
pub fn pad_input_pointers(
    given: &[*const f32],
    declared: usize,
    silent: *const f32,
) -> Vec<*const f32> {
    let count = given.len().max(declared).max(2);
    (0..count)
        .map(|i| given.get(i).copied().unwrap_or(silent))
        .collect()
}

pub struct Vst2Factory;
impl PluginFactory for Vst2Factory {
    fn format(&self) -> PluginFormat {
        PluginFormat::Vst2
    }
    fn can_load(&self, path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| matches!(e.to_lowercase().as_str(), "dll" | "so" | "vst"))
            .unwrap_or(false)
    }
    fn load(&self, path: &Path) -> Result<Box<dyn SpaphPluginInstance>> {
        // Load steps are traced at info level: if the plugin crashes the process, the last
        // step printed shows where it died.
        tracing::info!("vst2 load: loading library {}", path.display());
        let host = Arc::new(Mutex::new(Vst2Host {
            block_size: std::sync::Mutex::new(512),
            sample_rate: 48000.0,
        }));
        let mut loader = PluginLoader::load(path, host.clone())
            .map_err(|e| SpaphError::Plugin(e.to_string()))?;
        tracing::info!("vst2 load: library loaded, creating instance");
        let mut inst = loader
            .instance()
            .map_err(|e| SpaphError::Plugin(e.to_string()))?;
        tracing::info!("vst2 load: instance created, calling effOpen");
        // effOpen (`init`) must come before the editor rect is queried: some plugins (e.g. DPF
        // based, such as MVerb) report a 0x0 rect until they are opened. It is called once
        // here; `init` below then skips it, as the SDK expects effOpen exactly once.
        inst.init();
        tracing::info!("vst2 load: effOpen done, editor not queried");
        // The editor rect is deliberately not queried at load. Querying it (effEditGetRect)
        // makes amsynth (JUCE VST2 wrapper) create its editor/GUI objects before any
        // effEditOpen; effClose then crashes in ~Control unless the editor was opened at
        // some point. The rect is queried lazily on the first `plugin show`, the only
        // time it is needed. Plugins loaded into a scene pool may never be shown.
        let vst_info: VstInfo = inst.get_info();
        tracing::info!(
            "vst2 load: info '{}' {} inputs, {} outputs, {} params",
            vst_info.name,
            vst_info.inputs,
            vst_info.outputs,
            vst_info.parameters
        );
        let params = inst.get_parameter_object();
        let num = vst_info.parameters.max(0) as u32;
        // Parameter names and values are NOT read here: querying every parameter during load
        // crashed Strum GS-2 (Windows) at parameter 4. Names come from `param_name` and values
        // from `get_param`, both on demand.
        tracing::info!("vst2 load: {} parameters (read on demand)", num);
        let param_infos: Vec<ParamInfo> = (0..num)
            .map(|i| ParamInfo {
                index: i,
                name: String::new(),
                default_value: 0.0,
                min: 0.0,
                max: 1.0,
            })
            .collect();
        let num_presets = vst_info.presets.max(0) as usize;
        tracing::info!("vst2 load: reading {} presets", num_presets);
        let mut preset_names = Vec::with_capacity(num_presets);
        let orig = params.get_preset_num();
        for i in 0..num_presets {
            tracing::debug!("vst2 load: preset {} select", i);
            params.change_preset(i as i32);
            let name = params.get_current_preset_name();
            preset_names.push(if name.is_empty() {
                format!("Preset {}", i + 1)
            } else {
                name
            });
        }
        params.change_preset(orig);
        tracing::info!("vst2 load: presets read, building plugin info");
        let info = SpaphPluginInfo {
            name: vst_info.name.clone(),
            vendor: vst_info.vendor.clone(),
            version: vst_info.version.to_string(),
            format: PluginFormat::Vst2,
            num_inputs: vst_info.inputs as u32,
            num_outputs: vst_info.outputs as u32,
            params: param_infos,
            presets: preset_names,
        };
        Ok(Box::new(Vst2Instance {
            info,
            params,
            fx_id: vst_info.unique_id,
            fx_version: vst_info.version,
            // Declared before `_instance` so the editor is dropped first.
            editor_slot: Arc::new(Mutex::new(EditorState::Unqueried)),
            _instance: inst,
            host,
            opened: true,
            resumed: false,
            silence: Vec::new(),
            sample_rate: 48000.0,
        }))
    }
}

/// The plugin's `Editor` object. It is only used on the console thread, which owns the
/// plugin; it is moved in and out of the instance's slot, never shared.
struct SendEditor(Box<dyn Editor>);

// SAFETY: the editor is only touched on the console thread that loaded the plugin.
unsafe impl Send for SendEditor {}

/// Editor lifecycle for one instance. The editor is created (once  the `vst` crate
/// allows a single `get_editor` per instance) on the first `open_editor_session`,
/// never at load: see `Vst2Factory::load`.
enum EditorState {
    /// Not queried yet; whether the plugin has an editor is unknown.
    Unqueried,
    /// Editor exists and no window is open.
    Ready(SendEditor),
    /// Queried: the plugin has no editor (or reported a 0x0 rect).
    NoEditor,
    /// Editor exists, a session currently owns it.
    Open,
}

/// An open VST2 editor window. Dropping or closing it returns the editor to the instance.
struct Vst2Session {
    editor: Option<SendEditor>,
    window: Box<dyn editor::HostWindow>,
    slot: Arc<Mutex<EditorState>>,
}

impl Vst2Session {
    fn release(&mut self) {
        if let Some(mut editor) = self.editor.take() {
            editor::detach(editor.0.as_mut());
            *self.slot.lock().unwrap() = EditorState::Ready(editor);
        }
    }
}

impl EditorSession for Vst2Session {
    fn tick(&mut self) -> bool {
        match self.editor.as_mut() {
            Some(editor) => editor::tick(editor.0.as_mut(), self.window.as_mut()),
            None => false,
        }
    }

    fn close(mut self: Box<Self>) {
        self.release();
    }
}

impl Drop for Vst2Session {
    fn drop(&mut self) {
        self.release();
    }
}

pub struct Vst2Instance {
    info: SpaphPluginInfo,
    params: Arc<dyn PluginParameters>,
    fx_id: i32,
    fx_version: i32,
    /// Editor state; taken by `open_editor_session` and returned on close.
    /// Created lazily on first show, not at load (see `Vst2Factory::load`).
    editor_slot: Arc<Mutex<EditorState>>,
    _instance: vst::host::PluginInstance,
    /// Host callbacks, so the rate reported to the plugin tracks `set_sample_rate`.
    host: Arc<Mutex<Vst2Host>>,
    /// effOpen has already been sent (at load); `init` must not send it again.
    opened: bool,
    /// effMainsChanged(on) has been sent and not yet matched by effMainsChanged(off).
    /// `resume`/`suspend` are state transitions into the resumed/suspended state, so
    /// repeated calls must not re-send them: several callers activate (core arm, CLI
    /// load, audio attach), and none of them may assume the others did not.
    resumed: bool,
    /// Zeros used for input channels the caller does not provide. Grown on demand.
    silence: Vec<f32>,
    sample_rate: f64,
}

impl Drop for Vst2Instance {
    fn drop(&mut self) {
        // effClose must not reach a plugin that is still resumed. Not every path
        // deactivates first (unloading a never-attached plugin drops it directly),
        // so suspend here, while `_instance` (and its effClose) is still alive.
        if self.resumed {
            self._instance.suspend();
            self.resumed = false;
        }
    }
}

unsafe impl Send for Vst2Instance {}

impl SpaphPluginInstance for Vst2Instance {
    fn info(&self) -> &SpaphPluginInfo {
        &self.info
    }
    fn set_sample_rate(&mut self, sr: f64) {
        self.sample_rate = sr;
        if let Ok(mut host) = self.host.lock() {
            host.sample_rate = sr as f32;
        }
        self._instance.set_sample_rate(sr as f32);
    }
    fn set_block_size(&mut self, n: usize) {
        self._instance.set_block_size(n as i64);
    }
    fn init(&mut self) {
        if !self.opened {
            self._instance.init();
            self.opened = true;
        }
    }
    fn resume(&mut self) {
        if !self.resumed {
            self._instance.resume();
            self.resumed = true;
        }
    }
    fn deactivate(&mut self) {
        if self.resumed {
            self._instance.suspend();
            self.resumed = false;
        }
    }
    fn process(&mut self, inputs: &[&[f32]], outputs: &mut [&mut [f32]], num_frames: usize) {
        // Plugins may read input pointers even when they declare no inputs (Strum GS-2 does).
        // Never hand them an empty array: its pointer is dangling (8), and the plugin crashes
        // reading it. Missing channels point at silence.
        if self.silence.len() < num_frames {
            self.silence.resize(num_frames, 0.0);
        }
        let silent = self.silence.as_ptr();
        let given: Vec<*const f32> = inputs.iter().map(|b| b.as_ptr()).collect();
        let input_ptrs = pad_input_pointers(&given, self.info.num_inputs as usize, silent);
        let mut output_ptrs: Vec<*mut f32> = outputs.iter_mut().map(|b| b.as_mut_ptr()).collect();
        let mut audio = unsafe {
            vst::buffer::AudioBuffer::from_raw(
                input_ptrs.len(),
                output_ptrs.len(),
                input_ptrs.as_ptr(),
                output_ptrs.as_mut_ptr(),
                num_frames,
            )
        };
        static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        if FIRST.swap(false, std::sync::atomic::Ordering::Relaxed) {
            tracing::info!(
                "vst2 process: first block for '{}' ({} frames, {} in, {} out)",
                self.info.name,
                num_frames,
                input_ptrs.len(),
                output_ptrs.len()
            );
        }
        vst::set_realtime_thread(true);
        self._instance.process(&mut audio);
        vst::set_realtime_thread(false);
    }

    fn handle_midi(&mut self, event: &MidiEvent) {
        self.handle_midi_events(std::slice::from_ref(event));
    }

    fn handle_midi_events(&mut self, events: &[MidiEvent]) {
        let mut midi_events: Vec<vst::api::MidiEvent> = Vec::new();
        for ev in events {
            if ev.data.is_empty() {
                continue;
            }
            let me = vst::api::MidiEvent {
                event_type: vst::api::EventType::Midi,
                byte_size: std::mem::size_of::<vst::api::MidiEvent>() as i32,
                delta_frames: 0,
                flags: 0,
                note_length: 0,
                note_offset: 0,
                midi_data: [
                    ev.data[0],
                    *ev.data.get(1).unwrap_or(&0),
                    *ev.data.get(2).unwrap_or(&0),
                ],
                _midi_reserved: 0,
                detune: 0,
                note_off_velocity: 0,
                _reserved1: 0,
                _reserved2: 0,
            };
            midi_events.push(me);
        }
        if midi_events.is_empty() {
            return;
        }
        for ev in events {
            tracing::debug!("vst2 midi -> effProcessEvents: {:02x?}", ev.data);
        }
        let n = midi_events.len();
        let size = std::mem::size_of::<vst::api::Events>()
            + (n.saturating_sub(2)) * std::mem::size_of::<*mut vst::api::Event>();
        // Back the block with u64 words so it is 8-byte aligned, as `Events` requires.
        let mut buf = vec![0u64; size.div_ceil(8)];
        let events_ptr = buf.as_mut_ptr() as *mut vst::api::Events;
        let mut boxes: Vec<Box<vst::api::MidiEvent>> =
            midi_events.into_iter().map(Box::new).collect();
        unsafe {
            (*events_ptr).num_events = n as i32;
            (*events_ptr)._reserved = 0;
            let slot = &mut (*events_ptr).events as *mut [*mut vst::api::Event; 2]
                as *mut *mut vst::api::Event;
            for (i, b) in boxes.iter_mut().enumerate() {
                *slot.add(i) = b.as_mut() as *mut vst::api::MidiEvent as *mut vst::api::Event;
            }
            self._instance.process_events(&*events_ptr);
        }
    }

    fn preset_name(&self, index: usize) -> Option<String> {
        self.info.presets.get(index).cloned()
    }
    fn select_preset(&mut self, index: usize) -> Result<()> {
        if index >= self.info.presets.len() {
            return Err(SpaphError::Plugin("preset index out of range".into()));
        }
        self.params.change_preset(index as i32);
        Ok(())
    }

    fn load_preset_file(&mut self, path: &std::path::Path) -> Result<()> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();
        if ext == "fxb" {
            return Err(SpaphError::Plugin(
                "VST2 bank files (.fxb) are not supported yet; use .fxp".into(),
            ));
        }
        let data = std::fs::read(path).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        self.load_state(&data)
    }

    fn has_editor(&self) -> bool {
        // `Unqueried` reports false: whether an editor exists is only known after the
        // first show attempt queries the rect (querying at load is unsafe, see `load`).
        matches!(
            *self.editor_slot.lock().unwrap(),
            EditorState::Ready(_) | EditorState::Open
        )
    }

    fn open_editor_session(&mut self) -> Result<Box<dyn EditorSession>> {
        let slot = self.editor_slot.clone();
        let mut editor = {
            let mut state = slot.lock().unwrap();
            match &mut *state {
                EditorState::Open => {
                    return Err(SpaphError::Plugin("editor is already open".into()));
                }
                EditorState::NoEditor => {
                    return Err(SpaphError::Plugin("plugin has no editor".into()));
                }
                EditorState::Ready(_) => match std::mem::replace(&mut *state, EditorState::Open) {
                    EditorState::Ready(editor) => editor,
                    _ => unreachable!("state was Ready"),
                },
                EditorState::Unqueried => {
                    // First show: query the rect now. `get_editor` can only be called
                    // once per instance, and this state is left behind in all paths.
                    tracing::debug!(
                        "vst2 editor: querying rect for '{}' on first show",
                        self.info.name
                    );
                    match self._instance.get_editor().filter(|e| e.size() != (0, 0)) {
                        Some(editor) => {
                            *state = EditorState::Open;
                            SendEditor(editor)
                        }
                        None => {
                            *state = EditorState::NoEditor;
                            return Err(SpaphError::Plugin("plugin has no editor".into()));
                        }
                    }
                }
            }
        };
        let (width, height) = editor.0.size();
        let attached =
            editor::open_window(&self.info.name, width, height).and_then(|mut window| {
                editor::attach(editor.0.as_mut(), window.as_mut())?;
                Ok(window)
            });
        match attached {
            Ok(window) => Ok(Box::new(Vst2Session {
                editor: Some(editor),
                window,
                slot: self.editor_slot.clone(),
            })),
            Err(e) => {
                // Nothing was opened: give the editor back so it can be tried again later.
                *self.editor_slot.lock().unwrap() = EditorState::Ready(editor);
                Err(e)
            }
        }
    }

    fn save_preset_file(&self, path: &std::path::Path) -> Result<()> {
        let data = self.save_state()?;
        std::fs::write(path, data).map_err(|e| SpaphError::Plugin(e.to_string()))?;
        Ok(())
    }

    fn get_param(&self, index: u32) -> f64 {
        self.params.get_parameter(index as i32) as f64
    }
    fn param_name(&self, index: u32) -> String {
        self.params.get_parameter_name(index as i32)
    }
    fn set_param(&mut self, index: u32, value: f64) {
        self.params.set_parameter(index as i32, value as f32);
    }
    /// Current program as `.fxp` bytes: the opaque chunk when the plugin provides one,
    /// otherwise its parameter values.
    fn save_state(&self) -> Result<Vec<u8>> {
        let chunk = self.params.get_preset_data();
        let body = if chunk.is_empty() {
            let values = (0..self.info.params.len() as i32)
                .map(|i| self.params.get_parameter(i))
                .collect();
            Body::Params(values)
        } else {
            Body::Chunk(chunk)
        };
        let program = Fxp {
            fx_id: self.fx_id,
            fx_version: self.fx_version,
            name: self.params.get_current_preset_name(),
            body,
        };
        Ok(fxp::encode(&program))
    }

    fn load_state(&mut self, data: &[u8]) -> Result<()> {
        let program = fxp::decode(data).map_err(SpaphError::Plugin)?;
        if program.fx_id != self.fx_id {
            return Err(SpaphError::Plugin(format!(
                "preset was saved for plugin id {:#x}, this plugin is {:#x}",
                program.fx_id, self.fx_id
            )));
        }
        match program.body {
            Body::Chunk(chunk) => self.params.load_preset_data(&chunk),
            Body::Params(values) => {
                if values.len() != self.info.params.len() {
                    return Err(SpaphError::Plugin(format!(
                        "preset has {} parameters, plugin has {}",
                        values.len(),
                        self.info.params.len()
                    )));
                }
                for (i, v) in values.into_iter().enumerate() {
                    self.params.set_parameter(i as i32, v);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::pad_input_pointers;

    #[test]
    fn empty_input_array_is_replaced_by_silence_pointers() {
        // Regression (Strum GS-2, Windows): a plugin with 0 declared inputs read an empty
        // pointer array (dangling pointer 8) and crashed. Two valid silent channels are given.
        let silent = 0x1000 as *const f32;
        let out = pad_input_pointers(&[], 0, silent);
        assert_eq!(out, vec![silent, silent]);
    }

    #[test]
    fn caller_channels_are_kept_and_missing_ones_padded() {
        let a = 0x2000 as *const f32;
        let silent = 0x1000 as *const f32;
        assert_eq!(pad_input_pointers(&[a], 2, silent), vec![a, silent]);
        assert_eq!(pad_input_pointers(&[a], 3, silent), vec![a, silent, silent]);
    }

    #[test]
    fn host_reports_its_sample_rate() {
        use vst::host::Host;
        let host = super::Vst2Host {
            block_size: std::sync::Mutex::new(512),
            sample_rate: 44100.0,
        };
        assert_eq!(host.get_sample_rate(), 44100.0);
        assert_eq!(host.get_block_size(), 512);
    }
}
