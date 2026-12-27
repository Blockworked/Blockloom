//! The clipboard is accessed only after a tap. Mark copied invites sensitive.
use jni::{
    Env, JValue, JavaVM, jni_sig, jni_str,
    objects::{JObject, JString},
};

pub(super) fn invite(copy: Option<&str>) -> Result<String, ()> {
    let app = bevy_android::ANDROID_APP.get().ok_or(())?;
    // SAFETY: android-activity owns the VM and keeps this activity alive during the call.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<String> {
        // SAFETY: the framework's global activity reference outlives this local frame.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let service = env.new_string("clipboard")?;
        let clipboard = env
            .call_method(
                &activity,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[JValue::Object(&service)],
            )?
            .l()?;
        match copy {
            Some(invite) => write(env, &clipboard, invite),
            None => read(env, &clipboard),
        }
    })
    .map_err(|_| ())
}

fn write(env: &mut Env<'_>, clipboard: &JObject<'_>, invite: &str) -> jni::errors::Result<String> {
    let label = env.new_string("Private game invite")?;
    let text = env.new_string(invite)?;
    let class = env.find_class(jni_str!("android/content/ClipData"))?;
    let data = env
        .call_static_method(
            &class,
            jni_str!("newPlainText"),
            jni_sig!(
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"
            ),
            &[JValue::Object(&label), JValue::Object(&text)],
        )?
        .l()?;
    let desc = env
        .call_method(
            &data,
            jni_str!("getDescription"),
            jni_sig!("()Landroid/content/ClipDescription;"),
            &[],
        )?
        .l()?;
    let class = env.find_class(jni_str!("android/os/PersistableBundle"))?;
    let flags = env.new_object(&class, jni_sig!("()V"), &[])?;
    let sensitive = env.new_string("android.content.extra.IS_SENSITIVE")?;
    env.call_method(
        &flags,
        jni_str!("putBoolean"),
        jni_sig!("(Ljava/lang/String;Z)V"),
        &[JValue::Object(&sensitive), JValue::Bool(true)],
    )?;
    env.call_method(
        &desc,
        jni_str!("setExtras"),
        jni_sig!("(Landroid/os/PersistableBundle;)V"),
        &[JValue::Object(&flags)],
    )?;
    env.call_method(
        clipboard,
        jni_str!("setPrimaryClip"),
        jni_sig!("(Landroid/content/ClipData;)V"),
        &[JValue::Object(&data)],
    )?;
    Ok(String::new())
}

fn read(env: &mut Env<'_>, clipboard: &JObject<'_>) -> jni::errors::Result<String> {
    let data = env
        .call_method(
            clipboard,
            jni_str!("getPrimaryClip"),
            jni_sig!("()Landroid/content/ClipData;"),
            &[],
        )?
        .l()?;
    if data.is_null() {
        return Ok(String::new());
    }
    let item = env
        .call_method(
            &data,
            jni_str!("getItemAt"),
            jni_sig!("(I)Landroid/content/ClipData$Item;"),
            &[JValue::Int(0)],
        )?
        .l()?;
    let text = env
        .call_method(
            &item,
            jni_str!("getText"),
            jni_sig!("()Ljava/lang/CharSequence;"),
            &[],
        )?
        .l()?;
    if text.is_null()
        || env
            .call_method(&text, jni_str!("length"), jni_sig!("()I"), &[])?
            .i()?
            > 512
    {
        return Ok(String::new());
    }
    let text = env
        .call_method(
            &text,
            jni_str!("toString"),
            jni_sig!("()Ljava/lang/String;"),
            &[],
        )?
        .l()?;
    env.cast_local::<JString>(text)?.try_to_string(env)
}
