//! The testnet key: made once from the OS's randomness, kept in `~/.config/mycylic/testnet.key`
//! (mode 0600, its folder 0700), and never printed. It signs for the test network only.

use std::fmt;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use k256::ecdsa::SigningKey;

use crate::eth::Address;
use crate::network::Network;
use crate::tx::{Eip1559, Signed, address_of};
use crate::{Context, Result, bail};

pub const FILE: &str = "testnet.key";

pub struct TestnetKey {
    key: SigningKey,
    address: Address,
}

/// Shows the address only, so the key can't reach a log by way of `{:?}`.
impl fmt::Debug for TestnetKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TestnetKey({})", self.address)
    }
}

impl TestnetKey {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join(FILE)
    }

    /// Loads the key, or says how to make one.
    pub fn load(dir: &Path) -> Result<TestnetKey> {
        let path = Self::path(dir);
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                bail!("no testnet key yet: run `mycylic address` to make one")
            }
            Err(e) => return Err(e).context(|| format!("reading {}", path.display())),
        };
        let mode = meta.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            bail!(
                "{} can be read by others (mode {mode:o}); run `chmod 600 {}`",
                path.display(),
                path.display()
            );
        }
        let mut text = fs::read(&path).context(|| format!("reading {}", path.display()))?;
        let parsed = parse_secret(&text);
        wipe(&mut text);
        let mut secret = parsed.context(|| format!("{} does not hold a key", path.display()))?;
        let key = SigningKey::from_slice(&secret);
        wipe(&mut secret);
        let Ok(key) = key else {
            bail!("{} does not hold a valid secp256k1 key", path.display());
        };
        let address = address_of(key.verifying_key());
        Ok(TestnetKey { key, address })
    }

    /// Loads the key, making it first if there is none. Says whether it was made.
    pub fn load_or_create(dir: &Path) -> Result<(TestnetKey, bool)> {
        if Self::path(dir).exists() {
            return Ok((Self::load(dir)?, false));
        }
        fs::create_dir_all(dir).context(|| format!("making {}", dir.display()))?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .context(|| format!("locking {}", dir.display()))?;
        let mut secret = [0u8; 32];
        let key = loop {
            if getrandom::fill(&mut secret).is_err() {
                bail!("the operating system gave no randomness for a key");
            }
            // Fails only for zero or a value past the curve order: about 2^-128 of the time.
            if let Ok(k) = SigningKey::from_slice(&secret) {
                break k;
            }
        };
        let mut text = hex::encode(secret).into_bytes();
        wipe(&mut secret);
        text.push(b'\n');
        let path = Self::path(dir);
        let written = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
            .and_then(|mut f| f.write_all(&text).and_then(|()| f.sync_all()));
        wipe(&mut text);
        written.context(|| format!("writing {}", path.display()))?;
        let address = address_of(key.verifying_key());
        Ok((TestnetKey { key, address }, true))
    }

    pub fn address(&self) -> Address {
        self.address
    }

    /// Signs, but only for a network Mycylic may write to: never a mainnet.
    pub fn sign(&self, tx: &Eip1559) -> Result<Signed> {
        if Network::by_chain_id(tx.chain_id).is_none() {
            bail!(
                "refusing to sign for chain id {}: the testnet key signs only for base-sepolia",
                tx.chain_id
            );
        }
        Ok(tx.sign(&self.key))
    }
}

fn parse_secret(text: &[u8]) -> Option<[u8; 32]> {
    let t = text.trim_ascii();
    let t = t.strip_prefix(b"0x").unwrap_or(t);
    let mut out = [0u8; 32];
    hex::decode_to_slice(t, &mut out).ok()?;
    Some(out)
}

/// Overwrites secret bytes before their memory is given back.
fn wipe(b: &mut [u8]) {
    for x in b.iter_mut() {
        // Volatile, so the compiler can't drop a write to memory about to be freed.
        unsafe { std::ptr::write_volatile(x, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn temp(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TempDir(std::env::temp_dir().join(format!("mycylic-{tag}-{}-{nanos}", std::process::id())))
    }

    fn tx(chain_id: u64) -> Eip1559 {
        Eip1559 {
            chain_id,
            nonce: 0,
            max_priority_fee_per_gas: 1,
            max_fee_per_gas: 2,
            gas_limit: 21_000,
            to: None,
            value: 0,
            data: vec![],
            access_list: vec![],
        }
    }

    #[test]
    fn made_once_locked_and_never_shown() {
        let dir = temp("key");
        let cfg = dir.0.join("mycylic");
        let (k, made) = TestnetKey::load_or_create(&cfg).unwrap();
        assert!(made);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&TestnetKey::path(&cfg)), 0o600);
        assert_eq!(mode(&cfg), 0o700);

        let (again, made) = TestnetKey::load_or_create(&cfg).unwrap();
        assert!(!made);
        assert_eq!(again.address(), k.address());

        let secret = fs::read_to_string(TestnetKey::path(&cfg)).unwrap();
        let shown = format!("{k:?} {}", k.address());
        assert!(
            !shown.contains(secret.trim()),
            "the key never reaches Debug or Display"
        );
        assert_eq!(secret.trim().len(), 64);
    }

    #[test]
    fn refuses_a_key_others_can_read() {
        let dir = temp("open-key");
        let (_, _) = TestnetKey::load_or_create(&dir.0).unwrap();
        fs::set_permissions(TestnetKey::path(&dir.0), fs::Permissions::from_mode(0o644)).unwrap();
        let err = TestnetKey::load(&dir.0).unwrap_err().to_string();
        assert!(err.contains("chmod 600"), "{err}");
    }

    #[test]
    fn signs_for_the_test_network_only() {
        let dir = temp("sign");
        let (k, _) = TestnetKey::load_or_create(&dir.0).unwrap();
        let signed = k.sign(&tx(84_532)).unwrap();
        assert_eq!(signed.sender().unwrap(), k.address());
        for mainnet in [1, 8453] {
            let err = k.sign(&tx(mainnet)).unwrap_err().to_string();
            assert!(err.contains("refusing"), "{err}");
        }
    }

    #[test]
    fn missing_key_says_what_to_run() {
        let dir = temp("none");
        let err = TestnetKey::load(&dir.0).unwrap_err().to_string();
        assert!(err.contains("mycylic address"), "{err}");
    }
}
