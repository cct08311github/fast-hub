//! What is installed, what a folder offers, and the line for FastHub.
use std::{
    fs,
    path::{Path, PathBuf},
};

use fastsetup_core::{look, no_updates, updates, Installed, Kind, Look, Product, Refusal, Step, Version};

mod common;
use common::*;

fn version(text: &str) -> Version {
    Version::try_from(text.to_owned()).unwrap()
}

fn is(text: &str) -> Installed {
    Installed::Version(version(text))
}

/// The program file and one more, both made of the version.
fn install(bench: &Bench, product: Product, text: &str, stop: Option<Step>) {
    let exe = format!("{product}.exe");
    let data = [(exe.as_str(), text)];
    bench.run(product, text, &data, stop).unwrap();
}

fn installed(bench: &Bench, product: Product) -> Installed {
    bench.place.installed(product).unwrap()
}

fn folder(bench: &Bench) -> PathBuf {
    let folder = bench.place.root().join("releases");
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// Puts a release with its archive into the folder, under the given name.
fn put(bench: &Bench, name: &str, product: Product, text: &str, content: &str) {
    let exe = format!("{product}.exe");
    let (list, archive) = pack(product.name(), text, &[(&exe, content)]);
    fs::write(folder(bench).join(format!("{name}.fastsig")), bench.signer.sign(&list.to_string())).unwrap();
    fs::write(folder(bench).join(format!("{name}.zip")), archive).unwrap();
}

fn looked(bench: &Bench, folder: Option<&Path>) -> Look {
    look(&bench.place, folder, &[bench.signer.key()])
}

#[test]
fn tells_what_is_installed() {
    for product in [PDF, Product::FastSetup] {
        let bench = Bench::new();
        let exe = bench.place.root().join(format!("{product}/{product}.exe"));
        assert_eq!(installed(&bench, product), Installed::No);
        install(&bench, product, "1.0.0", None);
        assert_eq!(installed(&bench, product), is("1.0.0"));

        // The same size, other content; another size; no file at all.
        for content in [Some("1.0.1"), Some("1.0.0 and more"), Some(""), None] {
            match content {
                Some(content) => fs::write(&exe, content).unwrap(),
                None => fs::remove_file(&exe).unwrap(),
            }
            let expected = match (product, content) {
                // FastSetup is its one file.
                (Product::FastSetup, None) => Installed::No,
                _ => Installed::Unclear,
            };
            assert_eq!(installed(&bench, product), expected, "{content:?}");
        }
        fs::create_dir(&exe).unwrap();
        assert_eq!(installed(&bench, product), Installed::Unclear);
    }
}

#[test]
fn the_note_decides() {
    let bench = Bench::new();
    install(&bench, PDF, "1.0.0", None);
    let note = bench.place.root().join("_state/FastPdf.fastsig");
    let good = fs::read(&note).unwrap();

    fs::remove_file(&note).unwrap();
    assert_eq!(installed(&bench, PDF), Installed::Unclear, "no note");
    fs::write(&note, "?").unwrap();
    assert!(matches!(bench.place.installed(PDF), Err(Refusal::StateDamaged(PDF))));
    fs::remove_file(&note).unwrap();
    fs::create_dir(&note).unwrap();
    assert!(matches!(bench.place.installed(PDF), Err(Refusal::Files(_))));
    fs::remove_dir(&note).unwrap();

    // A note whose list has no program file.
    let (list, _) = pack("FastPdf", "1.0.0", &[("other.exe", "1.0.0")]);
    fs::write(&note, bench.signer.sign(&list.to_string())).unwrap();
    assert_eq!(installed(&bench, PDF), Installed::Unclear);

    fs::write(&note, good).unwrap();
    assert_eq!(installed(&bench, PDF), is("1.0.0"));
    // Removed: the note stays, but nothing is there.
    bench.place.remove(PDF).unwrap();
    assert_eq!(installed(&bench, PDF), Installed::No);
}

#[test]
fn a_cut_is_unclear_until_it_is_put_right() {
    use Installed::{No, Unclear};
    for product in [PDF, Product::FastSetup] {
        // Before and after `recover`.
        let update = [
            (Step::Unpacked, is("1.0.0"), is("1.0.0")),
            (Step::StateWritten, Unclear, Unclear),
            (Step::OldMovedAway, Unclear, Unclear),
            (Step::NewInPlace, is("2.0.0"), is("2.0.0")),
        ];
        for (step, before, after) in update {
            let bench = Bench::new();
            install(&bench, product, "1.0.0", None);
            install(&bench, product, "2.0.0", Some(step));
            assert_eq!(installed(&bench, product), before, "{step:?}");
            bench.place.recover().unwrap();
            assert_eq!(installed(&bench, product), after, "{step:?}");
        }
        for step in STEPS {
            let bench = Bench::new();
            install(&bench, product, "1.0.0", Some(step));
            let expected = if step == Step::NewInPlace { is("1.0.0") } else { No };
            assert_eq!(installed(&bench, product), expected, "{step:?}");
            bench.place.recover().unwrap();
            assert_eq!(installed(&bench, product), expected, "{step:?}");
        }
    }
}

#[test]
fn offers_the_newest_of_each_in_a_fixed_order() {
    let bench = Bench::new();
    put(&bench, "FastVault-1.0.0", Product::FastVault, "1.0.0", "v");
    put(&bench, "FastPdf-1.10.0", PDF, "1.10.0", "ten");
    put(&bench, "FastPdf-1.9.0", PDF, "1.9.0", "nine");
    put(&bench, "FastHub-1.0.0", Product::FastHub, "1.0.0", "h");
    fs::rename(folder(&bench).join("FastHub-1.0.0.fastsig"), folder(&bench).join("FastHub-1.0.0.FastSig")).unwrap();
    fs::write(folder(&bench).join("read me.txt"), "?").unwrap();
    let look = looked(&bench, Some(&folder(&bench)));
    assert!(look.unusable.is_empty(), "{:?}", look.unusable);
    let products: Vec<_> = look.offers.iter().map(|offer| offer.product).collect();
    assert_eq!(products, [Product::FastHub, PDF, Product::FastVault]);
    let pdf = look.offers[1].release.as_ref().unwrap();
    assert_eq!(pdf.release.version, version("1.10.0"));
    assert_eq!(pdf.archive, folder(&bench).join("FastPdf-1.10.0.zip"));
    let signed = fs::read(folder(&bench).join("FastPdf-1.10.0.fastsig")).unwrap();
    assert_eq!(pdf.release.bytes(), signed);
    assert!(look.offers.iter().all(|offer| matches!(offer.kind, Kind::New)));
    assert!(look.offers.iter().all(|offer| offer.installed == Some(Installed::No)));
}

#[test]
fn every_kind_of_offer() {
    let bench = Bench::new();
    let kind_of = |bench: &Bench| {
        let mut look = looked(bench, Some(&folder(bench)));
        assert_eq!(look.offers.len(), 1);
        look.offers.remove(0)
    };
    install(&bench, PDF, "1.1.0", None);
    let alone = kind_of(&bench);
    assert!(matches!(alone.kind, Kind::Alone) && alone.release.is_none());
    assert_eq!(alone.installed, Some(is("1.1.0")));

    // Older than what is installed, also without its archive: the version is asked first.
    put(&bench, "a", PDF, "1.0.0", "1.0.0");
    assert!(matches!(kind_of(&bench).kind, Kind::Refused(Refusal::Older { .. })));
    fs::remove_file(folder(&bench).join("a.zip")).unwrap();
    assert!(matches!(kind_of(&bench).kind, Kind::Refused(Refusal::Older { .. })));

    put(&bench, "a", PDF, "1.1.0", "other");
    assert!(matches!(kind_of(&bench).kind, Kind::Refused(Refusal::SameVersionDiffers)));
    put(&bench, "a", PDF, "1.1.0", "1.1.0");
    assert!(matches!(kind_of(&bench).kind, Kind::Repair));
    put(&bench, "a", PDF, "1.2.0", "1.2.0");
    assert!(matches!(kind_of(&bench).kind, Kind::Update));
    fs::remove_file(folder(&bench).join("a.zip")).unwrap();
    assert!(matches!(kind_of(&bench).kind, Kind::NoArchive));
    fs::create_dir(folder(&bench).join("a.zip")).unwrap();
    assert!(matches!(kind_of(&bench).kind, Kind::NoArchive));
    fs::remove_dir(folder(&bench).join("a.zip")).unwrap();

    put(&bench, "a", PDF, "1.2.0", "1.2.0");
    fs::write(bench.place.root().join("FastPdf/FastPdf.exe"), "damaged").unwrap();
    let unclear = kind_of(&bench);
    assert!(matches!(unclear.kind, Kind::Finish));
    assert_eq!(unclear.installed, Some(Installed::Unclear));

    fs::write(bench.place.root().join("_state/FastPdf.fastsig"), "?").unwrap();
    let damaged = kind_of(&bench);
    assert!(matches!(damaged.kind, Kind::Refused(Refusal::StateDamaged(PDF))));
    assert_eq!(damaged.installed, None);
    // The same when the folder has nothing for it: not taken as "not installed".
    fs::remove_file(folder(&bench).join("a.fastsig")).unwrap();
    let damaged = kind_of(&bench);
    assert!(matches!(damaged.kind, Kind::Refused(Refusal::StateDamaged(PDF))) && damaged.release.is_none());
}

#[test]
fn tells_which_releases_cannot_be_used() {
    let bench = Bench::new();
    put(&bench, "good", PDF, "1.0.0", "1.0.0");
    let (list, _) = pack("FastHub", "1.0.0", &[("FastHub.exe", "h")]);
    fs::write(folder(&bench).join("b stranger.fastsig"), Signer::new().sign(&list.to_string())).unwrap();
    fs::create_dir(folder(&bench).join("a folder.fastsig")).unwrap();
    let look = looked(&bench, Some(&folder(&bench)));
    assert_eq!(look.offers.len(), 1);
    let names: Vec<_> = look.unusable.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["a folder.fastsig", "b stranger.fastsig"]);
    // Not of the kind "other", which is for FastSetup's own words: the Windows part notes this one in the log.
    assert!(matches!(&look.unusable[0].1, Refusal::Files(error) if error.kind() == std::io::ErrorKind::InvalidInput));
    assert!(matches!(look.unusable[1].1, Refusal::Signature));
}

#[test]
fn without_a_folder_only_what_is_installed() {
    let bench = Bench::new();
    assert!(looked(&bench, None).offers.is_empty());
    install(&bench, PDF, "1.0.0", None);
    put(&bench, "h", Product::FastHub, "1.0.0", "h");
    let look = looked(&bench, None);
    assert_eq!(look.offers.len(), 1);
    assert!(matches!(look.offers[0].kind, Kind::Alone));
    assert!(look.trouble.is_none());
    // A folder that cannot be listed: told, and what is installed is still there.
    let missing = bench.place.root().join("not there");
    let look = looked(&bench, Some(&missing));
    assert_eq!(look.trouble.map(|error| error.kind()), Some(std::io::ErrorKind::NotFound));
    assert!(look.unusable.is_empty());
    assert_eq!(look.offers.len(), 1);
    assert_eq!((look.offers[0].product, look.offers[0].installed), (PDF, Some(is("1.0.0"))));
}

#[test]
fn the_line_for_fast_hub() {
    let bench = Bench::new();
    install(&bench, PDF, "1.8.0", None);
    install(&bench, Product::FastHub, "1.0.0", None);
    fs::write(bench.place.root().join("FastHub/FastHub.exe"), "?").unwrap();
    install(&bench, Product::FastEdit, "1.0.0", None);
    put(&bench, "p", PDF, "1.9.0", "1.9.0");
    put(&bench, "h", Product::FastHub, "1.0.0", "1.0.0");
    put(&bench, "e", Product::FastEdit, "1.0.0", "1.0.0");
    put(&bench, "v", Product::FastVault, "1.0.0", "v");
    let line = updates(&looked(&bench, Some(&folder(&bench))));
    assert_eq!(
        line,
        r#"{"format":1,"updates":[{"product":"FastHub","from":null,"to":"1.0.0"},{"product":"FastPdf","from":"1.8.0","to":"1.9.0"}]}"#
    );
    // Without the folder nothing finishes FastHub.
    assert_eq!(updates(&looked(&bench, None)), r#"{"format":1,"updates":[],"unclear":1}"#);
    assert_eq!(no_updates("no-folder"), r#"{"format":1,"problem":"no-folder"}"#);
    assert_eq!(no_updates("unreadable"), r#"{"format":1,"problem":"unreadable"}"#);
}

#[test]
fn the_line_counts_the_releases_that_cannot_be_used() {
    let bench = Bench::new();
    let line = || updates(&looked(&bench, Some(&folder(&bench))));
    // One older than what is installed is not counted.
    install(&bench, PDF, "1.1.0", None);
    put(&bench, "p", PDF, "1.0.0", "1.0.0");
    assert_eq!(line(), r#"{"format":1,"updates":[]}"#);
    // Counted: the same version with other content, one without its archive, and one that is not signed.
    put(&bench, "p", PDF, "1.1.0", "other");
    put(&bench, "h", Product::FastHub, "1.0.0", "h");
    fs::remove_file(folder(&bench).join("h.zip")).unwrap();
    fs::write(folder(&bench).join("x.fastsig"), "?").unwrap();
    assert_eq!(line(), r#"{"format":1,"updates":[],"unusable":3}"#);
    // What is installed and unclear, with nothing in the folder for it, is no release.
    fs::remove_file(folder(&bench).join("p.fastsig")).unwrap();
    fs::write(bench.place.root().join("_state/FastPdf.fastsig"), "?").unwrap();
    assert_eq!(line(), r#"{"format":1,"updates":[],"unclear":1,"unusable":2}"#);
    for number in 0..1000 {
        fs::write(folder(&bench).join(format!("{number}.fastsig")), "?").unwrap();
    }
    assert_eq!(line(), r#"{"format":1,"updates":[],"unclear":1,"unusable":999}"#);
}

#[test]
fn the_installed_version_without_its_archive_is_not_counted() {
    let bench = Bench::new();
    let line = || updates(&looked(&bench, Some(&folder(&bench))));
    install(&bench, PDF, "1.1.0", None);
    put(&bench, "p", PDF, "1.1.0", "1.1.0");
    fs::remove_file(folder(&bench).join("p.zip")).unwrap();
    assert_eq!(line(), r#"{"format":1,"updates":[]}"#);
    // A newer one without its archive cannot be used.
    put(&bench, "p", PDF, "1.2.0", "1.2.0");
    fs::remove_file(folder(&bench).join("p.zip")).unwrap();
    assert_eq!(line(), r#"{"format":1,"updates":[],"unusable":1}"#);
}

#[test]
fn what_is_unclear_is_told_when_nothing_finishes_it() {
    let bench = Bench::new();
    let line = || updates(&looked(&bench, Some(&folder(&bench))));
    let one = r#"{"format":1,"updates":[],"unclear":1}"#;
    install(&bench, PDF, "1.1.0", None);
    fs::write(bench.place.root().join("FastPdf/FastPdf.exe"), "damaged").unwrap();
    // Nothing in the folder for it.
    assert_eq!(line(), one);
    // Only an older one.
    put(&bench, "p", PDF, "1.0.0", "1.0.0");
    assert_eq!(line(), one);
    // Without its archive: counted once, not as unusable as well.
    put(&bench, "p", PDF, "1.1.0", "1.1.0");
    fs::remove_file(folder(&bench).join("p.zip")).unwrap();
    assert_eq!(line(), one);
    // One that finishes it is listed and not counted.
    put(&bench, "p", PDF, "1.1.0", "1.1.0");
    assert_eq!(line(), r#"{"format":1,"updates":[{"product":"FastPdf","from":null,"to":"1.1.0"}]}"#);
}

#[test]
fn a_state_that_cannot_be_read_is_unclear() {
    let bench = Bench::new();
    let line = || updates(&looked(&bench, Some(&folder(&bench))));
    install(&bench, PDF, "1.1.0", None);
    let note = bench.place.root().join("_state/FastPdf.fastsig");
    fs::remove_file(&note).unwrap();
    fs::create_dir(&note).unwrap();
    assert_eq!(line(), r#"{"format":1,"updates":[],"unclear":1}"#);
    put(&bench, "p", PDF, "1.2.0", "1.2.0");
    assert_eq!(line(), r#"{"format":1,"updates":[],"unclear":1}"#);
}

#[test]
fn every_listed_file_must_be_there() {
    let bench = Bench::new();
    let files = [("FastPdf.exe", "program"), ("ocr/data.bin", "data")];
    bench.run(PDF, "1.0.0", &files, None).unwrap();
    let data = bench.place.root().join("FastPdf/ocr/data.bin");
    // Other files are not read: the size is what counts. Files that are not listed do no harm.
    fs::write(&data, "DATA").unwrap();
    fs::write(bench.place.root().join("FastPdf/added.txt"), "?").unwrap();
    assert_eq!(installed(&bench, PDF), is("1.0.0"));
    fs::write(&data, "longer").unwrap();
    assert_eq!(installed(&bench, PDF), Installed::Unclear);
    fs::remove_file(&data).unwrap();
    assert_eq!(installed(&bench, PDF), Installed::Unclear);
    fs::create_dir(&data).unwrap();
    assert_eq!(installed(&bench, PDF), Installed::Unclear);
    fs::remove_dir(&data).unwrap();
    #[cfg(unix)]
    {
        let elsewhere = bench.place.root().join("elsewhere");
        fs::write(&elsewhere, "data").unwrap();
        std::os::unix::fs::symlink(&elsewhere, &data).unwrap();
        assert_eq!(installed(&bench, PDF), Installed::Unclear, "a link");
        fs::remove_file(&data).unwrap();
    }
    fs::remove_dir(bench.place.root().join("FastPdf/ocr")).unwrap();
    fs::write(bench.place.root().join("FastPdf/ocr"), "in the way").unwrap();
    assert_eq!(installed(&bench, PDF), Installed::Unclear);

    // Cut after the note: the program file is the same in both versions, but another one is not.
    let bench = Bench::new();
    bench.run(PDF, "1.0.0", &files, None).unwrap();
    let newer = [("FastPdf.exe", "program"), ("ocr/data.bin", "more data")];
    bench.run(PDF, "2.0.0", &newer, Some(Step::StateWritten)).unwrap();
    bench.place.recover().unwrap();
    assert_eq!(installed(&bench, PDF), Installed::Unclear);
}

#[test]
fn of_one_version_the_release_with_its_archive_counts() {
    let bench = Bench::new();
    put(&bench, "a", PDF, "1.0.0", "1.0.0");
    put(&bench, "b", PDF, "1.0.0", "1.0.0");
    fs::remove_file(folder(&bench).join("a.zip")).unwrap();
    let look = looked(&bench, Some(&folder(&bench)));
    assert!(matches!(look.offers[0].kind, Kind::New));
    assert_eq!(look.offers[0].release.as_ref().unwrap().archive, folder(&bench).join("b.zip"));
    // A newer one without its archive still hides an older one.
    put(&bench, "c", PDF, "1.1.0", "1.1.0");
    fs::remove_file(folder(&bench).join("c.zip")).unwrap();
    assert!(matches!(looked(&bench, Some(&folder(&bench))).offers[0].kind, Kind::NoArchive));
}
