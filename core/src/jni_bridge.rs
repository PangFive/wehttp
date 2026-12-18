//! JNI exports for `id.reqscope.reqscope_mobile.CoreBridge` per `android_app/CONTRACT.md`.
//!
//! Every entry point uses `EnvUnowned::with_env` (which runs `catch_unwind`) and a
//! non-throwing `ErrorPolicy` so panics and errors never unwind across FFI or throw
//! uncaught Java exceptions—returning negative `jint`s or `{"error":"..."}` JSON instead.

use std::any::Any;
use std::fmt;

use jni::errors::ErrorPolicy;
use jni::objects::{JByteArray, JObject, JString};
use jni::sys::{jint, jlong};
use jni::{Env, EnvUnowned};

#[derive(Debug)]
enum CoreError {
    Jni(jni::errors::Error),
    Core(String),
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CoreError::Jni(e) => write!(f, "{e}"),
            CoreError::Core(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for CoreError {}

impl From<jni::errors::Error> for CoreError {
    fn from(e: jni::errors::Error) -> Self {
        CoreError::Jni(e)
    }
}

impl From<String> for CoreError {
    fn from(s: String) -> Self {
        CoreError::Core(s)
    }
}

fn panic_to_string(payload: Box<dyn Any + Send + 'static>) -> String {
    if let Some(s) = payload.downcast_ref::<String>() {
        return s.clone();
    }
    if let Some(s) = payload.downcast_ref::<&str>() {
        return (*s).to_string();
    }
    "internal panic".to_string()
}

struct NegOnePolicy;

impl ErrorPolicy<jint, CoreError> for NegOnePolicy {
    type Captures<'unowned_env_local: 'native_method, 'native_method> = ();

    fn on_error<'unowned_env_local: 'native_method, 'native_method>(
        _env: &mut Env<'unowned_env_local>,
        _cap: &mut Self::Captures<'unowned_env_local, 'native_method>,
        _err: CoreError,
    ) -> jni::errors::Result<jint> {
        Ok(-1)
    }

    fn on_panic<'unowned_env_local: 'native_method, 'native_method>(
        _env: &mut Env<'unowned_env_local>,
        _cap: &mut Self::Captures<'unowned_env_local, 'native_method>,
        _payload: Box<dyn Any + Send + 'static>,
    ) -> jni::errors::Result<jint> {
        Ok(-1)
    }
}

struct JsonErrorPolicy;

impl<'local> ErrorPolicy<JString<'local>, CoreError> for JsonErrorPolicy {
    type Captures<'unowned_env_local: 'native_method, 'native_method> = ();

    fn on_error<'unowned_env_local: 'native_method, 'native_method>(
        env: &mut Env<'unowned_env_local>,
        _cap: &mut Self::Captures<'unowned_env_local, 'native_method>,
        err: CoreError,
    ) -> jni::errors::Result<JString<'local>> {
        let msg = serde_json::json!({ "error": err.to_string() }).to_string();
        // SAFETY: `'unowned_env_local` is the same top JNI frame lifetime `'local` on the native call.
        let s = JString::from_str(env, msg)?;
        Ok(unsafe { std::mem::transmute::<JString<'unowned_env_local>, JString<'local>>(s) })
    }

    fn on_panic<'unowned_env_local: 'native_method, 'native_method>(
        env: &mut Env<'unowned_env_local>,
        _cap: &mut Self::Captures<'unowned_env_local, 'native_method>,
        payload: Box<dyn Any + Send + 'static>,
    ) -> jni::errors::Result<JString<'local>> {
        let msg = serde_json::json!({ "error": panic_to_string(payload) }).to_string();
        let s = JString::from_str(env, msg)?;
        Ok(unsafe { std::mem::transmute::<JString<'unowned_env_local>, JString<'local>>(s) })
    }
}

struct EmptyBytesPolicy;

impl<'local> ErrorPolicy<JByteArray<'local>, CoreError> for EmptyBytesPolicy {
    type Captures<'unowned_env_local: 'native_method, 'native_method> = ();

    fn on_error<'unowned_env_local: 'native_method, 'native_method>(
        env: &mut Env<'unowned_env_local>,
        _cap: &mut Self::Captures<'unowned_env_local, 'native_method>,
        _err: CoreError,
    ) -> jni::errors::Result<JByteArray<'local>> {
        let arr = env.byte_array_from_slice(&[])?;
        Ok(unsafe { std::mem::transmute::<JByteArray<'unowned_env_local>, JByteArray<'local>>(arr) })
    }

    fn on_panic<'unowned_env_local: 'native_method, 'native_method>(
        env: &mut Env<'unowned_env_local>,
        _cap: &mut Self::Captures<'unowned_env_local, 'native_method>,
        _payload: Box<dyn Any + Send + 'static>,
    ) -> jni::errors::Result<JByteArray<'local>> {
        let arr = env.byte_array_from_slice(&[])?;
        Ok(unsafe { std::mem::transmute::<JByteArray<'unowned_env_local>, JByteArray<'local>>(arr) })
    }
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_init<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    data_dir: JString<'local>,
) -> jint {
    unowned_env
        .with_env(|env| -> Result<jint, CoreError> {
            let dir = data_dir.try_to_string(env)?;
            crate::core_init(&dir).map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_startProxy<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    port: jint,
) -> jint {
    unowned_env
        .with_env(|_env| -> Result<jint, CoreError> {
            let p = u16::try_from(port).map_err(|_| CoreError::Core("invalid port".into()))?;
            crate::core_start_proxy(p).map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_startTun<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    fd: jint,
) -> jint {
    unowned_env
        .with_env(|_env| -> Result<jint, CoreError> {
            if fd < 0 {
                return Err(CoreError::Core("invalid fd".into()));
            }
            crate::core_start_tun(fd).map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_stop<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> jint {
    unowned_env
        .with_env(|_env| -> Result<jint, CoreError> {
            crate::core_stop().map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_caCertPem<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> Result<JString<'local>, CoreError> {
            let pem = crate::core_ca_cert_pem().map_err(CoreError::Core)?;
            Ok(JString::from_str(env, pem)?)
        })
        .resolve::<JsonErrorPolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_caCertDer<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> JByteArray<'local> {
    unowned_env
        .with_env(|env| -> Result<JByteArray<'local>, CoreError> {
            let der = crate::core_ca_cert_der().map_err(CoreError::Core)?;
            Ok(env.byte_array_from_slice(&der)?)
        })
        .resolve::<EmptyBytesPolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_pollEvents<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    since_id: jlong,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> Result<JString<'local>, CoreError> {
            let since = u64::try_from(since_id.max(0)).unwrap_or(0);
            let json = crate::core_poll_events(since).map_err(CoreError::Core)?;
            Ok(JString::from_str(env, json)?)
        })
        .resolve::<JsonErrorPolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_getExchange<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    id: jlong,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> Result<JString<'local>, CoreError> {
            if id <= 0 {
                return Err(CoreError::Core("invalid exchange id".into()));
            }
            let json = crate::core_get_exchange(id as u64).map_err(CoreError::Core)?;
            Ok(JString::from_str(env, json)?)
        })
        .resolve::<JsonErrorPolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_setRules<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    json: JString<'local>,
) -> jint {
    unowned_env
        .with_env(|env| -> Result<jint, CoreError> {
            let s = json.try_to_string(env)?;
            crate::core_set_rules(&s).map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_getRules<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> Result<JString<'local>, CoreError> {
            let json = crate::core_get_rules().map_err(CoreError::Core)?;
            Ok(JString::from_str(env, json)?)
        })
        .resolve::<JsonErrorPolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_clear<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> jint {
    unowned_env
        .with_env(|_env| -> Result<jint, CoreError> {
            crate::core_clear().map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_stats<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> Result<JString<'local>, CoreError> {
            let json = crate::core_stats().map_err(CoreError::Core)?;
            Ok(JString::from_str(env, json)?)
        })
        .resolve::<JsonErrorPolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_setPassthrough<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    json: JString<'local>,
) -> jint {
    unowned_env
        .with_env(|env| -> Result<jint, CoreError> {
            let s = json.try_to_string(env)?;
            crate::core_set_passthrough(&s).map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_getPassthrough<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> Result<JString<'local>, CoreError> {
            let json = crate::core_get_passthrough().map_err(CoreError::Core)?;
            Ok(JString::from_str(env, json)?)
        })
        .resolve::<JsonErrorPolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_setLocationOverride<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
    json: JString<'local>,
) -> jint {
    unowned_env
        .with_env(|env| -> Result<jint, CoreError> {
            let s = json.try_to_string(env)?;
            crate::core_set_location_override(&s).map_err(CoreError::Core)?;
            Ok(0)
        })
        .resolve::<NegOnePolicy>()
}

#[no_mangle]
pub extern "system" fn Java_id_reqscope_reqscope_1mobile_CoreBridge_getLocationOverride<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class_or_obj: JObject<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> Result<JString<'local>, CoreError> {
            let json = crate::core_get_location_override().map_err(CoreError::Core)?;
            Ok(JString::from_str(env, json)?)
        })
        .resolve::<JsonErrorPolicy>()
}
