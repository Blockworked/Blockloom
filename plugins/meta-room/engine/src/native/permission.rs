//! NativeActivity owns the global reference. Never grant or persist a permission here.
use jni::{
    JavaVM, jni_sig, jni_str,
    objects::{JObject, JValue},
    refs::Global,
};

pub(super) fn check(prompt_for: Option<u64>) -> Option<bool> {
    let granted = query(false)?;
    if !granted && let Some(generation) = prompt_for {
        {
            let mut local = crate::pointer();
            if local.generation != generation || local.request.is_none() {
                return Some(false);
            }
            local.status = "permission requested";
        }
        let app = blockloom_engine::xr::android_activity()?;
        app.run_on_java_main_thread(Box::new(move || {
            let requested = {
                let local = crate::pointer();
                local.generation == generation && local.status == "permission requested"
            };
            if requested {
                let _ = query(true);
            }
        }));
    }
    Some(granted)
}

fn query(ask: bool) -> Option<bool> {
    let app = blockloom_engine::xr::android_activity()?;
    let vm = JavaVM::singleton().ok()?;
    vm.attach_current_thread(|env| -> jni::errors::Result<bool> {
        let result = env.with_local_frame(8, |env| -> jni::errors::Result<bool> {
            let raw = app.activity_as_ptr() as jni::sys::jobject;
            // SAFETY: the activity stays alive for this borrow of AndroidApp.
            let activity = unsafe { env.as_cast_raw::<Global<JObject>>(&raw)? };
            let permission = env.new_string("com.oculus.permission.USE_SCENE")?;
            let granted = env
                .call_method(
                    activity.as_ref(),
                    jni_str!("checkSelfPermission"),
                    jni_sig!("(Ljava/lang/String;)I"),
                    &[JValue::Object(&permission)],
                )?
                .i()?
                == 0;
            if !granted && ask {
                let list = env.new_object_array(1, jni_str!("java/lang/String"), &permission)?;
                env.call_method(
                    activity.as_ref(),
                    jni_str!("requestPermissions"),
                    jni_sig!("([Ljava/lang/String;I)V"),
                    &[JValue::Object(&list), JValue::Int(2901)],
                )?;
            }
            Ok(granted)
        });
        if env.exception_check() {
            env.exception_clear();
        }
        result
    })
    .ok()
}
