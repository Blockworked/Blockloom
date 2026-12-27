//! User-scoped Android upload passwords, stored locally by Windows.
use windows_sys::Win32::{
    Foundation::{ERROR_NOT_FOUND, GetLastError},
    Security::Credentials::{
        CRED_MAX_CREDENTIAL_BLOB_SIZE, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW,
        CredDeleteW, CredFree, CredReadW, CredWriteW,
    },
};

fn target(account: &str) -> Vec<u16> {
    format!("{}:{}", super::SERVICE, account)
        .encode_utf16()
        .chain([0])
        .collect()
}

fn missing() -> Result<bool, String> {
    // SAFETY: Called immediately after a failed Credentials API call on this thread.
    if unsafe { GetLastError() } == ERROR_NOT_FOUND {
        Ok(false)
    } else {
        Err("Credential Manager unavailable: check your Windows login or enter the signing password manually".into())
    }
}

pub(super) fn read(account: &str) -> Result<Option<String>, String> {
    let target = target(account);
    let mut entry = std::ptr::null_mut();
    // SAFETY: Target is terminated and entry points to a writable out parameter.
    if unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut entry) } == 0 {
        missing()?;
        return Ok(None);
    }
    // SAFETY: CredReadW returned a single allocation valid until CredFree.
    let (blob, len) = unsafe { ((*entry).CredentialBlob, (*entry).CredentialBlobSize) };
    let result = if blob.is_null() || len == 0 || len > CRED_MAX_CREDENTIAL_BLOB_SIZE {
        None
    } else {
        // SAFETY: Use only the bytes returned for this Blockloom generic entry.
        let bytes = unsafe { std::slice::from_raw_parts(blob, len as usize) };
        std::str::from_utf8(bytes).ok().map(str::to_owned)
    };
    // SAFETY: The owned string no longer refers to this CredReadW result.
    unsafe { CredFree(entry.cast()) };
    Ok(result)
}

pub(super) fn write(account: &str, secret: &str) -> Result<(), String> {
    if secret.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err(
            "Signing password exceeds Credential Manager's limit: enter it for each build".into(),
        );
    }
    let mut name = target(account);
    let entry = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: name.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        CredentialBlobSize: secret.len() as u32,
        CredentialBlob: secret.as_ptr().cast_mut(),
        ..Default::default()
    };
    // SAFETY: CredWriteW copies these input buffers synchronously.
    if unsafe { CredWriteW(&entry, 0) } == 0 {
        return Err("Could not save the signing password: check Windows Credential Manager".into());
    }
    Ok(())
}

pub(super) fn delete(account: &str) -> Result<bool, String> {
    let target = target(account);
    // SAFETY: Only the Blockloom generic entry with this terminated name is removed.
    if unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 {
        return missing();
    }
    Ok(true)
}
