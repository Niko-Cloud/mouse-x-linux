//! Checks against the real Steam install on the developer's machine.
//! Skipped unless MOUSEX_IT=1, because CI has no Mouse X (and must never have
//! its files). Run with: MOUSEX_IT=1 cargo test -p mousex-core --test real_install

use mousex_core::decode::decode_avif;
use mousex_core::{Catalog, PointerData, PointerState, paths};

fn enabled() -> bool {
    std::env::var_os("MOUSEX_IT").is_some()
}

#[test]
fn miku_arrow_is_8_frames_of_67ms() {
    if !enabled() {
        return;
    }
    let catalog = Catalog::discover(&paths::home_dir().expect("home")).expect("install");
    let Ok(entry) = catalog.find("3744248196") else {
        eprintln!("Workshop 3744248196 not subscribed; skipping");
        return;
    };
    let skin = entry.load().expect("load");
    let arrow = &skin.variants[0].pointers[&PointerState::Arrow];
    let PointerData::Avif(bytes) = &arrow.data else {
        panic!("expected AVIF");
    };
    let anim = decode_avif(bytes).expect("decode");
    assert_eq!(anim.frames.len(), 8);
    assert!(anim.frames.iter().all(|f| f.delay_ms == 67));
    assert_eq!((anim.width(), anim.height()), (32, 32));
}

#[test]
fn truncated_real_avif_fails_cleanly() {
    if !enabled() {
        return;
    }
    let catalog = Catalog::discover(&paths::home_dir().expect("home")).expect("install");
    let Ok(entry) = catalog.find("3744248196") else {
        return;
    };
    let skin = entry.load().expect("load");
    let PointerData::Avif(bytes) = &skin.variants[0].pointers[&PointerState::Arrow].data else {
        panic!("expected AVIF");
    };
    // libavif must reject every cut cleanly (no crash, no hang).
    for cut in (0..bytes.len()).step_by(97) {
        let _ = decode_avif(&bytes[..cut]);
    }
}

#[test]
fn builtin_skins_come_from_the_exe() {
    if !enabled() {
        return;
    }
    let catalog = Catalog::discover(&paths::home_dir().expect("home")).expect("install");
    let duck = catalog.find("builtin:Duck").expect("Duck listed");
    let skin = duck.load().expect("Duck parses despite its stray field");
    assert_eq!(skin.name, "Ducky");
    assert_eq!(skin.global_scale, 3.0);
    assert!(matches!(
        skin.variants[0].pointers[&PointerState::Arrow].data,
        PointerData::Gif(_)
    ));
    let punk = catalog
        .find("builtin:CyberspacePunk")
        .expect("listed")
        .load()
        .expect("parse");
    assert!(matches!(
        punk.variants[0].pointers[&PointerState::Arrow].data,
        PointerData::Reactive(_)
    ));
}

#[test]
fn every_skin_converts_except_procedural() {
    if !enabled() {
        return;
    }
    use mousex_core::convert::{Options, convert};
    let catalog = Catalog::discover(&paths::home_dir().expect("home")).expect("install");
    for entry in &catalog.entries {
        let skin = entry.load().expect("parse");
        let result = convert(&skin, &skin.variants[0], &Options::default());
        if entry.id.to_string() == "builtin:Bouncy" {
            assert!(result.is_err(), "Bouncy is procedural");
        } else {
            let out = result.unwrap_or_else(|e| panic!("{}: {e}", entry.id));
            assert!(
                out.cursors.contains_key(&PointerState::Arrow),
                "{}",
                entry.id
            );
        }
    }
}
