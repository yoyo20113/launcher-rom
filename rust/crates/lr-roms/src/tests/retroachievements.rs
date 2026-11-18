//! Port de test/retroachievements.js : empreintes des ROMs + recherche du jeu + lecture des succès (faux serveur).

use crate::http::{fn_http, HttpResponse};
use crate::retroachievements::{hash_rom, n64_to_big_endian, RetroAchievements};
use crate::util::{basename, join};
use lr_base::{Game, Store};
use md5::{Digest, Md5};
use serde_json::json;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

fn md5(b: &[u8]) -> String {
    Md5::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}
/// Octets pseudo-aléatoires (sans dépendance).
fn random(n: usize) -> Vec<u8> {
    static SEED: AtomicU64 = AtomicU64::new(0x9E3779B97F4A7C15);
    let mut s = SEED.fetch_add(0x632BE59BD9B4E019, Ordering::SeqCst) ^ (n as u64);
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            (s >> 24) as u8
        })
        .collect()
}

#[test]
fn retro_achievements() {
    let tmpd = tempfile::tempdir().unwrap();
    let tmp = tmpd.path().to_string_lossy().into_owned();
    let write = |name: &str, buf: &[u8]| -> String {
        let p = join(&tmp, name);
        std::fs::write(&p, buf).unwrap();
        p
    };
    let h = |p: &str, s: &str| hash_rom(Path::new(p), s).unwrap();

    // --- Empreintes ---
    let body = random(32768);
    let nes = write("a.nes", &[b"NES\x1a".to_vec(), vec![0u8; 12], body.clone()].concat());
    assert_eq!(h(&nes, "nes"), Some(md5(&body)), "NES : l'en-tête de 16 octets est ignoré");
    let snes_body = random(8192 * 4);
    assert_eq!(h(&write("a.sfc", &snes_body), "snes"), Some(md5(&snes_body)));
    assert_eq!(h(&write("b.smc", &[vec![0u8; 512], snes_body.clone()].concat()), "snes"), Some(md5(&snes_body)), "SNES : en-tête de 512 octets ignoré");

    let z64 = [vec![0x80, 0x37, 0x12, 0x40], random(1020)].concat();
    let mut v64 = z64.clone();
    for i in (0..v64.len()).step_by(2) {
        v64.swap(i, i + 1);
    }
    let mut n64 = z64.clone();
    for i in (0..n64.len()).step_by(4) {
        n64[i..i + 4].reverse();
    }
    assert!(n64_to_big_endian(&v64) == z64 && n64_to_big_endian(&n64) == z64, "N64 : v64 et n64 remis en z64");
    assert_eq!(h(&write("c.v64", &v64), "n64"), Some(md5(&z64)));

    let gba = random(2048);
    assert_eq!(h(&write("d.gba", &gba), "gba"), Some(md5(&gba)));
    assert_eq!(h(&write("e.iso", &gba), "ps2"), None, "disques : pas d'empreinte");
    assert_eq!(h(&write("f.zip", &gba), "gba"), None, "archives : pas d'empreinte");

    // --- Faux serveur RetroAchievements ---
    let calls = Arc::new(Mutex::new(0usize));
    let gba_file = write("Pokemon Emeraude (France).gba", &gba);
    let gba_md5 = md5(&gba).to_uppercase();
    let server = {
        let calls = calls.clone();
        fn_http(move |u: &str| {
            *calls.lock().unwrap() += 1;
            let url = url::Url::parse(u).unwrap();
            let q = |k: &str| url.query_pairs().find(|(a, _)| a == k).map(|(_, v)| v.into_owned());
            let reply = |v: serde_json::Value| Ok(HttpResponse::json_value(200, &v));
            if q("y").as_deref() != Some("bonne-cle") {
                return Ok(HttpResponse::new(401, "{}"));
            }
            let p = url.path();
            if p.ends_with("API_GetGameList.php") {
                assert_eq!(q("i").as_deref(), Some("5"), "console GBA");
                return reply(json!([
                    { "ID": 1, "Title": "Autre jeu", "Hashes": ["0".repeat(32)] },
                    { "ID": 77, "Title": "Pokémon FireRed Version", "Hashes": ["1".repeat(32)] },
                    { "ID": 515, "Title": "Pokemon Emeraude", "Hashes": [gba_md5] },
                ]));
            }
            if p.ends_with("API_GetGameInfoAndUserProgress.php") {
                if q("g").as_deref() == Some("77") {
                    return reply(json!({ "ID": 77, "Title": "Pokémon FireRed Version", "Achievements": {} }));
                }
                assert_eq!(q("g").as_deref(), Some("515"));
                return reply(json!({
                    "ID": 515, "Title": "Pokemon Emeraude", "ImageIcon": "/Images/000001.png",
                    "Achievements": {
                        "2": { "ID": 2, "Title": "Second", "Description": "d2", "Points": 10, "BadgeName": "222", "DisplayOrder": 2 },
                        "1": { "ID": 1, "Title": "Premier", "Description": "d1", "Points": 5, "BadgeName": "111", "DisplayOrder": 1, "DateEarned": "2026-11-01 10:00:00" },
                    },
                }));
            }
            if p.ends_with("API_GetUserProfile.php") {
                return reply(json!({ "User": "moi", "TotalPoints": 42 }));
            }
            Ok(HttpResponse::new(404, "{}"))
        })
    };

    let store = Store::memory(json!({}));
    let cache = join(&tmp, "cache");
    let ra = RetroAchievements::new(store.clone(), &cache, server);
    let game = Game { path: gba_file.clone(), file: basename(&gba_file).into(), name: "Pokemon Emeraude".into(), system: "gba".into(), ..Default::default() };

    assert_eq!(ra.for_game(&game).status, "nocreds");
    let bad = ra.test("moi", "mauvaise");
    assert!(!bad.ok);
    assert_eq!(bad.error.as_deref(), Some("Pseudo ou clé API refusés par RetroAchievements."));
    assert!(ra.test("moi", "bonne-cle").ok);

    store.update(json!({ "retroAchievements": { "user": "moi", "key": "bonne-cle" } }));
    assert_eq!(ra.for_game(&Game { system: "switch".into(), ..game.clone() }).status, "unsupported");
    assert_eq!(ra.status().user, "moi");
    assert!(ra.status().has_key);

    let r = ra.for_game(&game);
    assert_eq!(r.status, "ok", "{r:?}");
    assert_eq!(r.by.as_deref(), Some("hash"), "retrouvé par empreinte");
    let p = r.progress.as_ref().unwrap();
    assert_eq!(p.total, 2);
    assert_eq!(p.earned, 1);
    assert_eq!(p.earned_points, 5.0);
    assert_eq!(p.points, 15.0);
    assert_eq!(p.achievements.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), vec!["Premier", "Second"], "ordre du site");
    assert!(p.achievements[0].badge.ends_with("/Badge/111.png"));
    assert!(p.achievements[1].badge.ends_with("/Badge/222_lock.png"), "succès verrouillé = image grisée");
    let as_json = serde_json::to_value(&r).unwrap();
    assert_eq!(as_json["earnedPoints"], 5.0, "progression à plat dans la réponse, comme en JS");
    assert_eq!(as_json["status"], "ok");

    // La liste de la console est lue sur disque la seconde fois, la progression gardée en mémoire
    let before = *calls.lock().unwrap();
    ra.for_game(&game);
    assert_eq!(*calls.lock().unwrap(), before, "aucun nouvel appel réseau");

    // Retrouvé par le titre quand l'empreinte ne correspond pas (autre version de la ROM)
    let other = write("Pokemon Emeraude (Europe).gba", &random(2048));
    let by_title = ra.for_game(&Game { path: other.clone(), file: basename(&other).into(), ..game.clone() });
    assert_eq!(by_title.by.as_deref(), Some("title"));

    // Nom français d'une ROM modifiée : retrouvé par le titre anglais
    let frp = write("Pokémon Rouge Feu - ROM Hélio.gba", &random(64));
    let fr = ra.for_game(&Game { path: frp, file: "Pokémon Rouge Feu - ROM Hélio.gba".into(), name: "Pokémon Rouge Feu".into(), ..game.clone() });
    assert_eq!(fr.by.as_deref(), Some("title"));
    assert_eq!(fr.progress.unwrap().id, json!(77));

    let np = write("Inconnu.gba", &random(64));
    assert_eq!(ra.for_game(&Game { path: np, file: "Inconnu.gba".into(), name: "Inconnu".into(), ..game.clone() }).status, "nogame");

    // Clé refusée -> erreur lisible, pas d'exception
    store.update(json!({ "retroAchievements": { "user": "moi", "key": "fausse" } }));
    std::fs::remove_dir_all(&cache).unwrap();
    let bad = ra.for_game(&game);
    assert_eq!(bad.status, "error");
    assert!(bad.error.unwrap().contains("refusés"));

    // ra:save : pseudo et clé vides (sans clé gardée) = effacer
    store.update(json!({ "retroAchievements": { "user": "moi" } }));
    let cleared = ra.save("", "");
    assert!(cleared.ok && cleared.cleared == Some(true));
    assert!(!ra.has_credentials());
}
