use super::{Account, Result, Summary};
use crate::{cloud::SyncError, i18n::tr, store::write_atomic};
use std::{fs, path::{Path, PathBuf}};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

const FOLDER: &str = "external-calendars";

// Consent belongs to this PC. Shared profiles and imported backups cannot grant it.
pub fn forwarding_enabled(dir: &Path) -> bool {
    fs::read(dir.join(FOLDER).join("forwarding.json")).is_ok_and(|bytes| bytes == b"true")
}

pub fn set_forwarding(dir: &Path, enabled: bool) -> Result<()> {
    let folder = dir.join(FOLDER);
    fs::create_dir_all(&folder).map_err(|_| problem())?;
    write_atomic(&folder.join("forwarding.json"), if enabled { b"true" } else { b"false" }).map_err(|_| problem())
}

fn problem() -> SyncError {
    SyncError::config(tr("无法读写本机加密的日历连接，请检查 Windows 用户和数据目录"))
}

fn crypt(data: &[u8], seal: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB { cbData: data.len().try_into().map_err(|_| problem())?, pbData: data.as_ptr().cast_mut() };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if seal {
            CryptProtectData(&input, windows::core::PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        } else {
            CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
        }.map_err(|_| problem())?;
        if output.pbData.is_null() { return Err(problem()); }
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(output.pbData.cast())));
        Ok(bytes)
    }
}

fn path(dir: &Path, id: &str) -> Result<PathBuf> {
    if id.len() != 36 || !id.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-') { return Err(problem()); }
    Ok(dir.join(FOLDER).join(format!("{id}.dpapi")))
}

pub(super) fn load(dir: &Path, id: &str) -> Result<Account> {
    let data = fs::read(path(dir, id)?).map_err(|_| problem())?;
    let account: Account = serde_json::from_slice(&crypt(&data, false)?).map_err(|_| problem())?;
    if account.info.id != id { return Err(problem()); }
    Ok(account)
}

pub(super) fn save(dir: &Path, account: &Account) -> Result<()> {
    let file = path(dir, &account.info.id)?;
    fs::create_dir_all(dir.join(FOLDER)).map_err(|_| problem())?;
    let data = serde_json::to_vec(account).map_err(|_| problem())?;
    write_atomic(&file, &crypt(&data, true)?).map_err(|_| problem())
}

pub(super) fn list(dir: &Path) -> Result<Vec<Summary>> {
    let folder = dir.join(FOLDER);
    if !folder.try_exists().map_err(|_| problem())? { return Ok(Vec::new()); }
    let mut summaries = Vec::new();
    for item in fs::read_dir(folder).map_err(|_| problem())? {
        let file = item.map_err(|_| problem())?.path();
        if file.extension().is_some_and(|ext| ext == "dpapi") {
            let id = file.file_stem().and_then(|stem| stem.to_str()).ok_or_else(problem)?;
            let mut account = load(dir, id)?;
            account.info.linked = account.linked_count();
            // DAV URLs can contain an email address. Outlook uses the connection suffix in its calendar name.
            account.info.calendar_hint = match account.info.provider {
                super::Provider::Google => account.calendar.chars().take(10).collect(),
                super::Provider::Outlook => account.info.id.chars().take(6).collect(),
                _ => super::digest(account.calendar.trim_end_matches('/').as_bytes())[..10].to_owned(),
            };
            summaries.push(account.info);
        }
    }
    summaries.sort_by(|left, right| left.label.cmp(&right.label));
    Ok(summaries)
}

pub(super) fn remove(dir: &Path, id: &str) -> Result<()> {
    fs::remove_file(path(dir, id)?).map_err(|_| problem())
}
