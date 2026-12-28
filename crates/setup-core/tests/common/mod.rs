//! What the tests share: keys made for the test, releases, and a folder of their own.
// Each test file uses a part of it.
#![allow(dead_code)]
use std::{
    fs,
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
};

use fastsetup_core::{Key, Place, Product, Refusal, Step};
use flate2::{write::DeflateEncoder, Compression};
use ring::{
    digest,
    rand::SystemRandom,
    signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING},
};
use serde_json::{json, Value};

pub const FIRST_LINE: &str = "fast-release-1\n";

pub struct Signer(EcdsaKeyPair);

impl Signer {
    pub fn new() -> Self {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
        Self(EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, key.as_ref(), &random).unwrap())
    }

    pub fn key(&self) -> Key {
        self.0.public_key().as_ref().try_into().unwrap()
    }

    pub fn sign(&self, list: &str) -> Vec<u8> {
        let signature = self.0.sign(&SystemRandom::new(), format!("{FIRST_LINE}{list}").as_bytes()).unwrap();
        format!("{FIRST_LINE}{}\n{list}", hex(signature.as_ref())).into_bytes()
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn fingerprint(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

/// The list, not yet signed, and the archive.
pub fn pack(product: &str, version: &str, files: &[(&str, &str)]) -> (Value, Vec<u8>) {
    let mut archive = b"something in front".to_vec();
    let mut entries = Vec::new();
    for (path, content) in files {
        let offset = archive.len();
        let mut packer = DeflateEncoder::new(&mut archive, Compression::default());
        packer.write_all(content.as_bytes()).unwrap();
        packer.finish().unwrap();
        entries.push(json!({"path": path, "size": content.len(), "sha256": fingerprint(content.as_bytes()),
            "offset": offset, "packed": archive.len() - offset}));
    }
    let list = json!({"product": product, "version": version, "files": entries,
        "archive": {"size": archive.len(), "sha256": fingerprint(&archive)}});
    (list, archive)
}

/// A folder that is deleted afterwards.
pub struct Bench {
    pub place: Place,
    pub signer: Signer,
}

impl Bench {
    pub fn new() -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{number}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        Self { place: Place::new(root), signer: Signer::new() }
    }

    pub fn offer(&self, release: &[u8], archive: &[u8]) {
        fs::create_dir(self.place.incoming()).unwrap();
        fs::write(self.place.incoming_release(), release).unwrap();
        fs::write(self.place.incoming_archive(), archive).unwrap();
    }

    /// A whole run, stopped after a step when one is given.
    pub fn run(
        &self,
        product: Product,
        version: &str,
        files: &[(&str, &str)],
        stop: Option<Step>,
    ) -> Result<(), Refusal> {
        let (list, archive) = pack(product.name(), version, files);
        self.run_with(product, &list, &archive, stop)
    }

    pub fn run_with(&self, product: Product, list: &Value, archive: &[u8], stop: Option<Step>) -> Result<(), Refusal> {
        self.place.recover().unwrap();
        self.offer(&self.signer.sign(&list.to_string()), archive);
        self.place.install_until(product, &[Signer::new().key(), self.signer.key()], |step| Some(step) != stop)
    }

    pub fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.place.root().join(path)).ok()
    }

    /// Names in the main folder, to see that nothing is left over.
    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<_> =
            fs::read_dir(self.place.root()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.place.root());
    }
}

pub const PDF: Product = Product::FastPdf;
pub const STEPS: [Step; 4] = [Step::Unpacked, Step::StateWritten, Step::OldMovedAway, Step::NewInPlace];
