//! Load `TXmlConnector.dll` from a path on the user's machine. The binary is
//! never stored in this repository.

use desk_core::{ApiError, ErrorCode};

#[cfg(not(windows))]
use crate::transport::TransaqTransport;

pub const DLL_ENV: &str = "TRANSAQ_CONNECTOR_DLL";

pub fn unavailable_os() -> ApiError {
    ApiError::new(ErrorCode::AdapterUnavailable, "недоступен на этой ОС")
        .with_detail("brokerId", "transaq")
        .with_detail("os", std::env::consts::OS)
}

pub fn missing_dll(path: &str) -> ApiError {
    ApiError::new(
        ErrorCode::AdapterUnavailable,
        "TXmlConnector.dll не найден. Укажите путь к библиотеке с машины пользователя.",
    )
    .with_detail("brokerId", "transaq")
    .with_detail("dllPath", path)
}

#[cfg(not(windows))]
pub fn open_dll(_path: &str) -> Result<Box<dyn TransaqTransport>, ApiError> {
    Err(unavailable_os())
}

#[cfg(windows)]
mod win {
    use std::collections::VecDeque;
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;
    use std::path::Path;
    use std::sync::Mutex;

    use desk_core::{ApiError, ErrorCode};

    use super::missing_dll;
    use crate::transport::TransaqTransport;

    static EVENTS: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
    static COMMAND: Mutex<()> = Mutex::new(());

    type InitializeFn = unsafe extern "system" fn(*const c_char, i32) -> *const c_char;
    type UninitializeFn = unsafe extern "system" fn() -> bool;
    type SetCallbackFn = unsafe extern "system" fn(Callback) -> bool;
    type SendCommandFn = unsafe extern "system" fn(*const c_char) -> *const c_char;
    type FreeMemoryFn = unsafe extern "system" fn(*const c_char) -> bool;
    type Callback = unsafe extern "system" fn(*const c_char) -> bool;

    unsafe extern "system" fn on_data(ptr: *const c_char) -> bool {
        if ptr.is_null() {
            return true;
        }
        let text = CStr::from_ptr(ptr).to_string_lossy().into_owned();
        EVENTS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push_back(text);
        true
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(name: *const u16) -> *mut std::ffi::c_void;
        fn GetProcAddress(
            module: *mut std::ffi::c_void,
            name: *const c_char,
        ) -> *mut std::ffi::c_void;
        fn FreeLibrary(module: *mut std::ffi::c_void) -> i32;
    }

    fn wide(path: &str) -> Vec<u16> {
        path.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn symbol(
        module: *mut std::ffi::c_void,
        name: &str,
    ) -> Result<*mut std::ffi::c_void, ApiError> {
        let c = CString::new(name).unwrap();
        let ptr = unsafe { GetProcAddress(module, c.as_ptr()) };
        if ptr.is_null() {
            Err(ApiError::new(
                ErrorCode::AdapterUnavailable,
                format!("В TXmlConnector.dll нет функции {name}."),
            ))
        } else {
            Ok(ptr)
        }
    }

    fn take_c_string(free: FreeMemoryFn, ptr: *const c_char) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let text = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe {
            free(ptr);
        }
        text
    }

    pub struct DllTransport {
        module: *mut std::ffi::c_void,
        send: SendCommandFn,
        free: FreeMemoryFn,
        uninit: UninitializeFn,
    }

    unsafe impl Send for DllTransport {}

    impl DllTransport {
        pub fn open(path: &str) -> Result<Self, ApiError> {
            if !Path::new(path).is_file() {
                return Err(missing_dll(path));
            }
            let module = unsafe { LoadLibraryW(wide(path).as_ptr()) };
            if module.is_null() {
                return Err(missing_dll(path));
            }
            let initialize: InitializeFn =
                unsafe { std::mem::transmute(symbol(module, "Initialize")?) };
            let set_callback: SetCallbackFn =
                unsafe { std::mem::transmute(symbol(module, "SetCallback")?) };
            let send: SendCommandFn =
                unsafe { std::mem::transmute(symbol(module, "SendCommand")?) };
            let free: FreeMemoryFn = unsafe { std::mem::transmute(symbol(module, "FreeMemory")?) };
            let uninit: UninitializeFn =
                unsafe { std::mem::transmute(symbol(module, "UnInitialize")?) };

            let log_dir = std::env::temp_dir().join("tradingdesk-transaq");
            let _ = std::fs::create_dir_all(&log_dir);
            let log = CString::new(log_dir.to_string_lossy().as_bytes()).map_err(|_| {
                ApiError::new(ErrorCode::Internal, "Некорректный путь журнала TRANSAQ.")
            })?;
            let init_err = unsafe { initialize(log.as_ptr(), 2) };
            let init_text = take_c_string(free, init_err);
            if !init_text.trim().is_empty() {
                unsafe {
                    FreeLibrary(module);
                }
                return Err(ApiError::new(
                    ErrorCode::Unavailable,
                    format!("TRANSAQ Initialize: {init_text}"),
                ));
            }
            if !unsafe { set_callback(on_data) } {
                unsafe {
                    uninit();
                    FreeLibrary(module);
                }
                return Err(ApiError::new(
                    ErrorCode::Unavailable,
                    "TRANSAQ не принял callback.",
                ));
            }
            Ok(Self {
                module,
                send,
                free,
                uninit,
            })
        }
    }

    impl TransaqTransport for DllTransport {
        fn send_command(&mut self, xml: &str) -> Result<String, ApiError> {
            let _guard = COMMAND.lock().unwrap_or_else(|p| p.into_inner());
            let payload = CString::new(xml).map_err(|_| {
                ApiError::new(ErrorCode::InvalidArgument, "Команда TRANSAQ содержит NUL.")
            })?;
            let reply = unsafe { (self.send)(payload.as_ptr()) };
            Ok(take_c_string(self.free, reply))
        }

        fn poll_events(&mut self) -> Vec<String> {
            EVENTS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .drain(..)
                .collect()
        }
    }

    impl Drop for DllTransport {
        fn drop(&mut self) {
            let bye = CString::new("<command id=\"disconnect\"/>").unwrap();
            let reply = unsafe { (self.send)(bye.as_ptr()) };
            let _ = take_c_string(self.free, reply);
            unsafe {
                (self.uninit)();
                FreeLibrary(self.module);
            }
        }
    }

    pub fn open_dll(path: &str) -> Result<Box<dyn TransaqTransport>, ApiError> {
        Ok(Box::new(DllTransport::open(path)?))
    }
}

#[cfg(windows)]
pub use win::open_dll;
