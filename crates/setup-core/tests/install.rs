//! Installs into a folder of its own, with keys made for the test.
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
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

const FIRST_LINE: &str = "fast-release-1\n";

struct Signer(EcdsaKeyPair);

impl Signer {
    fn new() -> Self {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
        Self(EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, key.as_ref(), &random).unwrap())
    }

    fn key(&self) -> Key {
        self.0.public_key().as_ref().try_into().unwrap()
    }

    fn sign(&self, list: &str) -> Vec<u8> {
        let signature = self.0.sign(&SystemRandom::new(), format!("{FIRST_LINE}{list}").as_bytes()).unwrap();
        format!("{FIRST_LINE}{}\n{list}", hex(signature.as_ref())).into_bytes()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn fingerprint(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

/// The list, not yet signed, and the archive.
fn pack(product: &str, version: &str, files: &[(&str, &str)]) -> (Value, Vec<u8>) {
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
struct Bench {
    place: Place,
    signer: Signer,
}

impl Bench {
    fn new() -> Self {
        static NUMBER: AtomicU32 = AtomicU32::new(0);
        let number = NUMBER.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{number}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        Self { place: Place::new(root), signer: Signer::new() }
    }

    fn offer(&self, release: &[u8], archive: &[u8]) {
        fs::create_dir(self.place.incoming()).unwrap();
        fs::write(self.place.incoming_release(), release).unwrap();
        fs::write(self.place.incoming_archive(), archive).unwrap();
    }

    /// A whole run, stopped after a step when one is given.
    fn run(&self, product: Product, version: &str, files: &[(&str, &str)], stop: Option<Step>) -> Result<(), Refusal> {
        let (list, archive) = pack(product.name(), version, files);
        self.run_with(product, &list, &archive, stop)
    }

    fn run_with(&self, product: Product, list: &Value, archive: &[u8], stop: Option<Step>) -> Result<(), Refusal> {
        self.place.recover().unwrap();
        self.offer(&self.signer.sign(&list.to_string()), archive);
        self.place.install_until(product, &[Signer::new().key(), self.signer.key()], |step| Some(step) != stop)
    }

    fn read(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.place.root().join(path)).ok()
    }

    /// Names in the main folder, to see that nothing is left over.
    fn names(&self) -> Vec<String> {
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

const PDF: Product = Product::FastPdf;
const STEPS: [Step; 4] = [Step::Unpacked, Step::StateWritten, Step::OldMovedAway, Step::NewInPlace];

#[test]
fn installs_updates_and_repairs() {
    let bench = Bench::new();
    bench.run(PDF, "1.9.0", &[("FastPdf.exe", "nine"), ("ocr/data.bin", "old data")], None).unwrap();
    assert_eq!(bench.read("FastPdf/ocr/data.bin").unwrap(), "old data");
    bench.run(PDF, "1.10.0", &[("FastPdf.exe", "ten")], None).unwrap();
    assert_eq!(bench.read("FastPdf/FastPdf.exe").unwrap(), "ten");
    assert_eq!(bench.read("FastPdf/ocr/data.bin"), None, "files of the old version are gone");
    fs::write(bench.place.root().join("FastPdf/FastPdf.exe"), "damaged").unwrap();
    bench.run(PDF, "1.10.0", &[("FastPdf.exe", "ten")], None).unwrap();
    assert_eq!(bench.read("FastPdf/FastPdf.exe").unwrap(), "ten");
    assert_eq!(bench.names(), ["FastPdf", "_old", "_state", "_trash"]);
    assert_eq!(fs::read_dir(bench.place.root().join("_trash")).unwrap().count(), 0);
}

#[test]
fn a_running_program_is_left_alone() {
    let bench = Bench::new();
    bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one"), ("parts/tool.exe", "")], None).unwrap();
    let tool = bench.place.root().join("FastPdf/parts/tool.exe");
    // Both wait for input.
    fs::copy(if cfg!(windows) { r"C:\Windows\System32\cmd.exe" } else { "/bin/bash" }, &tool).unwrap();
    let mut running = Command::new(&tool).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let update = || bench.run(PDF, "2.0.0", &[("FastPdf.exe", "two")], None);
    let (updated, removed) = (update(), bench.place.remove(PDF));
    assert!(running.try_wait().unwrap().is_none());
    running.kill().unwrap();
    running.wait().unwrap();
    assert!(matches!(updated, Err(Refusal::InUse(PDF))) && matches!(removed, Err(Refusal::InUse(PDF))));
    // The version is not noted either, so the old one can still be repaired.
    bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one"), ("parts/tool.exe", "")], None).unwrap();
    update().unwrap();
    assert_eq!(bench.read("FastPdf/FastPdf.exe").unwrap(), "two");
}

#[test]
fn refuses_older_versions_even_after_removal() {
    let bench = Bench::new();
    bench.run(PDF, "1.10.0", &[("FastPdf.exe", "ten")], None).unwrap();
    let older = |bench: &Bench| bench.run(PDF, "1.9.9", &[("FastPdf.exe", "nine")], None);
    assert!(matches!(older(&bench), Err(Refusal::Older { .. })));
    let other = bench.run(PDF, "1.10.0", &[("FastPdf.exe", "other")], None);
    assert!(matches!(other, Err(Refusal::SameVersionDiffers)));
    assert_eq!(bench.read("FastPdf/FastPdf.exe").unwrap(), "ten");

    bench.place.recover().unwrap();
    bench.place.remove(PDF).unwrap();
    assert_eq!(bench.read("FastPdf/FastPdf.exe"), None);
    assert!(matches!(bench.place.remove(PDF), Err(Refusal::NotInstalled(_))));
    assert!(matches!(older(&bench), Err(Refusal::Older { .. })));
    bench.run(PDF, "1.10.0", &[("FastPdf.exe", "ten")], None).unwrap();

    // Without a readable note nobody can tell what is older.
    fs::write(bench.place.root().join("_state/FastPdf.fastsig"), "?").unwrap();
    let newer = bench.run(PDF, "1.11.0", &[("FastPdf.exe", "eleven")], None);
    assert!(matches!(newer, Err(Refusal::StateDamaged(_))));
}

#[test]
fn trouble_reading_the_note_is_not_damage() {
    let bench = Bench::new();
    bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one")], None).unwrap();
    let note = bench.place.root().join("_state/FastPdf.fastsig");
    // A folder of that name cannot be read as a file.
    fs::remove_file(&note).unwrap();
    fs::create_dir(&note).unwrap();
    let update = bench.run(PDF, "2.0.0", &[("FastPdf.exe", "two")], None);
    assert!(matches!(update, Err(Refusal::Files(_))), "{update:?}");
    assert_eq!(bench.read("FastPdf/FastPdf.exe").unwrap(), "one");

    // Longer than any list may be.
    fs::remove_dir(&note).unwrap();
    let too_long = usize::try_from(fastsetup_core::MOST_RELEASE_BYTES).unwrap() + 1;
    fs::write(&note, vec![b'x'; too_long]).unwrap();
    let update = bench.run(PDF, "2.0.0", &[("FastPdf.exe", "two")], None);
    assert!(matches!(update, Err(Refusal::StateDamaged(PDF))), "{update:?}");
}

#[test]
fn a_cut_at_any_point_leaves_one_whole_version() {
    for product in [PDF, Product::FastSetup] {
        let exe = format!("{product}.exe");
        let path = format!("{product}/{exe}");
        for first in STEPS {
            for second in STEPS {
                let bench = Bench::new();
                bench.run(product, "1.0.0", &[(&exe, "one")], None).unwrap();
                bench.run(product, "2.0.0", &[(&exe, "two")], Some(first)).unwrap();
                let is_new = first == Step::NewInPlace;
                bench.place.recover().unwrap();
                assert_eq!(bench.read(&path).unwrap(), if is_new { "two" } else { "one" }, "{first:?}");
                // Once more, cut again, and then to the end.
                bench.run(product, "2.0.0", &[(&exe, "two")], Some(second)).unwrap();
                bench.place.recover().unwrap();
                assert!(bench.read(&path).is_some(), "{first:?} {second:?}");
                bench.run(product, "2.0.0", &[(&exe, "two")], None).unwrap();
                assert_eq!(bench.read(&path).unwrap(), "two");
                assert_eq!(bench.read("FastSetup/FastSetup.old.exe"), None);
            }
        }
    }
}

#[test]
fn a_first_installation_that_is_cut_leaves_nothing_or_all() {
    for step in STEPS {
        let bench = Bench::new();
        bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one")], Some(step)).unwrap();
        bench.place.recover().unwrap();
        assert_eq!(bench.read("FastPdf/FastPdf.exe").is_some(), step == Step::NewInPlace);
        assert!(!bench.place.incoming().exists());
        bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one")], None).unwrap();
    }
}

#[test]
fn trouble_after_the_change_is_not_a_failure() {
    let bench = Bench::new();
    bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one")], None).unwrap();
    let trash = bench.place.root().join("_trash");
    fs::remove_dir(&trash).unwrap();
    fs::write(&trash, "in the way").unwrap();
    bench.run(PDF, "2.0.0", &[("FastPdf.exe", "two")], None).unwrap();
    assert_eq!(bench.read("FastPdf/FastPdf.exe").unwrap(), "two");
    fs::remove_file(&trash).unwrap();
    bench.place.recover().unwrap();
    assert_eq!(bench.read("_old/FastPdf/FastPdf.exe"), None);
}

#[test]
fn write_protected_files_and_links_do_not_count_as_running() {
    let bench = Bench::new();
    bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one")], None).unwrap();
    let file = bench.place.root().join("FastPdf/FastPdf.exe");
    let mut rights = fs::metadata(&file).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&file, rights).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(".", bench.place.root().join("FastPdf/loop")).unwrap();
    bench.run(PDF, "2.0.0", &[("FastPdf.exe", "two")], None).unwrap();
    assert_eq!(bench.read("FastPdf/FastPdf.exe").unwrap(), "two");
}

#[test]
fn removal_is_never_undone() {
    let bench = Bench::new();
    bench.run(PDF, "1.0.0", &[("FastPdf.exe", "one")], None).unwrap();
    bench.run(PDF, "2.0.0", &[("FastPdf.exe", "two")], Some(Step::NewInPlace)).unwrap();
    bench.place.recover().unwrap();
    bench.place.remove(PDF).unwrap();
    bench.place.recover().unwrap();
    assert_eq!(bench.read("FastPdf/FastPdf.exe"), None);
    assert!(matches!(bench.place.remove(Product::FastSetup), Err(Refusal::IsFastSetup)));
}

#[test]
fn only_signed_bytes_are_taken() {
    let bench = Bench::new();
    let (list, archive) = pack("FastPdf", "1.0.0", &[("FastPdf.exe", "one")]);
    let good = bench.signer.sign(&list.to_string());
    let attempt = |release: &[u8], archive: &[u8]| {
        bench.place.recover().unwrap();
        bench.offer(release, archive);
        let result = bench.place.install(PDF, &[bench.signer.key()]);
        assert_eq!(result.is_ok(), bench.place.program(PDF).exists());
        assert!(result.is_ok() || !bench.place.root().join("_state").exists());
        result
    };
    // A stranger's signature, and no known key at all.
    assert!(matches!(attempt(&Signer::new().sign(&list.to_string()), &archive), Err(Refusal::Signature)));
    // Any changed or missing byte of the list. Every seventh, because each one costs a file operation.
    for at in (0..good.len()).step_by(7) {
        let mut bad = good.clone();
        bad[at] ^= 1;
        assert!(matches!(attempt(&bad, &archive), Err(Refusal::Signature)), "{at}");
        assert!(matches!(attempt(&good[..at], &archive), Err(Refusal::Signature)), "{at}");
    }
    assert!(attempt(&[&good[..], b" "].concat(), &archive).is_err());
    let upper = String::from_utf8(good.clone()).unwrap();
    let (first, rest) = upper.split_at(FIRST_LINE.len() + 128);
    let upper = first.to_uppercase().replace("FAST-RELEASE-1", "fast-release-1") + rest;
    assert!(matches!(attempt(upper.as_bytes(), &archive), Err(Refusal::Signature)));
    // Any changed, missing or added byte of the archive.
    for at in 0..archive.len() {
        let mut bad = archive.clone();
        bad[at] ^= 1;
        assert!(matches!(attempt(&good, &bad), Err(Refusal::Content)), "{at}");
    }
    assert!(matches!(attempt(&good, &archive[1..]), Err(Refusal::Content)));
    assert!(matches!(attempt(&good, &[&archive[..], b"x"].concat()), Err(Refusal::Content)));
    attempt(&good, &archive).unwrap();
}

#[test]
fn no_known_key_means_nothing_is_installed() {
    let bench = Bench::new();
    let (list, archive) = pack("FastPdf", "1.0.0", &[("FastPdf.exe", "one")]);
    bench.offer(&bench.signer.sign(&list.to_string()), &archive);
    assert!(matches!(bench.place.install(PDF, &[]), Err(Refusal::Signature)));
}

#[test]
fn mistakes_in_a_signed_list_do_no_harm() {
    let long = "x".repeat(201);
    let paths = [
        "",
        "/a",
        "a/",
        "a//b",
        "../a",
        "a/../b",
        "./a",
        "a\\b",
        "C:a",
        "a:b",
        "a b",
        " a",
        "a.",
        ".a",
        "CON",
        "nul.txt",
        "x/Com1.dll",
        "lpt9",
        "中.txt",
        &long,
    ];
    for path in paths {
        let bench = Bench::new();
        let result = bench.run(PDF, "1.0.0", &[(path, "x")], None);
        assert!(matches!(result, Err(Refusal::Unreadable)), "{path}: {result:?}");
        assert!(!bench.place.program(PDF).exists());
    }

    let bench = Bench::new();
    let fails = |product, list: &Value, archive: &[u8]| bench.run_with(product, list, archive, None).unwrap_err();
    let is_unreadable = |change: &dyn Fn(&mut Value)| {
        let (mut list, archive) = pack("FastPdf", "1.0.0", &[("a", "x"), ("b", "y")]);
        change(&mut list);
        assert!(matches!(fails(PDF, &list, &archive), Refusal::Unreadable), "{list}");
    };
    for version in ["1.0", "1.0.0.0", "01.0.0", "1.0.0-beta", "1.0.+1", "1..0", "", "1.0.9999999"] {
        is_unreadable(&|list| list["version"] = version.into());
    }
    is_unreadable(&|list| list["files"][1]["path"] = "A".into());
    is_unreadable(&|list| list["files"][1]["offset"] = u64::MAX.into());
    is_unreadable(&|list| list["files"][1]["packed"] = 1_000_000.into());
    is_unreadable(&|list| list["files"][1]["size"] = u64::MAX.into());
    is_unreadable(&|list| list["files"] = json!([]));
    is_unreadable(&|list| list["product"] = "Other".into());
    is_unreadable(&|list| list["product"] = json!({"FastPdf": null}));
    // Two files out of the same bytes.
    is_unreadable(&|list| list["files"][1]["offset"] = list["files"][0]["offset"].clone());
    is_unreadable(&|list| list["new_rule"] = true.into());

    let (list, archive) = pack("FastEdit", "1.0.0", &[("a", "x")]);
    assert!(matches!(fails(PDF, &list, &archive), Refusal::OtherProduct));
    let (list, archive) = pack("FastSetup", "1.0.0", &[("FastSetup.exe", "x"), ("b", "y")]);
    assert!(matches!(fails(Product::FastSetup, &list, &archive), Refusal::Unreadable));

    // More packed bytes than the file needs.
    let (mut list, mut archive) = pack("FastPdf", "1.0.0", &[("a", "four")]);
    archive.push(0);
    list["archive"] = json!({"size": archive.len(), "sha256": fingerprint(&archive)});
    list["files"][0]["packed"] = (list["files"][0]["packed"].as_u64().unwrap() + 1).into();
    assert!(matches!(bench.run_with(PDF, &list, &archive, None), Err(Refusal::Content)));

    // A file that unpacks to more, less or something else than announced.
    for (field, value) in [("size", json!(3)), ("size", json!(5)), ("sha256", json!("0".repeat(64)))] {
        let (mut list, archive) = pack("FastPdf", "1.0.0", &[("a", "four")]);
        list["files"][0][field] = value;
        assert!(matches!(fails(PDF, &list, &archive), Refusal::Content));
    }
    assert!(!bench.place.program(PDF).exists());
}
