//! Load `TRANS2QUIK.DLL` from the user's QUIK installation. Not shipped here.

use desk_core::{ApiError, ErrorCode};

#[cfg(not(windows))]
use crate::transport::QuikTransport;

pub const DLL_ENV: &str = "QUIK_TRANS2QUIK_DLL";
pub const DIR_ENV: &str = "QUIK_DIR";

pub fn unavailable_os() -> ApiError {
    ApiError::new(ErrorCode::AdapterUnavailable, "недоступен на этой ОС")
        .with_detail("brokerId", "quik")
        .with_detail("os", std::env::consts::OS)
}

pub fn missing_dll(path: &str) -> ApiError {
    ApiError::new(
        ErrorCode::AdapterUnavailable,
        "TRANS2QUIK.DLL не найден. Укажите путь к библиотеке из установленного QUIK.",
    )
    .with_detail("brokerId", "quik")
    .with_detail("dllPath", path)
}

#[cfg(not(windows))]
pub fn open_dll(_dll: &str, _quik_dir: &str) -> Result<Box<dyn QuikTransport>, ApiError> {
    Err(unavailable_os())
}

#[cfg(windows)]
mod win {
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;
    use std::path::Path;
    use std::sync::Mutex;

    use desk_core::{
        ApiError, Candle, CandleInterval, ErrorCode, Instrument, OrderBookSnapshot, Quote, Side,
    };

    use super::missing_dll;
    use crate::transport::{order_from_callback, QuikOrder, QuikTransport};

    const SUCCESS: i32 = 0;
    static ORDERS: Mutex<Vec<QuikOrder>> = Mutex::new(Vec::new());
    static COMMAND: Mutex<()> = Mutex::new(());

    type ConnectFn = unsafe extern "system" fn(*const c_char, *mut i32, *mut c_char, u32) -> i32;
    type DisconnectFn = unsafe extern "system" fn(*mut i32, *mut c_char, u32) -> i32;
    type SendFn = unsafe extern "system" fn(*const c_char, *mut i32, *mut c_char, u32) -> i32;
    type SubscribeOrdersFn = unsafe extern "system" fn(*const c_char, *const c_char) -> i32;
    type StartOrdersFn = unsafe extern "system" fn(OrderCb);
    type OrderCb = unsafe extern "system" fn(
        i32,
        u32,
        u64,
        *const c_char,
        *const c_char,
        f64,
        i64,
        f64,
        i32,
        i32,
        isize,
    );
    type OrderAccountFn = unsafe extern "system" fn(isize) -> *const c_char;
    type OrderQtyFn = unsafe extern "system" fn(isize) -> i64;

    unsafe extern "system" fn on_order(
        _mode: i32,
        trans_id: u32,
        number: u64,
        class_code: *const c_char,
        sec_code: *const c_char,
        price: f64,
        balance: i64,
        _value: f64,
        is_sell: i32,
        status: i32,
        descriptor: isize,
    ) {
        let class_code = cstr(class_code);
        let sec_code = cstr(sec_code);
        let account = ORDER_ACCOUNT
            .get()
            .map(|f| cstr(unsafe { f(descriptor) }))
            .unwrap_or_default();
        let qty = ORDER_QTY
            .get()
            .map(|f| unsafe { f(descriptor) })
            .unwrap_or(balance);
        let order = order_from_callback(
            number,
            &class_code,
            &sec_code,
            price,
            balance,
            qty,
            is_sell != 0,
            status,
            &account,
            trans_id,
        );
        let mut orders = ORDERS.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(existing) = orders.iter_mut().find(|row| row.order_id == order.order_id) {
            *existing = order;
        } else {
            orders.push(order);
        }
    }

    static ORDER_ACCOUNT: std::sync::OnceLock<OrderAccountFn> = std::sync::OnceLock::new();
    static ORDER_QTY: std::sync::OnceLock<OrderQtyFn> = std::sync::OnceLock::new();

    fn cstr(ptr: *const c_char) -> String {
        if ptr.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(ptr) }
                .to_string_lossy()
                .into_owned()
        }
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
                format!("В TRANS2QUIK.DLL нет функции {name}."),
            ))
        } else {
            Ok(ptr)
        }
    }

    struct DllQuik {
        module: *mut std::ffi::c_void,
        disconnect: DisconnectFn,
        send: SendFn,
        next_trans: u32,
    }

    unsafe impl Send for DllQuik {}

    impl DllQuik {
        fn open(dll: &str, quik_dir: &str) -> Result<Self, ApiError> {
            if !Path::new(dll).is_file() {
                return Err(missing_dll(dll));
            }
            let module = unsafe { LoadLibraryW(wide(dll).as_ptr()) };
            if module.is_null() {
                return Err(missing_dll(dll));
            }
            let connect: ConnectFn =
                unsafe { std::mem::transmute(symbol(module, "TRANS2QUIK_CONNECT")?) };
            let disconnect: DisconnectFn =
                unsafe { std::mem::transmute(symbol(module, "TRANS2QUIK_DISCONNECT")?) };
            let send: SendFn = unsafe {
                std::mem::transmute(symbol(module, "TRANS2QUIK_SEND_ASYNC_TRANSACTION")?)
            };
            let subscribe: SubscribeOrdersFn =
                unsafe { std::mem::transmute(symbol(module, "TRANS2QUIK_SUBSCRIBE_ORDERS")?) };
            let start: StartOrdersFn =
                unsafe { std::mem::transmute(symbol(module, "TRANS2QUIK_START_ORDERS")?) };
            if let Ok(ptr) = symbol(module, "TRANS2QUIK_ORDER_ACCOUNT") {
                let _ = ORDER_ACCOUNT.set(unsafe { std::mem::transmute(ptr) });
            }
            if let Ok(ptr) = symbol(module, "TRANS2QUIK_ORDER_QTY") {
                let _ = ORDER_QTY.set(unsafe { std::mem::transmute(ptr) });
            }
            let dir = CString::new(quik_dir).map_err(|_| {
                ApiError::new(ErrorCode::InvalidArgument, "Некорректный каталог QUIK.")
            })?;
            let mut ext = 0;
            let mut message = vec![0i8; 256];
            let rc = unsafe { connect(dir.as_ptr(), &mut ext, message.as_mut_ptr(), 256) };
            if rc != SUCCESS {
                unsafe {
                    FreeLibrary(module);
                }
                return Err(ApiError::new(
                    ErrorCode::Unavailable,
                    format!(
                        "QUIK не принял подключение Trans2QUIK (код {rc}). Нужен запущенный терминал и каталог INFO.EXE."
                    ),
                ));
            }
            let empty = CString::new("").unwrap();
            unsafe {
                subscribe(empty.as_ptr(), empty.as_ptr());
                start(on_order);
            }
            Ok(Self {
                module,
                disconnect,
                send,
                next_trans: 1,
            })
        }

        fn send_tx(&mut self, tx: &str) -> Result<(), ApiError> {
            let payload = CString::new(tx).map_err(|_| {
                ApiError::new(ErrorCode::InvalidArgument, "Транзакция QUIK содержит NUL.")
            })?;
            let mut ext = 0;
            let mut message = vec![0i8; 256];
            let rc = unsafe { (self.send)(payload.as_ptr(), &mut ext, message.as_mut_ptr(), 256) };
            if rc != SUCCESS {
                let text = cstr(message.as_ptr());
                return Err(ApiError::new(
                    ErrorCode::Rejected,
                    if text.is_empty() {
                        format!("QUIK отклонил транзакцию (код {rc}).")
                    } else {
                        text
                    },
                ));
            }
            Ok(())
        }

        fn market_unavailable(op: &str) -> ApiError {
            ApiError::new(
                ErrorCode::AdapterUnavailable,
                "Trans2QUIK передаёт заявки. Котировки, стакан и свечи этот канал не отдаёт.",
            )
            .with_detail("operation", op)
            .with_detail("brokerId", "quik")
        }
    }

    impl QuikTransport for DllQuik {
        fn instruments(&mut self) -> Result<Vec<Instrument>, ApiError> {
            Err(Self::market_unavailable("find_instruments"))
        }
        fn quote(&mut self, _ticker: &str, _class_code: &str) -> Result<Quote, ApiError> {
            Err(Self::market_unavailable("get_quote"))
        }
        fn orderbook(
            &mut self,
            _ticker: &str,
            _class_code: &str,
            _depth: i32,
        ) -> Result<OrderBookSnapshot, ApiError> {
            Err(Self::market_unavailable("get_orderbook"))
        }
        fn candles(
            &mut self,
            _ticker: &str,
            _class_code: &str,
            _interval: CandleInterval,
        ) -> Result<Vec<Candle>, ApiError> {
            Err(Self::market_unavailable("get_candles"))
        }
        fn accounts(&mut self) -> Result<Vec<String>, ApiError> {
            let orders = ORDERS.lock().unwrap_or_else(|p| p.into_inner());
            let mut accounts: Vec<String> = orders
                .iter()
                .map(|order| order.account.clone())
                .filter(|account| !account.is_empty())
                .collect();
            accounts.sort();
            accounts.dedup();
            Ok(accounts)
        }
        fn portfolio(
            &mut self,
            _account: &str,
        ) -> Result<(String, Vec<(String, String, String)>), ApiError> {
            Err(Self::market_unavailable("get_portfolio"))
        }
        fn orders(&mut self, account: &str) -> Result<Vec<QuikOrder>, ApiError> {
            Ok(ORDERS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .filter(|order| {
                    account.is_empty() || order.account == account || order.account.is_empty()
                })
                .cloned()
                .collect())
        }
        fn place(
            &mut self,
            account: &str,
            class_code: &str,
            ticker: &str,
            side: Side,
            qty_lots: u32,
            price: &str,
        ) -> Result<String, ApiError> {
            let _guard = COMMAND.lock().unwrap_or_else(|p| p.into_inner());
            self.next_trans += 1;
            let trans_id = self.next_trans;
            let tx = crate::mapping::new_order_transaction(
                trans_id,
                account,
                class_code,
                ticker,
                matches!(side, Side::Buy),
                price,
                qty_lots,
            );
            self.send_tx(&tx)?;
            let start = std::time::Instant::now();
            while start.elapsed() < std::time::Duration::from_millis(1500) {
                if let Some(order) = ORDERS
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .iter()
                    .rev()
                    .find(|order| order.trans_id == trans_id)
                {
                    return Ok(order.order_id.clone());
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(ApiError::new(
                ErrorCode::Unavailable,
                "QUIK не подтвердил номер заявки.",
            ))
        }
        fn cancel(&mut self, order_id: &str) -> Result<(), ApiError> {
            let order = ORDERS
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .find(|order| order.order_id == order_id)
                .cloned()
                .ok_or_else(|| ApiError::new(ErrorCode::NotFound, "Заявка QUIK не найдена."))?;
            self.next_trans += 1;
            let tx = crate::mapping::kill_order_transaction(
                self.next_trans,
                &order.class_code,
                &order.ticker,
                order_id,
            );
            self.send_tx(&tx)
        }
    }

    impl Drop for DllQuik {
        fn drop(&mut self) {
            let mut ext = 0;
            let mut message = vec![0i8; 256];
            unsafe {
                (self.disconnect)(&mut ext, message.as_mut_ptr(), 256);
                FreeLibrary(self.module);
            }
        }
    }

    pub fn open_dll(dll: &str, quik_dir: &str) -> Result<Box<dyn QuikTransport>, ApiError> {
        Ok(Box::new(DllQuik::open(dll, quik_dir)?))
    }
}

#[cfg(windows)]
pub use win::open_dll;
