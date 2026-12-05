slint::include_modules!();

mod controller;

use controller::{Controller, Platform};
use slint::android::android_activity::WindowManagerFlags;
use slint::android::AndroidApp;
use slint::ComponentHandle;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

const START_DIR: &str = "/storage/emulated/0";
const PACKAGE_URI: &str = "package:com.kaizen.rarchiver";

// ---------- Android'e özgü minimal glue (JNI) ----------

fn with_env<R>(app: &AndroidApp, f: impl FnOnce(&mut jni::JNIEnv, jni::objects::JObject) -> jni::errors::Result<R>) -> Option<R> {
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr() as *mut jni::sys::JavaVM) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity = unsafe { jni::objects::JObject::from_raw(app.activity_as_ptr() as jni::sys::jobject) };
    match f(&mut env, activity) {
        Ok(v) => Some(v),
        Err(_) => {
            let _ = env.exception_clear();
            None
        }
    }
}

/// Android 11+: "Tüm dosyalara erişim" verildi mi?
fn has_all_files_access(app: &AndroidApp) -> bool {
    with_env(app, |env, _| env.call_static_method("android/os/Environment", "isExternalStorageManager", "()Z", &[])?.z()).unwrap_or(false)
}

/// Uygulamanın "Tüm dosyalara erişim" ayar sayfasını açar.
fn open_all_files_settings(app: &AndroidApp) {
    use jni::objects::JValue;
    let _ = with_env(app, |env, activity| {
        let action = env.new_string("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION")?;
        let intent = env.new_object("android/content/Intent", "(Ljava/lang/String;)V", &[JValue::Object(&action)])?;
        let uri_str = env.new_string(PACKAGE_URI)?;
        let uri = env.call_static_method("android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;", &[JValue::Object(&uri_str)])?.l()?;
        env.call_method(&intent, "setData", "(Landroid/net/Uri;)Landroid/content/Intent;", &[JValue::Object(&uri)])?;
        env.call_method(&activity, "startActivity", "(Landroid/content/Intent;)V", &[JValue::Object(&intent)])?;
        Ok(())
    });
}

/// Durum çubuğu ve gezinme çubuğu yükseklikleri (piksel): (üst, alt).
fn system_bar_insets(app: &AndroidApp) -> (i32, i32) {
    use jni::objects::JValue;
    with_env(app, |env, activity| {
        let window = env.call_method(&activity, "getWindow", "()Landroid/view/Window;", &[])?.l()?;
        let decor = env.call_method(&window, "getDecorView", "()Landroid/view/View;", &[])?.l()?;
        let insets = env.call_method(&decor, "getRootWindowInsets", "()Landroid/view/WindowInsets;", &[])?.l()?;
        if insets.is_null() {
            return Ok((0, 0));
        }
        let ty = env.call_static_method("android/view/WindowInsets$Type", "systemBars", "()I", &[])?.i()?;
        let ins = env.call_method(&insets, "getInsets", "(I)Landroid/graphics/Insets;", &[JValue::Int(ty)])?.l()?;
        let top = env.get_field(&ins, "top", "I")?.i()?;
        let bottom = env.get_field(&ins, "bottom", "I")?.i()?;
        Ok((top, bottom))
    })
    .unwrap_or((0, 0))
}

struct AndroidPlatform {
    app: AndroidApp,
}

impl Platform for AndroidPlatform {
    fn has_access(&self) -> bool {
        has_all_files_access(&self.app)
    }
    fn open_access_settings(&self) {
        open_all_files_settings(&self.app)
    }
    fn data_dir(&self) -> Option<PathBuf> {
        self.app.internal_data_path()
    }
    fn set_keep_screen_on(&self, on: bool) {
        if on {
            self.app.set_window_flags(WindowManagerFlags::KEEP_SCREEN_ON, WindowManagerFlags::empty());
        } else {
            self.app.set_window_flags(WindowManagerFlags::empty(), WindowManagerFlags::KEEP_SCREEN_ON);
        }
    }
}

/// Sistem çubuğu paylarını arayüze aktarır (araç çubuğu rengi durum çubuğunun altına da çizilir).
fn update_insets(app: &AndroidApp, ui: &MainWindow) {
    let scale = ui.window().scale_factor().max(0.5);
    let (top, bottom) = system_bar_insets(app);
    ui.set_inset_top(top as f32 / scale);
    ui.set_inset_bottom(bottom as f32 / scale);
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    slint::android::init(app.clone()).unwrap();
    // Pencere sistem çubuklarının altına uzansın (ZArchiver gibi kenardan kenara)
    app.set_window_flags(WindowManagerFlags::LAYOUT_NO_LIMITS, WindowManagerFlags::empty());
    let ui = MainWindow::new().unwrap();
    update_insets(&app, &ui);
    let ctl = Controller::install(&ui, Rc::new(AndroidPlatform { app: app.clone() }), PathBuf::from(START_DIR));

    let insets = slint::Timer::default();
    {
        let (weak, app) = (ui.as_weak(), app.clone());
        insets.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
            if let Some(ui) = weak.upgrade() {
                update_insets(&app, &ui);
            }
        });
    }

    ui.run().unwrap();
    drop(insets);
    drop(ctl);
}
