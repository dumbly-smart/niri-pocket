//! The functions behind Kotlin's `Core` object.

use std::{
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};

use jni::{
    EnvUnowned,
    errors::LogErrorAndDefault,
    jni_mangle,
    objects::{JObject, JString},
    sys::{jfloat, jint, jlong},
};
use ndk::native_window::NativeWindow;

use crate::{core::Core, decoder::Decoder, gestures::Phase};

struct App {
    core: Core,
    decoder: Arc<Decoder>,
}

static APP: OnceLock<App> = OnceLock::new();

/// Must come first. Later calls, after the activity is recreated, do nothing.
#[jni_mangle("io.github.dumblysmart.niripocket.Core")]
pub fn start<'l>(
    mut env: EnvUnowned<'l>,
    _this: JObject<'l>,
    data_dir: JString<'l>,
    device_name: JString<'l>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        android_logger::init_once(
            android_logger::Config::default()
                .with_max_level(log::LevelFilter::Info)
                .with_tag("niri-pocket"),
        );
        let (dir, name) = (data_dir.try_to_string(env)?, device_name.try_to_string(env)?);
        APP.get_or_init(|| {
            let decoder = Arc::new(Decoder::start().expect("could not start a thread"));
            let core = Core::new(Path::new(&dir), &name, decoder.clone())
                .expect("could not open the app's data");
            App { core, decoder }
        });
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

/// The next event as JSON, or null when none came for a while.
#[jni_mangle("io.github.dumblysmart.niripocket.Core")]
pub fn next_event<'l>(mut env: EnvUnowned<'l>, _this: JObject<'l>) -> JString<'l> {
    env.with_env(|env| -> jni::errors::Result<JString<'l>> {
        let event = APP.get().and_then(|a| a.core.next_event(Duration::from_secs(1)));
        match event.map(|e| serde_json::to_string(&e)) {
            Some(Ok(json)) => env.new_string(json),
            Some(Err(e)) => {
                log::error!("could not encode an event: {e}");
                Ok(JString::default())
            }
            None => Ok(JString::default()),
        }
    })
    .resolve::<LogErrorAndDefault>()
}

#[jni_mangle("io.github.dumblysmart.niripocket.Core")]
pub fn command<'l>(mut env: EnvUnowned<'l>, _this: JObject<'l>, json: JString<'l>) {
    env.with_env(|env| -> jni::errors::Result<()> {
        // The text may hold what is being typed, so errors must not quote it.
        match (APP.get(), serde_json::from_str(&json.try_to_string(env)?)) {
            (Some(app), Ok(command)) => app.core.command(command),
            (_, Err(e)) => log::error!("bad command at column {}", e.column()),
            (None, _) => log::error!("command before start"),
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}

/// Phases: 0 down, 1 move, 2 up, 3 cancel.
#[jni_mangle("io.github.dumblysmart.niripocket.Core")]
pub fn touch<'l>(
    _env: EnvUnowned<'l>,
    _this: JObject<'l>,
    id: jlong,
    phase: jint,
    x: jfloat,
    y: jfloat,
) {
    let phase = match phase {
        0 => Phase::Down,
        1 => Phase::Move,
        2 => Phase::Up,
        _ => Phase::Cancel,
    };
    if let Some(app) = APP.get() {
        app.core.touch(id as u64, phase, (x, y));
    }
}

/// Null detaches; the old surface is unused once this returns.
#[jni_mangle("io.github.dumblysmart.niripocket.Core")]
pub fn set_surface<'l>(mut env: EnvUnowned<'l>, _this: JObject<'l>, surface: JObject<'l>) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let window = if surface.is_null() {
            None
        } else {
            // SAFETY: both pointers come straight from the JVM for this call, and Kotlin
            // declares the parameter as a Surface.
            unsafe { NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) }
        };
        if let Some(app) = APP.get() {
            app.decoder.set_surface(window);
        }
        Ok(())
    })
    .resolve::<LogErrorAndDefault>()
}
