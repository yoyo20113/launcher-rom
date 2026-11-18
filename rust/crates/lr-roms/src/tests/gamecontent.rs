//! Port de test/gamecontent.js : « Contenu pour ce jeu » (codes de triche libretro, manuel archive.org) avec un faux serveur.

use crate::gamecontent::{best_name, parse_cht, parse_dat_serials, rom_serial, score_manual, GameContent};
use crate::http::{fn_http, HttpResponse};
use crate::util::{basename, decode_uri_component, join};
use lr_base::{Game, Store};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[test]
fn game_content() {
    let tmpd = tempfile::tempdir().unwrap();
    let tmp = tmpd.path().to_string_lossy().into_owned();
    let write = |name: &str, buf: &[u8]| -> String {
        let p = join(&tmp, name);
        std::fs::create_dir_all(std::path::Path::new(&p).parent().unwrap()).unwrap();
        std::fs::write(&p, buf).unwrap();
        p
    };

    // --- Fichier .cht : rubriques (lignes sans code) et codes ---
    let cht = [
        "cheats = 4",
        "",
        "cheat0_desc = \"Miscellaneous Codes\"",
        "cheat1_desc = \"Max Money\"",
        "cheat1_code = \"94000130+FFFB0000+B2101D40+00000000\"",
        "cheat1_enable = false",
        "cheat2_desc = \"Walk Through Walls\"",
        "cheat2_code = \"1205DAA2+00000200\"",
        "cheat2_enable = false",
        "cheat3_desc = \"Rubrique vide\"",
    ]
    .join("\r\n");
    let parsed = parse_cht(&cht);
    assert_eq!(parsed.count, 2);
    assert_eq!(parsed.groups.iter().map(|g| (g.title.as_str(), g.cheats.len())).collect::<Vec<_>>(), vec![("Miscellaneous Codes", 2)], "une rubrique sans code est ignorée");
    assert_eq!(parsed.groups[0].cheats[0].code, "94000130+FFFB0000+B2101D40+00000000");
    let with_extra = parse_cht("cheats = 1\ncheat0_desc = \"x\"\ncheat0_code = \"1\"\ncheat0_address = \"12\"\n");
    assert_eq!(with_extra.groups[0].cheats[0].extra.as_ref().unwrap()["address"], "12", "réglages en plus gardés");

    // --- Choix du fichier : hacks écartés, bonne région, noms abrégés / collés ---
    let names: Vec<String> = [
        "Pokemon - Black Version (USA, Europe)",
        "Pokemon - Black Version (USA, Europe) (Pokemon - Blaze Black Version (v3.2) (Clean))",
        "Pokemon - Version Noire (France)",
        "Pokemon - Version Or HeartGold (France)",
        "Pokemon - HeartGold Version (USA)",
        "Pokemon - Leaf Green Version (V1.1)(USA)(Code Breaker)",
        "Pokemon (Unknown Version) (Unknown) (Code Breaker)",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    assert_eq!(best_name(&names, "Pokemon - Black Version (USA, Europe)", &[]).as_deref(), Some("Pokemon - Black Version (USA, Europe)"), "pas le hack");
    assert_eq!(best_name(&names, "Pokémon Or HeartGold - ROM Hélio", &[]).as_deref(), Some("Pokemon - Version Or HeartGold (France)"), "nom abrégé + signature");
    assert_eq!(best_name(&names, "Pokemon - LeafGreen Version (USA)", &[]).as_deref(), Some("Pokemon - Leaf Green Version (V1.1)(USA)(Code Breaker)"), "« leafgreen » = « leaf green »");
    assert_eq!(best_name(&names, "Pokemon - FireRed Version (USA, Europe)", &[]), None, "« Pokemon » seul ne suffit pas");

    // --- Code de jeu DS / GBA ---
    let mut nds = vec![0u8; 0x200];
    nds[..9].copy_from_slice(b"POKEMON B");
    nds[0x0c..0x10].copy_from_slice(b"IRBF");
    let nds_file = write("Pokémon Version Noire - ROM Hélio.nds", &nds);
    assert_eq!(rom_serial(&nds_file, "nds").as_deref(), Some("IRBF"));
    assert_eq!(rom_serial(&write("x.iso", &nds), "nds"), None);
    let dat = "game (\n\tname \"Pokemon - Version Noire (France)\"\n\tregion \"France\"\n\tserial \"IRBF\"\n\trom ( name \"x.nds\" serial \"IRBF\" )\n)\n".to_string()
        + "game (\n\tname \"Pokemon - Black Version (USA, Europe)\"\n\tregion \"USA\"\n\tserial \"IRBO\"\n)\n";
    let serials = parse_dat_serials(&dat);
    assert_eq!(serials.len(), 2);
    assert_eq!(serials["IRBF"], vec!["Pokemon - Version Noire (France)"]);
    assert_eq!(serials["IRBO"], vec!["Pokemon - Black Version (USA, Europe)"]);

    // --- Score d'un manuel ---
    let words = vec!["pokemon".to_string(), "black".to_string()];
    let sm = |title: &str| score_manual(&json!({ "identifier": "x", "title": title, "collection": ["manuals"] }), &words, "nds");
    assert!(sm("Pokémon Black manual (USA)").unwrap() > sm("Nintendo Pokemon Black Version 2 45496742010 User's Manual").unwrap_or(0.0), "le plus proche du titre");
    assert_eq!(sm("Pokemon Black Player's Guide"), None, "un guide n'est pas un manuel");
    assert_eq!(sm("Pokemon Black Game Boy Advance Manual"), None, "manuel d'une autre console");
    assert_eq!(sm("Pokemon Red manual"), None, "tous les mots du titre");

    // --- De bout en bout avec un faux serveur ---
    let calls: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![]));
    let http = {
        let calls = calls.clone();
        let names = names.clone();
        let cht = cht.clone();
        let dat = dat.clone();
        fn_http(move |url: &str| {
            calls.lock().unwrap().push(url.to_string());
            let reply = |v: Value| HttpResponse::json_value(200, &v);
            let text = |t: &str| HttpResponse::new(200, t.to_string());
            Ok(if url.ends_with("/contents/cht") {
                reply(json!([{ "name": "Nintendo - Nintendo DS", "sha": "abc" }]))
            } else if url.contains("/git/trees/abc") {
                reply(json!({ "tree": names.iter().map(|n| json!({ "type": "blob", "path": format!("{n}.cht") })).collect::<Vec<_>>() }))
            } else if url.contains("Version%20Noire%20(France).cht") {
                text(&cht)
            } else if url.contains("metadat/no-intro") {
                text(&dat)
            } else if url.contains("advancedsearch.php") {
                let q = url.split("q=").nth(1).unwrap().split('&').next().unwrap();
                let q = decode_uri_component(q).unwrap();
                let docs = if q.contains("black") { json!([{ "identifier": "ds-pokemon-black", "title": "Pokémon Black manual (USA)", "collection": ["manuals"] }]) } else { json!([]) };
                reply(json!({ "response": { "docs": docs } }))
            } else if url.contains("/services/img/") {
                text("jpeg")
            } else if url.contains("/metadata/ds-pokemon-black") {
                reply(json!({ "files": [{ "name": "DS_Pokemon_Black_text.pdf", "source": "derivative" }, { "name": "DS_Pokemon_Black.pdf", "source": "original" }] }))
            } else if url.contains("/download/ds-pokemon-black/DS_Pokemon_Black.pdf") {
                text("%PDF-1.4")
            } else {
                HttpResponse::new(404, "")
            })
        })
    };
    let store = Store::memory(json!({}));
    let cache_dir = join(&tmp, "cache");
    let gc = GameContent::new(store.clone(), &cache_dir, http);
    let game = Game { system: "nds".into(), path: nds_file.clone(), file: basename(&nds_file).to_string(), name: "Pokémon Version Noire".into(), ..Default::default() };

    let c = gc.cheats(&game);
    assert_eq!(c.status, "ok", "{c:?}");
    assert_eq!(c.name.as_deref(), Some("Pokemon - Version Noire (France)"), "nom exact d'après le code de jeu IRBF");
    assert_eq!(c.count, Some(2));

    let m = gc.manual(&game);
    assert_eq!(m.status, "ok", "{m:?}");
    assert_eq!(m.id.as_deref(), Some("ds-pokemon-black"), "manuel cherché avec le nom anglais (IRBO)");
    assert!(m.thumb.as_deref().unwrap().starts_with("file:"), "vignette locale");

    let f = gc.manual_file(&game, m.id.as_deref().unwrap()).unwrap();
    assert_eq!(std::fs::read_to_string(f.file.unwrap()).unwrap(), "%PDF-1.4", "le PDF original est téléchargé");

    // Tout est gardé : aucune nouvelle requête
    let before = calls.lock().unwrap().len();
    gc.cheats(&game);
    gc.manual(&game);
    gc.manual_file(&game, "ds-pokemon-black").unwrap();
    assert_eq!(calls.lock().unwrap().len(), before, "cache disque");

    // Hors ligne : le cache suffit
    let offline = GameContent::new(store.clone(), &cache_dir, fn_http(|_| Err(anyhow::anyhow!("hors ligne"))));
    assert_eq!(offline.cheats(&game).count, Some(2));

    // PDF posé à côté de la ROM : prioritaire
    write("Pokémon Version Noire - ROM Hélio.pdf", b"%PDF-local");
    assert_eq!(gc.manual(&game).source.as_deref(), Some("local"));
    // PDF choisi à la main
    let chosen = write("autre/manuel.pdf", b"%PDF-choisi");
    gc.set_manual(&game.path, Some(&chosen));
    let mm = gc.manual(&game);
    assert_eq!(mm.file.as_deref(), Some(chosen.as_str()));
    assert_eq!(mm.custom, Some(true));
    gc.set_manual(&game.path, None);
    assert!(store.raw("manuals").unwrap().get(&game.path).is_none());

    // Console sans base de triches
    let wiiu = Game { system: "wiiu".into(), path: "x.wua".into(), file: "x.wua".into(), ..Default::default() };
    assert_eq!(gc.cheats(&wiiu).status, "unsupported");
}
