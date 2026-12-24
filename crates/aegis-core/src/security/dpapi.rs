//! Win32 DPAPI (`CryptProtectData` / `CryptUnprotectData`), NTFS ACL locking (`icacls.exe`),
//! and Reparse-Point / Symlink guards.

use std::os::windows::fs::MetadataExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;
use thiserror::Error;
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
use zeroize::Zeroize;

pub const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;

#[derive(Debug, Error)]
pub enum DpapiError {
    #[error("Win32 CryptProtectData failed (OS error {0})")]
    ProtectFailed(u32),
    #[error("Win32 CryptUnprotectData failed (OS error {0})")]
    UnprotectFailed(u32),
}

pub fn dpapi_protect_current_user(plaintext: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, DpapiError> {
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: plaintext.len() as u32,
            pbData: plaintext.as_ptr() as *mut u8,
        };
        let mut entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let entropy_ptr = if let Some(ent) = entropy {
            entropy_blob.cbData = ent.len() as u32;
            entropy_blob.pbData = ent.as_ptr() as *mut u8;
            &entropy_blob as *const CRYPT_INTEGER_BLOB
        } else {
            ptr::null()
        };

        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };

        let ok = CryptProtectData(
            &in_blob,
            ptr::null(),
            entropy_ptr,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1) as u32;
            return Err(DpapiError::ProtectFailed(err));
        }

        let out = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(out_blob.pbData as _);
        }
        Ok(out)
    }
}

pub fn dpapi_unprotect_current_user(ciphertext: &[u8], entropy: Option<&[u8]>) -> Result<Vec<u8>, DpapiError> {
    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: ciphertext.len() as u32,
            pbData: ciphertext.as_ptr() as *mut u8,
        };
        let mut entropy_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        let entropy_ptr = if let Some(ent) = entropy {
            entropy_blob.cbData = ent.len() as u32;
            entropy_blob.pbData = ent.as_ptr() as *mut u8;
            &entropy_blob as *const CRYPT_INTEGER_BLOB
        } else {
            ptr::null()
        };

        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };

        let ok = CryptUnprotectData(
            &in_blob,
            ptr::null_mut(),
            entropy_ptr,
            ptr::null(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(-1) as u32;
            return Err(DpapiError::UnprotectFailed(err));
        }

        let out = if out_blob.pbData.is_null() || out_blob.cbData == 0 {
            Vec::new()
        } else {
            let slice = std::slice::from_raw_parts_mut(out_blob.pbData, out_blob.cbData as usize);
            let vec = slice.to_vec();
            slice.zeroize();
            vec
        };
        if !out_blob.pbData.is_null() {
            let _ = LocalFree(out_blob.pbData as _);
        }
        Ok(out)
    }
}

pub fn is_reparse_point(path: &Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0,
        Err(_) => false,
    }
}

pub fn is_unc_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if s.starts_with(r"\\?\UNC\") || s.starts_with("//") {
        return true;
    }
    if s.starts_with(r"\\") && !s.starts_with(r"\\?\") {
        return true;
    }
    false
}

pub fn local_app_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| user_profile_dir().join("AppData").join("Local"))
}

pub fn user_profile_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Users\Default"))
}

pub fn lock_ntfs_acl(target_path: &Path, is_directory: bool) -> Result<(), String> {
    let domain = std::env::var("USERDOMAIN").unwrap_or_default();
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.trim().is_empty() {
        return Err("USERNAME environment variable is empty; skipping icacls ACL lock".to_string());
    }
    let principal = if domain.trim().is_empty() {
        user
    } else {
        format!(r"{}\{}", domain, user)
    };
    let grant = if is_directory {
        format!("{}:(OI)(CI)F", principal)
    } else {
        format!("{}:(F)", principal)
    };

    let output = Command::new("icacls.exe")
        .arg(target_path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(grant)
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .output()
        .map_err(|e| format!("Failed to spawn icacls.exe for '{}': {}", target_path.display(), e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        return Err(format!(
            "icacls.exe failed (exit {:?}) for '{}': {}",
            output.status.code(),
            target_path.display(),
            detail
        ));
    }
    Ok(())
}
