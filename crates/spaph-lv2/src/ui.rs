use crate::{ParamBridge, UiInfo};
use spaph_plugin::EditorSession;
use spaph_types::{Result, SpaphError};
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_long, c_ulong, c_void};

#[link(name = "X11")]
unsafe extern "C" {
    fn XOpenDisplay(display_name: *const c_char) -> *mut c_void;
    fn XDefaultScreen(display: *mut c_void) -> c_int;
    fn XRootWindow(display: *mut c_void, screen: c_int) -> c_ulong;
    fn XBlackPixel(display: *mut c_void, screen: c_int) -> c_ulong;
    fn XWhitePixel(display: *mut c_void, screen: c_int) -> c_ulong;
    fn XCreateSimpleWindow(
        display: *mut c_void,
        parent: c_ulong,
        x: c_int,
        y: c_int,
        width: c_uint,
        height: c_uint,
        border_width: c_uint,
        border: c_ulong,
        background: c_ulong,
    ) -> c_ulong;
    fn XStoreName(display: *mut c_void, w: c_ulong, name: *const c_char);
    fn XSelectInput(display: *mut c_void, w: c_ulong, mask: c_long);
    fn XMapWindow(display: *mut c_void, w: c_ulong);
    fn XPending(display: *mut c_void) -> c_int;
    fn XNextEvent(display: *mut c_void, event: *mut c_void);
    fn XInternAtom(display: *mut c_void, name: *const c_char, only_if_exists: c_int) -> c_ulong;
    fn XSetWMProtocols(display: *mut c_void, w: c_ulong, protocols: *mut c_ulong, count: c_int) -> c_int;
    fn XDestroyWindow(display: *mut c_void, w: c_ulong);
    fn XCloseDisplay(display: *mut c_void);
    fn XFlush(display: *mut c_void);
}

use std::os::raw::c_uint;

const EXPOSURE_MASK: c_long = 1 << 15;
const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
const CLIENT_MESSAGE: i32 = 33;

#[link(name = "suil-0")]
unsafe extern "C" {
    fn suil_init(argc: *mut c_int, argv: *mut *mut *mut c_char, key: c_int, ...);
    fn suil_host_new(
        write_func: Option<extern "C" fn(*mut c_void, u32, u32, u32, *const c_void)>,
        index_func: Option<extern "C" fn(*mut c_void, *const c_char) -> u32>,
        subscribe_func: Option<extern "C" fn(*mut c_void, u32, u32, *const lv2_raw::LV2Feature) -> u32>,
        unsubscribe_func: Option<extern "C" fn(*mut c_void, u32, u32, *const lv2_raw::LV2Feature) -> u32>,
    ) -> *mut c_void;
    fn suil_instance_new(
        host: *mut c_void,
        controller: *mut c_void,
        container_type_uri: *const c_char,
        plugin_uri: *const c_char,
        ui_uri: *const c_char,
        ui_type_uri: *const c_char,
        ui_bundle_path: *const c_char,
        ui_binary_path: *const c_char,
        features: *const *const lv2_raw::LV2Feature,
    ) -> *mut c_void;
    fn suil_instance_get_widget(instance: *mut c_void) -> *mut c_void;
    fn suil_instance_get_handle(instance: *mut c_void) -> *mut c_void;
    fn suil_instance_extension_data(instance: *mut c_void, uri: *const c_char) -> *const c_void;
    fn suil_instance_free(instance: *mut c_void);
    fn suil_host_free(host: *mut c_void);
}

#[repr(C)]
struct Lv2UiIdleInterface {
    idle: Option<extern "C" fn(handle: *mut c_void) -> i32>,
}

pub struct ExternalUiSession {
    closed: bool,
    widget: *mut Lv2ExternalUiWidget,
    _host: Box<Lv2ExternalUiHost>,
    _lib: *mut c_void,
    cleanup: Option<extern "C" fn(*mut c_void)>,
    ui_handle: *mut c_void,
}

#[repr(C)]
struct Lv2ExternalUiWidget {
    run: Option<extern "C" fn(*mut Lv2ExternalUiWidget)>,
    show: Option<extern "C" fn(*mut Lv2ExternalUiWidget)>,
    hide: Option<extern "C" fn(*mut Lv2ExternalUiWidget)>,
}

#[repr(C)]
struct Lv2ExternalUiHost {
    ui_closed: Option<extern "C" fn(*mut c_void)>,
    plugin_human_id: *const c_char,
}

static mut EXT_CLOSED_FLAG: bool = false;

extern "C" fn ext_ui_closed(_controller: *mut c_void) {
    unsafe { EXT_CLOSED_FLAG = true; }
}

#[repr(C)]
struct Lv2UiDescriptor {
    uri: *const c_char,
    instantiate: Option<
        extern "C" fn(
            desc: *const Lv2UiDescriptor,
            plugin_uri: *const c_char,
            bundle_path: *const c_char,
            write_function: *mut c_void,
            controller: *mut c_void,
            widget: *mut *mut c_void,
            features: *const *const lv2_raw::LV2Feature,
        ) -> *mut c_void,
    >,
    cleanup: Option<extern "C" fn(*mut c_void)>,
    port_event: *mut c_void,
    extension_data: *mut c_void,
}

impl ExternalUiSession {
    pub fn new(title: String, info: UiInfo, instance_handle: *mut c_void, bridge: std::sync::Arc<std::sync::Mutex<ParamBridge>>) -> Result<Self> {
        let _ = title;
        unsafe { EXT_CLOSED_FLAG = false; }
        // dlopen binary
        #[link(name = "c")]
        unsafe extern "C" {
            fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
            fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
            fn dlclose(handle: *mut c_void) -> c_int;
        }
        const RTLD_NOW: c_int = 2;
        const RTLD_LOCAL: c_int = 0;
        let lib = unsafe { dlopen(info.binary_path.as_ptr() as *const c_char, RTLD_NOW | RTLD_LOCAL) };
        if lib.is_null() {
            // fetch dlerror
            #[link(name = "c")]
            unsafe extern "C" { fn dlerror() -> *const c_char; }
            let err = unsafe { dlerror() };
            let msg = if err.is_null() { "unknown".to_string() } else { unsafe { std::ffi::CStr::from_ptr(err).to_string_lossy().to_string() } };
            return Err(SpaphError::Plugin(format!("cannot load UI binary: {}", msg)));
        }
        let sym = unsafe { dlsym(lib, b"lv2ui_descriptor\0".as_ptr() as *const c_char) };
        if sym.is_null() {
            unsafe { dlclose(lib); }
            return Err(SpaphError::Plugin("lv2ui_descriptor not found".into()));
        }
        let get_desc: extern "C" fn(u32) -> *const Lv2UiDescriptor = unsafe { std::mem::transmute(sym) };
        let desc = get_desc(0);
        if desc.is_null() {
            unsafe { dlclose(lib); }
            return Err(SpaphError::Plugin("no UI descriptor".into()));
        }

        // features
        let mut feature_ptrs: Vec<*const lv2_raw::LV2Feature> = Vec::new();
        let mut features: Vec<lv2_raw::LV2Feature> = Vec::new();

        // urid:map not strictly needed but pass instance-access
        let ia_uri = CString::new("http://lv2plug.in/ns/ext/instance-access").unwrap();
        let ia_feat = lv2_raw::LV2Feature { uri: ia_uri.as_ptr(), data: instance_handle };
        features.push(ia_feat);

        // external-ui host
        let human_id = CString::new("spaph").unwrap();
        let human_id_ptr = human_id.as_ptr();
        std::mem::forget(human_id);
        let mut host = Box::new(Lv2ExternalUiHost {
            ui_closed: Some(ext_ui_closed),
            plugin_human_id: human_id_ptr,
        });
        let ext_host_uri = CString::new("http://kxstudio.sf.net/ns/lv2ext/external-ui#Host").unwrap();
        let ext_host_feat = lv2_raw::LV2Feature {
            uri: ext_host_uri.as_ptr(),
            data: host.as_mut() as *mut _ as *mut c_void,
        };
        features.push(ext_host_feat);

        for f in &features {
            feature_ptrs.push(f as *const _);
        }
        feature_ptrs.push(std::ptr::null());

        // keep strings alive
        let _ = &ia_uri;
        let _ = &ext_host_uri;

        let bridge_ptr = std::sync::Arc::into_raw(bridge.clone()) as *mut std::sync::Mutex<ParamBridge>;
        let bundle_c = CString::new(info.bundle_path.as_str()).unwrap();
        let plugin_uri_c = CString::new(info.plugin_uri.as_str()).unwrap();

        let mut widget: *mut c_void = std::ptr::null_mut();
        let ui_handle = unsafe {
            ((*desc).instantiate.unwrap())(
                desc,
                plugin_uri_c.as_ptr(),
                bundle_c.as_ptr(),
                suil_write_func as *mut c_void, // write_function
                bridge_ptr as *mut c_void, // controller
                &mut widget,
                feature_ptrs.as_ptr(),
            )
        };
        if ui_handle.is_null() {
            unsafe { dlclose(lib); }
            return Err(SpaphError::Plugin("failed to instantiate external UI".into()));
        }

        let w = widget as *mut Lv2ExternalUiWidget;
        if !w.is_null() {
            if let Some(show) = unsafe { (*w).show } {
                show(w);
            }
        }

        unsafe { EXT_CLOSED_FLAG = false; }

        Ok(Self {
            closed: false,
            widget: w,
            _host: host,
            _lib: lib,
            cleanup: unsafe { (*desc).cleanup },
            ui_handle,
        })
    }
}

impl EditorSession for ExternalUiSession {
    fn tick(&mut self) -> bool {
        if self.closed {
            return false;
        }
        if unsafe { EXT_CLOSED_FLAG } {
            self.closed = true;
            return false;
        }
        if !self.widget.is_null() {
            if let Some(run) = unsafe { (*self.widget).run } {
                run(self.widget);
            }
        }
        !self.closed
    }
    fn close(self: Box<Self>) {
        if !self.widget.is_null() {
            if let Some(hide) = unsafe { (*self.widget).hide } {
                hide(self.widget);
            }
        }
        if let Some(cleanup) = self.cleanup {
            cleanup(self.ui_handle);
        }
        let _ = self._lib; // intentionally not dlclose'd
    }
}

extern "C" fn suil_write_func(
    controller: *mut c_void,
    port_index: u32,
    buffer_size: u32,
    protocol: u32,
    buffer: *const c_void,
) {
    if controller.is_null() || buffer.is_null() {
        return;
    }
    let mutex = controller as *const std::sync::Mutex<ParamBridge>;
    if let Ok(mut b) = unsafe { &*mutex }.lock() {
        let val = if protocol == 0 && buffer_size >= 4 {
            unsafe { *(buffer as *const f32) }
        } else {
            0.0
        };
        b.pending.push((port_index, val));
    }
}

pub struct Lv2EditorSession {
    display: *mut c_void,
    window: c_ulong,
    wm_delete: c_ulong,
    suil_instance: *mut c_void,
    suil_host: *mut c_void,
    idle_iface: *const Lv2UiIdleInterface,
    ui_handle: *mut c_void,
    closed: bool,
    // keep data alive
    _features: Vec<lv2_raw::LV2Feature>,
    _feature_ptrs: Vec<*const lv2_raw::LV2Feature>,
    _parent_box: *mut c_ulong,
    _urid_map_ptr: *mut lv2_raw::LV2UridMap,
    _strings: Vec<CString>,
    _bridge: std::sync::Arc<std::sync::Mutex<ParamBridge>>,
    _bridge_ptr: *mut std::sync::Mutex<ParamBridge>,
}

unsafe impl Send for Lv2EditorSession {}

impl Lv2EditorSession {
    pub fn new(
        title: String,
        info: UiInfo,
        instance_handle: *mut c_void,
        urid_map_ptr: *mut lv2_raw::LV2UridMap,
        bridge: std::sync::Arc<std::sync::Mutex<ParamBridge>>,
    ) -> Result<Self> {
        // suil init
        let mut argc: c_int = 0;
        let mut argv: *mut *mut c_char = std::ptr::null_mut();
        unsafe { suil_init(&mut argc, &mut argv, 0) };

        // X11 display + window
        let display = unsafe { XOpenDisplay(std::ptr::null()) };
        if display.is_null() {
            return Err(SpaphError::Plugin("cannot open X display".into()));
        }
        let screen = unsafe { XDefaultScreen(display) };
        let root = unsafe { XRootWindow(display, screen) };
        let black = unsafe { XBlackPixel(display, screen) };
        let white = unsafe { XWhitePixel(display, screen) };
        let window = unsafe {
            XCreateSimpleWindow(display, root, 100, 100, 900, 600, 1, black, white)
        };
        let ctitle = CString::new(title).unwrap();
        unsafe { XStoreName(display, window, ctitle.as_ptr()) };

        let wm_delete = unsafe { XInternAtom(display, b"WM_DELETE_WINDOW\0".as_ptr() as *const c_char, 0) };
        unsafe { XSetWMProtocols(display, window, &wm_delete as *const _ as *mut _, 1) };

        unsafe { XSelectInput(display, window, EXPOSURE_MASK | STRUCTURE_NOTIFY_MASK) };
        unsafe { XMapWindow(display, window) };

        let bridge_for_controller = bridge.clone();
        let bridge_ptr = std::sync::Arc::into_raw(bridge_for_controller) as *mut std::sync::Mutex<ParamBridge>;

        // features
        let mut strings = Vec::new();
        let mut features = Vec::new();

        let uri_map = CString::new("http://lv2plug.in/ns/ext/urid#map").unwrap();
        strings.push(uri_map.clone());
        let urid_feature = lv2_raw::LV2Feature {
            uri: uri_map.as_ptr(),
            data: urid_map_ptr as *mut c_void,
        };
        features.push(urid_feature);

        let ia_uri = CString::new("http://lv2plug.in/ns/ext/instance-access").unwrap();
        strings.push(ia_uri.clone());
        let ia_feature = lv2_raw::LV2Feature {
            uri: ia_uri.as_ptr(),
            data: instance_handle,
        };
        features.push(ia_feature);

        let parent_uri = CString::new("http://lv2plug.in/ns/extensions/ui#parent").unwrap();
        strings.push(parent_uri.clone());
        let parent_feature = lv2_raw::LV2Feature {
            uri: parent_uri.as_ptr(),
            data: window as *mut c_void,
        };
        features.push(parent_feature);

        // null terminator entry handled by feature_ptrs
        let mut feature_ptrs: Vec<*const lv2_raw::LV2Feature> = features.iter().map(|f| f as *const _).collect();
        feature_ptrs.push(std::ptr::null());

        // suil host (no-op callbacks for P1)
        let suil_host = unsafe {
            suil_host_new(Some(suil_write_func), None, None, None)
        };

        let container_uri = CString::new("http://lv2plug.in/ns/extensions/ui#X11UI").unwrap();
        strings.push(container_uri.clone());
        let plugin_uri_c = CString::new(info.plugin_uri.as_str()).unwrap();
        strings.push(plugin_uri_c.clone());
        let ui_uri_c = CString::new(info.ui_uri.as_str()).unwrap();
        strings.push(ui_uri_c.clone());
        let ui_type_c = CString::new(info.ui_type_uri.as_str()).unwrap();
        strings.push(ui_type_c.clone());
        let bundle_c = CString::new(info.bundle_path.as_str()).unwrap();
        strings.push(bundle_c.clone());
        let binary_c = CString::new(info.binary_path.as_str()).unwrap();
        strings.push(binary_c.clone());

        let suil_instance = unsafe {
            suil_instance_new(
                suil_host,
                bridge_ptr as *mut c_void,
                container_uri.as_ptr(),
                plugin_uri_c.as_ptr(),
                ui_uri_c.as_ptr(),
                ui_type_c.as_ptr(),
                bundle_c.as_ptr(),
                binary_c.as_ptr(),
                feature_ptrs.as_ptr(),
            )
        };
        if suil_instance.is_null() {
            unsafe {
                XDestroyWindow(display, window);
                XCloseDisplay(display);
            }
            return Err(SpaphError::Plugin("failed to instantiate LV2 UI".into()));
        }

        let widget = unsafe { suil_instance_get_widget(suil_instance) } as c_ulong;
        // reparent widget into our window if different
        if widget != 0 && widget != window {
            // XReparentWindow
            #[link(name = "X11")]
            unsafe extern "C" {
                fn XReparentWindow(display: *mut c_void, w: c_ulong, parent: c_ulong, x: c_int, y: c_int);
                fn XResizeWindow(display: *mut c_void, w: c_ulong, width: c_uint, height: c_uint);
            }
            unsafe {
                XReparentWindow(display, widget, window, 0, 0);
                XResizeWindow(display, widget, 900, 600);
            }
        }

        if let Ok(mut b) = bridge.lock() {
            b.suil_instance = suil_instance;
        }
        let ui_handle = unsafe { suil_instance_get_handle(suil_instance) };

        let idle_iface = unsafe {
            let ptr = suil_instance_extension_data(suil_instance, b"http://lv2plug.in/ns/extensions/ui#idleInterface\0".as_ptr() as *const c_char);
            ptr as *const Lv2UiIdleInterface
        };

        unsafe { XFlush(display) };

        Ok(Self {
            display,
            window,
            wm_delete,
            suil_instance,
            suil_host,
            idle_iface,
            ui_handle,
            closed: false,
            _features: features,
            _feature_ptrs: feature_ptrs,
            _parent_box: std::ptr::null_mut(),
            _urid_map_ptr: urid_map_ptr,
            _strings: strings,
            _bridge: bridge,
            _bridge_ptr: bridge_ptr,
        })
    }
}

impl EditorSession for Lv2EditorSession {
    fn tick(&mut self) -> bool {
        if self.closed {
            return false;
        }
        // pump X events
        unsafe {
            while XPending(self.display) > 0 {
                let mut buf = [0u8; 192];
                XNextEvent(self.display, buf.as_mut_ptr() as *mut c_void);
                // check client message
                let view = &*(buf.as_ptr() as *const ClientMsgView);
                if view.type_ == CLIENT_MESSAGE && view.data0 == self.wm_delete as c_long {
                    self.closed = true;
                    break;
                }
            }
        }
        if !self.closed {
            if !self.idle_iface.is_null() {
                if let Some(idle) = unsafe { (*self.idle_iface).idle } {
                    let _ = idle(self.ui_handle);
                }
            }
            unsafe { XFlush(self.display) };
        }
        !self.closed
    }
    fn close(self: Box<Self>) {
        if let Ok(mut b) = self._bridge.lock() {
            b.suil_instance = std::ptr::null_mut();
        }
        unsafe {
            if !self.suil_instance.is_null() {
                suil_instance_free(self.suil_instance);
            }
            if !self.suil_host.is_null() {
                suil_host_free(self.suil_host);
            }
            XDestroyWindow(self.display, self.window);
            XCloseDisplay(self.display);
        }
        if !self._parent_box.is_null() {
            unsafe { let _ = Box::from_raw(self._parent_box); }
        }
    }
}

#[repr(C)]
struct ClientMsgView {
    type_: i32,
    _p1: i32,
    serial: c_ulong,
    send_event: i32,
    _p2: i32,
    display: *mut c_void,
    window: c_ulong,
    message_type: c_ulong,
    format: i32,
    _p3: i32,
    data0: c_long,
}