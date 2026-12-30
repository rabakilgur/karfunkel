//! Finds a newer version on GitHub and downloads its setup.
//!
//! Each release has a file `karfunkel-update.txt`, made by `scripts/sign-update.ps1`. Its first line has the version and the size and SHA-256 hash of the setup, its second one the signature of the first.

use std::{
    env, fs, io,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::{
    Security::Cryptography::{
        BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALG_HANDLE, BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_FLAGS,
        BCRYPT_HASH_HANDLE, BCRYPT_KEY_HANDLE, BCRYPT_SHA256_ALG_HANDLE, BCryptCreateHash, BCryptDestroyHash,
        BCryptDestroyKey, BCryptFinishHash, BCryptHashData, BCryptImportKeyPair, BCryptVerifySignature,
    },
    Storage::FileSystem::FILE_SHARE_READ,
    System::Threading::CREATE_NO_WINDOW,
};

use crate::ffmpeg;

pub const RELEASES: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases");
/// The public half of the key that signs updates, an ECDSA P-256 point as x and y.
const KEY: &str = "b330377526ca26fa8cb6d3133a1d30dd27468acbdbab008198c9e841b9b525cb94b6240663ca3035d4ea2e82f6765c98895e72ea415a5b8541af72236472ceb8";

/// A version newer than this one.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    pub version: String,
    size: u64,
    hash: String,
}

/// Whether the setup has installed this copy, so that a newer one can replace it.
pub fn installed() -> bool {
    env::current_exe().is_ok_and(|program| program.with_file_name("unins000.exe").exists())
}

/// Asks GitHub for the newest version, and returns it if it is newer than this one.
pub fn check() -> Result<Option<Update>> {
    let url = format!("{RELEASES}/latest/download/karfunkel-update.txt");
    let output = curl(&["--max-time", "20", "--max-filesize", "1000", &url]).stdout(Stdio::piped()).output()?;
    ensure!(output.status.success(), "curl: {}", String::from_utf8_lossy(&output.stderr).trim());
    let update = read(&String::from_utf8(output.stdout)?, KEY)?;
    let newer = numbers(&update.version)? > numbers(env!("CARGO_PKG_VERSION"))?;
    if !newer {
        // What the last update has left behind.
        let _ = fs::remove_file(setup());
    }
    Ok(newer.then_some(update))
}

impl Update {
    /// Downloads the setup, unless it is there already, and makes sure that it is the signed one.
    pub fn download(&self) -> Result<PathBuf> {
        let setup = setup();
        if verify_file(&setup, self.size, &self.hash).is_err() {
            let url = format!("{RELEASES}/download/v{0}/karfunkel-{0}-setup.exe", self.version);
            fetch(&url, &setup, self.size, &self.hash, &AtomicBool::new(false))?;
        }
        Ok(setup)
    }

    /// How much has arrived, from 0 to 1.
    pub fn progress(&self) -> f32 {
        arrived(&setup(), self.size)
    }
}

/// Downloads a file and makes sure that it is the right one. Setting `cancelled` ends it with an error.
pub(crate) fn fetch(url: &str, target: &Path, size: u64, hash: &str, cancelled: &AtomicBool) -> Result<()> {
    // Two windows must not download into the same file.
    let file =
        fs::OpenOptions::new().write(true).create(true).truncate(true).share_mode(FILE_SHARE_READ.0).open(target)?;
    let mut child =
        // Gives up when hardly anything has arrived for half a minute.
        ffmpeg::spawn(curl(&["--speed-limit", "1000", "--speed-time", "30", url]).stdout(file))?;
    // Its one short message fits into the pipe, so it never waits for us.
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancelled.load(Ordering::Relaxed) {
            child.kill()?;
            child.wait()?;
            bail!("cancelled");
        }
        thread::sleep(Duration::from_millis(100));
    };
    let mut message = String::new();
    io::Read::read_to_string(&mut child.stderr.take().context("no pipe")?, &mut message)?;
    ensure!(status.success(), "curl: {}", message.trim());
    verify_file(target, size, hash)
}

/// How much of a file has arrived, from 0 to 1.
pub(crate) fn arrived(file: &Path, size: u64) -> f32 {
    fs::metadata(file).map_or(0., |file| file.len() as f32 / size as f32).min(1.)
}

fn verify_file(file: &Path, size: u64, hash: &str) -> Result<()> {
    ensure!(fs::metadata(file)?.len() == size, "the download has the wrong size");
    ensure!(hex(&sha256(&mut fs::File::open(file)?)?) == hash, "the download has the wrong hash");
    Ok(())
}

fn setup() -> PathBuf {
    env::temp_dir().join("karfunkel-setup.exe")
}

/// The curl that comes with Windows, never one from `PATH`, and without the user's configuration.
fn curl(args: &[&str]) -> Command {
    let windows = env::var_os("SystemRoot").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
    let mut command = Command::new(windows.join(r"System32\curl.exe"));
    command
        .args([
            "--disable",
            "--silent",
            "--show-error",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--connect-timeout",
            "15",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW.0);
    command
}

/// Reads `karfunkel-update.txt`, if the owner of `key` has signed it.
fn read(text: &str, key: &str) -> Result<Update> {
    let mut lines = text.lines();
    let (line, signature) = lines.next().zip(lines.next()).context("the update file is incomplete")?;
    let (key, signature) = (bytes(key)?, bytes(signature)?);
    ensure!(key.len() == 64 && signature.len() == 64, "the signature has the wrong length");
    verify(line.as_bytes(), &signature, &key).context("the signature is wrong")?;
    let mut words = line.split(' ');
    let mut word = || words.next().context("the update file is incomplete");
    Ok(Update { version: word()?.into(), size: word()?.parse()?, hash: word()?.into() })
}

fn numbers(version: &str) -> Result<Vec<u32>> {
    version.split('.').map(|number| number.parse().with_context(|| format!("not a version: {version}"))).collect()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bytes(hex: &str) -> Result<Vec<u8>> {
    let digits: Vec<_> = hex.chars().map(|digit| digit.to_digit(16)).collect::<Option<_>>().context("not a number")?;
    Ok(digits.chunks(2).map(|pair| pair.iter().fold(0, |byte, digit| byte * 16 + *digit as u8)).collect())
}

pub(crate) fn sha256(data: &mut impl io::Read) -> Result<[u8; 32]> {
    let mut handle = BCRYPT_HASH_HANDLE::default();
    // SAFETY: the first handle stands for the algorithm and is always valid. Windows allocates the object behind the second one.
    unsafe { BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut handle, None, None, 0) }.ok()?;
    let mut hash = [0; 32];
    let mut buffer = vec![0; 1 << 20];
    let result = (|| {
        loop {
            let length = data.read(&mut buffer)?;
            // SAFETY: the handle is open until the end of this function.
            unsafe {
                if length == 0 {
                    return Ok(BCryptFinishHash(handle, &mut hash, 0).ok()?);
                }
                BCryptHashData(handle, &buffer[..length], 0).ok()?;
            }
        }
    })();
    // SAFETY: it is destroyed exactly once.
    let _ = unsafe { BCryptDestroyHash(handle) };
    result.map(|()| hash)
}

/// Fails unless `signature` belongs to `data` and `key`.
fn verify(data: &[u8], signature: &[u8], key: &[u8]) -> Result<()> {
    let hash = sha256(&mut &*data)?;
    // A BCRYPT_ECCKEY_BLOB: what kind of key it is, the length of a coordinate, and the point.
    let blob = [&BCRYPT_ECDSA_PUBLIC_P256_MAGIC.to_le_bytes(), &32_u32.to_le_bytes(), key].concat();
    let mut handle = BCRYPT_KEY_HANDLE::default();
    // SAFETY: the first handle stands for the algorithm and is always valid, and the key is destroyed exactly once.
    unsafe {
        BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, BCRYPT_ECCPUBLIC_BLOB, &mut handle, &blob, 0).ok()?;
        let result = BCryptVerifySignature(handle, None, &hash, signature, BCRYPT_FLAGS(0)).ok();
        let _ = BCryptDestroyKey(handle);
        Ok(result?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_KEY: &str = "630e70a7d43ef250afed206cd538cef92e4e52e3dd773417e5e37a7885ddba0c59fc0e7c217add30e765c5a8c81e9f4083f28f94fc1af46cfc993dc6727bf746";
    /// Signed with that key as in `scripts/sign-update.ps1`, for a setup that says "hello".
    const FILE: &str = "1.2.3 5 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824
d8f548ec019aaa3fc7c68dc8a2a8985fe8484327e2e13a6a073d9bb76d3981c8dba90403ef816fa84ef273239cfba43d0fd448b64f577741700ed1a8e563fbb1
";

    #[test]
    fn only_signed_updates_count() {
        let update = read(FILE, TEST_KEY).unwrap();
        assert_eq!((&*update.version, update.size), ("1.2.3", 5));
        for changed in [
            FILE.replacen("1.2.3", "9.9.9", 1),
            FILE.replacen("\nd8", "\nd9", 1),
            FILE.replacen("fbb1", "", 1),
            FILE.replacen("fbb1", "fbbx", 1),
            FILE.lines().next().unwrap().to_owned(),
            String::new(),
            "<html>Not found</html>\n<p>".to_owned(),
        ] {
            assert!(read(&changed, TEST_KEY).is_err(), "{changed}");
        }
        assert!(read(FILE, KEY).is_err(), "signed by somebody else");
    }

    #[test]
    fn only_the_signed_setup_counts() {
        let update = read(FILE, TEST_KEY).unwrap();
        let setup = env::temp_dir().join(format!("karfunkel-test-{}.exe", std::process::id()));
        for (content, right) in [("hello", true), ("hallo", false), ("hello!", false)] {
            fs::write(&setup, content).unwrap();
            assert_eq!(verify_file(&setup, update.size, &update.hash).is_ok(), right, "{content}");
        }
        fs::remove_file(&setup).unwrap();
        assert!(verify_file(&setup, update.size, &update.hash).is_err());
    }

    #[test]
    fn versions_are_numbers() {
        assert!(numbers("0.10.0").unwrap() > numbers("0.9.12").unwrap());
        assert!(numbers("1.0.0").unwrap() > numbers("0.99.99").unwrap());
        assert!(numbers("0.2.0").unwrap() == numbers("0.2.0").unwrap());
        assert!(numbers("0.3.0-beta").is_err());
    }
}
