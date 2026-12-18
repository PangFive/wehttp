//! ReqScope Mobile core engine: runtime lifecycle, CA management, proxy listener,
//! Android TUN netstack, rules engine, and exchange store.

pub mod certs;
pub mod jni_bridge;
pub mod model;
pub mod proxy;
pub mod tun;

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

use tokio::sync::watch;
use tokio::task::JoinHandle;

use crate::model::Shared;

static ENGINE: OnceLock<Engine> = OnceLock::new();

pub struct Engine {
    rt: tokio::runtime::Runtime,
    state: Mutex<Option<EngineState>>,
}

struct EngineState {
    data_dir: PathBuf,
    shared: Arc<Shared>,
    proxy_stop: Option<watch::Sender<bool>>,
    proxy_task: Option<JoinHandle<()>>,
    tun_stop: Option<watch::Sender<bool>>,
    tun_task: Option<JoinHandle<()>>,
}

impl Engine {
    fn global() -> Result<&'static Engine, String> {
        if let Some(e) = ENGINE.get() {
            return Ok(e);
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("reqscope-core")
            .build()
            .map_err(|e| format!("creating tokio runtime: {e}"))?;
        let _ = ENGINE.set(Engine {
            rt,
            state: Mutex::new(None),
        });
        ENGINE
            .get()
            .ok_or_else(|| "failed to store global engine".into())
    }

    pub fn init(&self, data_dir: &str) -> Result<(), String> {
        let dir = PathBuf::from(data_dir);
        let mut guard = self.state.lock().unwrap();
        if let Some(st) = guard.as_ref() {
            if st.data_dir == dir {
                return Ok(());
            }
        }
        let shared = Arc::new(Shared::new(&dir)?);
        *guard = Some(EngineState {
            data_dir: dir,
            shared,
            proxy_stop: None,
            proxy_task: None,
            tun_stop: None,
            tun_task: None,
        });
        Ok(())
    }

    fn with_shared<R>(&self, f: impl FnOnce(&Arc<Shared>) -> R) -> Result<R, String> {
        let guard = self.state.lock().unwrap();
        let st = guard
            .as_ref()
            .ok_or_else(|| "core not initialized; call init(dataDir) first".to_string())?;
        Ok(f(&st.shared))
    }

    pub fn start_proxy(&self, port: u16) -> Result<u16, String> {
        let (shared, prev_stop, prev_task) = {
            let mut guard = self.state.lock().unwrap();
            let st = guard
                .as_mut()
                .ok_or_else(|| "core not initialized".to_string())?;
            (
                st.shared.clone(),
                st.proxy_stop.take(),
                st.proxy_task.take(),
            )
        };
        stop_task(&self.rt, prev_stop, prev_task);

        let (tx, rx) = watch::channel(false);
        let (actual_port, handle) = self
            .rt
            .block_on(crate::proxy::start_listener(shared, port, rx))?;

        let mut guard = self.state.lock().unwrap();
        if let Some(st) = guard.as_mut() {
            st.proxy_stop = Some(tx);
            st.proxy_task = Some(handle);
        }
        Ok(actual_port)
    }

    pub fn start_tun(&self, fd: i32) -> Result<(), String> {
        let (shared, prev_stop, prev_task) = {
            let mut guard = self.state.lock().unwrap();
            let st = guard
                .as_mut()
                .ok_or_else(|| "core not initialized".to_string())?;
            (st.shared.clone(), st.tun_stop.take(), st.tun_task.take())
        };
        stop_task(&self.rt, prev_stop, prev_task);

        let (tx, rx) = watch::channel(false);
        let handle = self
            .rt
            .block_on(crate::tun::start_tun(shared, fd, rx))?;

        let mut guard = self.state.lock().unwrap();
        if let Some(st) = guard.as_mut() {
            st.tun_stop = Some(tx);
            st.tun_task = Some(handle);
        }
        Ok(())
    }

    pub fn stop(&self) -> Result<(), String> {
        let (shared, p_stop, p_task, t_stop, t_task) = {
            let mut guard = self.state.lock().unwrap();
            let Some(st) = guard.as_mut() else {
                return Ok(());
            };
            (
                st.shared.clone(),
                st.proxy_stop.take(),
                st.proxy_task.take(),
                st.tun_stop.take(),
                st.tun_task.take(),
            )
        };
        stop_task(&self.rt, t_stop, t_task);
        stop_task(&self.rt, p_stop, p_task);
        shared.tun_running.store(false, Ordering::Relaxed);
        shared.proxy_running.store(false, Ordering::Relaxed);
        shared.proxy_port.store(0, Ordering::Relaxed);
        Ok(())
    }

    pub fn ca_cert_pem(&self) -> Result<String, String> {
        self.with_shared(|sh| {
            sh.ca
                .read()
                .unwrap()
                .as_ref()
                .map(|c| c.cert_pem.clone())
                .map_err(|e| e.clone())
        })?
    }

    pub fn ca_cert_der(&self) -> Result<Vec<u8>, String> {
        self.with_shared(|sh| {
            sh.ca
                .read()
                .unwrap()
                .as_ref()
                .map(|c| c.cert_der.as_ref().to_vec())
                .map_err(|e| e.clone())
        })?
    }

    pub fn poll_events(&self, since_id: u64) -> Result<String, String> {
        self.with_shared(|sh| sh.poll_events_json(since_id))
    }

    pub fn get_exchange(&self, id: u64) -> Result<String, String> {
        self.with_shared(|sh| sh.get_exchange_json(id))
    }

    pub fn set_rules(&self, json: &str) -> Result<(), String> {
        self.with_shared(|sh| sh.set_rules_json(json))?
    }

    pub fn get_rules(&self) -> Result<String, String> {
        self.with_shared(|sh| sh.get_rules_json())
    }

    pub fn set_passthrough(&self, json: &str) -> Result<(), String> {
        self.with_shared(|sh| sh.set_passthrough_config_json(json))?
    }

    pub fn get_passthrough(&self) -> Result<String, String> {
        self.with_shared(|sh| sh.get_passthrough_config_json())
    }

    pub fn set_location_override(&self, json: &str) -> Result<(), String> {
        self.with_shared(|sh| sh.set_location_override_json(json))?
    }

    pub fn get_location_override(&self) -> Result<String, String> {
        self.with_shared(|sh| sh.get_location_override_json())
    }

    pub fn clear(&self) -> Result<(), String> {
        self.with_shared(|sh| sh.clear_exchanges())
    }

    pub fn stats(&self) -> Result<String, String> {
        self.with_shared(|sh| sh.stats_json())
    }
}

fn stop_task(
    rt: &tokio::runtime::Runtime,
    stop_tx: Option<watch::Sender<bool>>,
    task: Option<JoinHandle<()>>,
) {
    if let Some(tx) = stop_tx {
        let _ = tx.send(true);
    }
    if let Some(handle) = task {
        let _ = rt.block_on(async move {
            let mut h = handle;
            tokio::select! {
                _ = &mut h => {}
                _ = tokio::time::sleep(std::time::Duration::from_millis(500)) => {
                    h.abort();
                    let _ = h.await;
                }
            }
        });
    }
}

// Public convenience wrappers for the JNI bridge & integration tests

pub fn core_init(data_dir: &str) -> Result<(), String> {
    Engine::global()?.init(data_dir)
}

pub fn core_start_proxy(port: u16) -> Result<u16, String> {
    Engine::global()?.start_proxy(port)
}

pub fn core_start_tun(fd: i32) -> Result<(), String> {
    Engine::global()?.start_tun(fd)
}

pub fn core_stop() -> Result<(), String> {
    Engine::global()?.stop()
}

pub fn core_ca_cert_pem() -> Result<String, String> {
    Engine::global()?.ca_cert_pem()
}

pub fn core_ca_cert_der() -> Result<Vec<u8>, String> {
    Engine::global()?.ca_cert_der()
}

pub fn core_poll_events(since_id: u64) -> Result<String, String> {
    Engine::global()?.poll_events(since_id)
}

pub fn core_get_exchange(id: u64) -> Result<String, String> {
    Engine::global()?.get_exchange(id)
}

pub fn core_set_rules(json: &str) -> Result<(), String> {
    Engine::global()?.set_rules(json)
}

pub fn core_get_rules() -> Result<String, String> {
    Engine::global()?.get_rules()
}

pub fn core_set_passthrough(json: &str) -> Result<(), String> {
    Engine::global()?.set_passthrough(json)
}

pub fn core_get_passthrough() -> Result<String, String> {
    Engine::global()?.get_passthrough()
}

pub fn core_set_location_override(json: &str) -> Result<(), String> {
    Engine::global()?.set_location_override(json)
}

pub fn core_get_location_override() -> Result<String, String> {
    Engine::global()?.get_location_override()
}

pub fn core_clear() -> Result<(), String> {
    Engine::global()?.clear()
}

pub fn core_stats() -> Result<String, String> {
    Engine::global()?.stats()
}
