use std::io;
use std::sync::OnceLock;

use ring::{
    aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_256_GCM, NONCE_LEN},
    rand::{SecureRandom, SystemRandom},
};
use sha2::{Digest, Sha256};

static MACHINE_ID: OnceLock<Option<String>> = OnceLock::new();
const SEALED_PREFIX: &[u8] = b"ULTUNNEL-DEVICE-1\0";

#[cfg(target_os = "linux")]
fn read_machine_id() -> Option<String> {
    let value = std::fs::read_to_string("/etc/machine-id").ok()?;
    let value = value.trim();
    (!value.is_empty() && value != "uninitialized").then(|| value.to_ascii_lowercase())
}

#[cfg(target_os = "macos")]
fn read_machine_id() -> Option<String> {
    let output = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .ok()?;
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let value = text
        .lines()
        .find(|line| line.contains("\"IOPlatformUUID\""))?;
    Some(value.split('"').nth(3)?.to_ascii_lowercase())
}

#[cfg(target_os = "windows")]
fn read_machine_id() -> Option<String> {
    use std::os::windows::process::CommandExt;

    let registry = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
        .join("System32")
        .join("reg.exe");
    let output = std::process::Command::new(registry)
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Cryptography",
            "/v",
            "MachineGuid",
            "/reg:64",
        ])
        .creation_flags(0x08000000)
        .output()
        .ok()?;
    let text = std::str::from_utf8(&output.stdout).ok()?;
    let value = text
        .lines()
        .find(|line| line.trim_start().starts_with("MachineGuid"))?;
    Some(value.split_whitespace().nth(2)?.to_ascii_lowercase())
}

fn key_material(purpose: &str) -> Result<[u8; 32], io::Error> {
    let id = MACHINE_ID
        .get_or_init(read_machine_id)
        .as_deref()
        .ok_or_else(|| io::Error::other("Device identity is unavailable"))?;
    Ok(Sha256::digest(format!("ultunnel:{purpose}:{}:{id}", std::env::consts::OS)).into())
}

pub(crate) fn credential() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        let id = MACHINE_ID
            .get_or_init(read_machine_id)
            .as_deref()
            .ok_or_else(|| "Device identity is unavailable".to_string())?;
        Ok(Sha256::digest(format!("ultunnel:macos:{id}"))
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(key_material("license")
            .map_err(|error| error.to_string())?
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
}

fn storage_key() -> Result<LessSafeKey, String> {
    let material = key_material("local-storage").map_err(|error| error.to_string())?;
    UnboundKey::new(&AES_256_GCM, &material)
        .map(LessSafeKey::new)
        .map_err(|_| "Cannot initialize local device storage".into())
}

pub(crate) fn seal(value: &[u8], purpose: &'static [u8]) -> Result<Vec<u8>, String> {
    let mut nonce = [0; NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| "Cannot obtain randomness")?;
    let mut encrypted = value.to_vec();
    storage_key()?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(purpose),
            &mut encrypted,
        )
        .map_err(|_| "Cannot encrypt local device data")?;
    let mut output = SEALED_PREFIX.to_vec();
    output.extend(nonce);
    output.extend(encrypted);
    Ok(output)
}

pub(crate) fn open(value: &[u8], purpose: &'static [u8]) -> Result<Vec<u8>, String> {
    let payload = value
        .strip_prefix(SEALED_PREFIX)
        .ok_or("Unknown device storage format")?;
    let (nonce, encrypted) = payload
        .split_at_checked(NONCE_LEN)
        .ok_or("Incomplete device data")?;
    let nonce =
        Nonce::try_assume_unique_for_key(nonce).map_err(|_| "Invalid device storage nonce")?;
    let mut decoded = encrypted.to_vec();
    storage_key()?
        .open_in_place(nonce, Aad::from(purpose), &mut decoded)
        .map(|plaintext| plaintext.to_vec())
        .map_err(|_| "Device data could not be opened on this computer".into())
}

pub(crate) fn is_sealed(data: &[u8]) -> bool {
    data.starts_with(SEALED_PREFIX)
}

pub(crate) fn write_atomic(path: &std::path::Path, value: &[u8]) -> Result<(), String> {
    use std::io::Write;

    let mut random = [0; 8];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| "Cannot obtain randomness")?;
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let temporary = path.with_extension(format!("{suffix}.tmp"));
    let result = (|| {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        file.write_all(value)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temporary);
    }
    result.map_err(|error| error.to_string())
}

pub(crate) struct RuntimeDirectory(std::path::PathBuf);

impl RuntimeDirectory {
    pub(crate) fn new() -> Result<Self, String> {
        let mut random = [0; 16];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| "Cannot obtain randomness")?;
        let suffix: String = random.iter().map(|value| format!("{value:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ultunnel-vpn-{suffix}"));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(|error| error.to_string())?;
        Ok(Self(path))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for RuntimeDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
