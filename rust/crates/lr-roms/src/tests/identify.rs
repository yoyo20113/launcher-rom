//! Port de test/identify.js : contenu des ROMs (en-têtes, CRC), listes officielles, noms de fichiers piégeux.
//! Tout est fabriqué ici (fausses ROMs, fausses listes No-Intro / Redump) : aucun téléchargement.

use crate::coverdb::CoverDb;
use crate::gamedb::{norm_serial, parse_dat, GameDb};
use crate::http::{fn_http, HttpResponse, SharedHttp};
use crate::identify::{By, Identifier};
use crate::romid::{crc32, hex8, read_rom_info, seven_zip_entries, sniff_system, RomInfo};
use crate::scanner::{scan_library, RomFolder, ScanOptions};
use crate::util::{basename, decode_uri_component, join};
use lr_base::titlematch::{title_key, TitleEntry, TitleIndex};
use lr_base::{Game, Progress, Store};
use serde_json::json;
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn filled(size: usize, seed: usize) -> Vec<u8> {
    (0..size).map(|i| ((i * 31 + seed * 7) & 0xff) as u8).collect()
}
fn crc_of(b: &[u8]) -> String {
    hex8(crc32(b, 0))
}
fn write_at(buf: &mut [u8], at: usize, data: &[u8]) {
    buf[at..at + data.len()].copy_from_slice(data);
}
fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// Petite image ISO 9660.
enum Node {
    File(Vec<u8>),
    Dir(Vec<(&'static str, Node)>),
}
fn record(name: &[u8], extent: u32, size: u32, dir: bool) -> Vec<u8> {
    let len = 33 + name.len() + if name.len().is_multiple_of(2) { 1 } else { 0 };
    let mut r = vec![0u8; len];
    r[0] = len as u8;
    write_at(&mut r, 2, &extent.to_le_bytes());
    write_at(&mut r, 6, &extent.to_be_bytes());
    write_at(&mut r, 10, &size.to_le_bytes());
    write_at(&mut r, 14, &size.to_be_bytes());
    r[25] = if dir { 2 } else { 0 };
    r[32] = name.len() as u8;
    write_at(&mut r, 33, name);
    r
}
fn iso9660(files: Vec<(&'static str, Node)>) -> Vec<u8> {
    let mut sectors: HashMap<u32, Vec<u8>> = HashMap::new();
    let mut next = 18u32;
    fn write_dir(tree: Vec<(&'static str, Node)>, sectors: &mut HashMap<u32, Vec<u8>>, next: &mut u32) -> u32 {
        let at = *next;
        *next += 1;
        let mut recs = vec![record(b"\0", at, 2048, true), record(b"\x01", at, 2048, true)];
        for (name, v) in tree {
            match v {
                Node::File(b) => {
                    let ext = *next;
                    *next += (b.len().div_ceil(2048)).max(1) as u32;
                    for (i, c) in b.chunks(2048).enumerate() {
                        sectors.insert(ext + i as u32, c.to_vec());
                    }
                    recs.push(record(format!("{name};1").as_bytes(), ext, b.len() as u32, false));
                }
                Node::Dir(sub) => {
                    let s = write_dir(sub, sectors, next);
                    recs.push(record(name.as_bytes(), s, 2048, true));
                }
            }
        }
        sectors.insert(at, recs.concat());
        at
    }
    let root = write_dir(files, &mut sectors, &mut next);
    let mut pvd = vec![0u8; 2048];
    pvd[0] = 1;
    write_at(&mut pvd, 1, b"CD001");
    pvd[6] = 1;
    write_at(&mut pvd, 156, &record(b"\0", root, 2048, true));
    sectors.insert(16, pvd);
    let mut out = vec![0u8; next as usize * 2048];
    for (lba, b) in sectors {
        write_at(&mut out, lba as usize * 2048, &b);
    }
    out
}
/// Même image en secteurs bruts de CD (2352 octets, mode 2).
fn raw_cd(iso: &[u8]) -> Vec<u8> {
    let n = iso.len() / 2048;
    let mut out = vec![0u8; n * 2352];
    let sync = [0u8, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];
    for i in 0..n {
        write_at(&mut out, i * 2352, &sync);
        out[i * 2352 + 15] = 2;
        write_at(&mut out, i * 2352 + 24, &iso[i * 2048..(i + 1) * 2048]);
    }
    out
}
/// PARAM.SFO minimal.
fn sfo(fields: &[(&str, &str)]) -> Vec<u8> {
    let key_table: Vec<u8> = fields.iter().flat_map(|(k, _)| format!("{k}\0").into_bytes()).collect();
    let datas: Vec<Vec<u8>> = fields
        .iter()
        .map(|(_, v)| {
            let mut b = vec![0u8; (v.len() + 1).div_ceil(4) * 4];
            write_at(&mut b, 0, v.as_bytes());
            b
        })
        .collect();
    let key_start = 20 + fields.len() * 16;
    let data_start = key_start + key_table.len() + (4 - key_table.len() % 4) % 4;
    let mut head = vec![0u8; data_start];
    write_at(&mut head, 0, &0x00505346u32.to_be_bytes());
    write_at(&mut head, 4, &0x101u32.to_le_bytes());
    write_at(&mut head, 8, &(key_start as u32).to_le_bytes());
    write_at(&mut head, 12, &(data_start as u32).to_le_bytes());
    write_at(&mut head, 16, &(fields.len() as u32).to_le_bytes());
    let (mut k_off, mut d_off) = (0usize, 0usize);
    for (i, (k, v)) in fields.iter().enumerate() {
        let e = 20 + i * 16;
        write_at(&mut head, e, &(k_off as u16).to_le_bytes());
        write_at(&mut head, e + 2, &0x0204u16.to_le_bytes());
        write_at(&mut head, e + 4, &((v.len() + 1) as u32).to_le_bytes());
        write_at(&mut head, e + 8, &(datas[i].len() as u32).to_le_bytes());
        write_at(&mut head, e + 12, &(d_off as u32).to_le_bytes());
        k_off += k.len() + 1;
        d_off += datas[i].len();
    }
    write_at(&mut head, key_start, &key_table);
    [head, datas.concat()].concat()
}
fn gc_disc(id: &str, title: &str, wii: bool) -> Vec<u8> {
    let mut h = vec![0u8; 0x440];
    write_at(&mut h, 0, id.as_bytes());
    if wii {
        write_at(&mut h, 0x18, &0x5d1c9ea3u32.to_be_bytes());
    } else {
        write_at(&mut h, 0x1c, &0xc2339f3du32.to_be_bytes());
    }
    write_at(&mut h, 0x20, title.as_bytes());
    h
}
fn write_zip(dest: &str, entries: &[(&str, &[u8])]) {
    let f = std::fs::File::create(dest).unwrap();
    let mut z = zip::ZipWriter::new(f);
    let opt = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in entries {
        z.start_file(*name, opt).unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap();
}

fn dat_game(name: &str, rom: &str, serial: &str) -> String {
    let s1 = if serial.is_empty() { String::new() } else { format!("\tserial \"{serial}\"\n") };
    let s2 = if serial.is_empty() { String::new() } else { format!("serial \"{serial}\" ") };
    format!("game (\n\tname \"{name}\"\n{s1}\trom ( name \"{name}.bin\" size 1 {rom} {s2})\n)\n")
}

#[test]
fn identify_end_to_end() {
    let tmpd = tempfile::tempdir().unwrap();
    let tmp = tmpd.path().to_string_lossy().into_owned();
    let put = |rel: &str, buf: &[u8]| -> String {
        let f = join(&tmp, rel);
        std::fs::create_dir_all(Path::new(&f).parent().unwrap()).unwrap();
        std::fs::write(&f, buf).unwrap();
        f
    };

    // ---------- les ROMs ----------
    let mut gba = filled(0x4000, 1);
    write_at(&mut gba, 0xa0, b"POKEMON EMER");
    write_at(&mut gba, 0xac, b"BPEF");
    let mut gba_hack = filled(0x4000, 2);
    write_at(&mut gba_hack, 0xac, b"BPEF"); // code du jeu gardé, contenu modifié
    let nes_body = filled(0x8000, 3);
    let nes = [b"NES\x1a\x02\x01\0\0\0\0\0\0\0\0\0\0".to_vec(), nes_body.clone()].concat();
    let snes_body = filled(0x8000, 4);
    let snes = [vec![0u8; 512], snes_body.clone()].concat(); // en-tête de copieur de 512 octets
    let mut n64 = filled(0x1000, 5);
    write_at(&mut n64, 0, &0x80371240u32.to_be_bytes());
    write_at(&mut n64, 0x20, b"SUPER MARIO 64");
    write_at(&mut n64, 0x3b, b"NSME");
    let mut v64 = n64.clone();
    for i in (0..v64.len()).step_by(2) {
        v64[i] = n64[i + 1];
        v64[i + 1] = n64[i];
    }
    let zipped = filled(0x2000, 6);
    let mut nds = vec![0u8; 0x1000];
    write_at(&mut nds, 0, b"POKEMON B");
    write_at(&mut nds, 0x0c, b"IRBF");
    write_at(&mut nds, 0x68, &0x200u32.to_le_bytes());
    write_at(&mut nds, 0x200 + 0x440, &utf16le("Pokémon Version Noire\nNintendo"));
    let mut n3ds = vec![0u8; 0x4400];
    write_at(&mut n3ds, 0x100, b"NCSD");
    write_at(&mut n3ds, 0x120, &0x20u32.to_le_bytes()); // NCCH à 0x20 * 0x200
    write_at(&mut n3ds, 0x4000 + 0x100, b"NCCH");
    write_at(&mut n3ds, 0x4000 + 0x150, b"CTR-P-AXCE");
    let ps1_iso = iso9660(vec![("SYSTEM.CNF", Node::File(b"BOOT = cdrom:\\SCUS_941.63;1\r\nTCB = 4\r\n".to_vec()))]);
    let ps2_iso = iso9660(vec![("SYSTEM.CNF", Node::File(b"BOOT2 = cdrom0:\\SLUS_203.12;1\r\nVER = 1.00\r\n".to_vec()))]);
    let psp_iso = iso9660(vec![
        ("UMD_DATA.BIN", Node::File(b"ULUS-10041|0000000000000001|0001|G".to_vec())),
        ("PSP_GAME", Node::Dir(vec![("PARAM.SFO", Node::File(sfo(&[("DISC_ID", "ULUS10041"), ("TITLE", "GTA: Liberty City Stories")])))])),
    ]);
    let mut chd = vec![0u8; 124];
    write_at(&mut chd, 0, b"MComprHD");
    write_at(&mut chd, 8, &124u32.to_be_bytes());
    write_at(&mut chd, 12, &5u32.to_be_bytes());
    write_at(&mut chd, 64, &[0xAB; 20]);
    let pfs = {
        let names = b"0100000000010000000000000000000a.tik\0abcdef.nca\0".to_vec();
        let mut h = vec![0u8; 16 + 2 * 24];
        write_at(&mut h, 0, b"PFS0");
        write_at(&mut h, 4, &2u32.to_le_bytes());
        write_at(&mut h, 8, &(names.len() as u32).to_le_bytes());
        write_at(&mut h, 16 + 24 + 16, &37u32.to_le_bytes());
        [h, names, vec![0u8; 64]].concat()
    };
    let mut ipbin = vec![0u8; 2352];
    write_at(&mut ipbin, 16, b"SEGA SEGAKATANA SEGA ENTERPRISES");
    write_at(&mut ipbin, 16 + 0x40, b"MK-51000  ");
    write_at(&mut ipbin, 16 + 0x80, b"SONIC ADVENTURE");

    let r = "ROMs";
    let wbfs = [b"WBFS".to_vec(), vec![0u8; 0x200 - 4], gc_disc("RMCP01", "MARIO KART Wii", true)].concat();
    let rvz = [b"RVZ\x01".to_vec(), vec![0u8; 0x58 - 4], gc_disc("RMCP01", "MARIO KART Wii", true)].concat();
    let f = |rel: &str, buf: &[u8]| put(&format!("{r}/{rel}"), buf);
    let gba_f = f("GBA/pkmn_emer_fr_final.gba", &gba);
    f("GBA/Pokemon Emeraude (Hack Turbo).gba", &gba_hack);
    let nes_f = f("NES/smb.nes", &nes);
    let snes_f = f("SNES/sfc_game_01.smc", &snes);
    let v64_f = f("N64/mario64.v64", &v64);
    let zip_f = f("GB/archive.zip", &[]);
    let nds_f = f("NDS/nds_0042.nds", &nds);
    let n3ds_f = f("3DS/smash.3ds", &n3ds);
    let gc_f = f("GameCube/disque 1.iso", &gc_disc("GALE01", "Super Smash Bros Melee", false));
    let wbfs_f = f("Wii/mkw.wbfs", &wbfs);
    let rvz_f = f("Wii/mkw2.rvz", &rvz);
    f("PS1/FF7/disc1.bin", &raw_cd(&ps1_iso));
    let cue_f = f("PS1/FF7/disc1.cue", b"FILE \"disc1.bin\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n");
    let ps2_f = f("Divers/mystere.iso", &ps2_iso); // hors d'un dossier de console : reconnu par son contenu
    let psp_f = f("PSP/gta.iso", &psp_iso);
    let chd_f = f("PS2/ffx.chd", &chd);
    let nsp_f = f("Switch/odyssey_final.nsp", &pfs);
    let gdi_f = f("Dreamcast/SA/disc.gdi", b"3\r\n1 0 4 2352 track01.bin 0\r\n2 600 0 2352 track02.raw 0\r\n3 45000 4 2352 track03.bin 0\r\n");
    let sf2_f = f("Arcade/sf2ce.zip", &[]);
    let smw_eu = filled(0x1000, 12);
    f("SNES/smw_eu.sfc", &smw_eu);
    f("SNES/Donkey Kong Country 2 (Fr).sfc", &filled(0x1000, 9));
    let smb3_f = f("SNES/Super Mario Bros 3.sfc", &filled(0x1000, 10));
    f("SNES/Mon Super Homebrew.sfc", &filled(0x1000, 11));
    f("Dreamcast/SA/track01.bin", &vec![0u8; 2352]);
    f("Dreamcast/SA/track03.bin", &ipbin);
    write_zip(&zip_f, &[("Tetris (World) (Rev 1).gb", &zipped), ("lisezmoi.txt", b"salut")]);
    write_zip(&sf2_f, &[("sf2.bin", &zipped)]);

    // ---------- fausses listes officielles ----------
    let mut dats: HashMap<&str, String> = HashMap::new();
    dats.insert(
        "Nintendo - Game Boy Advance",
        dat_game("Pokemon - Version Emeraude (France)", &format!("crc {}", crc_of(&gba)), "BPEF") + &dat_game("Pokemon - Emerald Version (USA, Europe)", "crc 12345678", "BPEE"),
    );
    dats.insert("Nintendo - Nintendo Entertainment System", dat_game("Super Mario Bros. (World)", &format!("crc {}", crc_of(&nes_body)), ""));
    dats.insert(
        "Nintendo - Super Nintendo Entertainment System",
        [
            dat_game("Super Mario World (USA)", &format!("crc {}", crc_of(&snes_body)), ""),
            dat_game("Super Mario World (Europe) (Rev 1)", &format!("crc {}", crc_of(&smw_eu)), ""),
            dat_game("Donkey Kong Country (Europe) (En,Fr,De)", "crc 11111111", ""),
            dat_game("Donkey Kong Country 2 - Diddy's Kong Quest (Europe) (En,Fr,De)", "crc 22222222", ""),
            dat_game("Super Mario Bros. (World) (NES Conversion)", "crc 33333333", ""),
            dat_game("Super Mario All-Stars (Europe)", "crc 44444444", ""),
        ]
        .concat(),
    );
    dats.insert("Nintendo - Nintendo 64", dat_game("Super Mario 64 (USA)", &format!("crc {}", crc_of(&n64)), "NSME"));
    dats.insert("Nintendo - Game Boy", dat_game("Tetris (World) (Rev 1)", &format!("crc {}", crc_of(&zipped)), ""));
    dats.insert("Nintendo - Nintendo DS", dat_game("Pokemon - Version Noire (France) (NDSi Enhanced)", "crc 55555555", "IRBF"));
    dats.insert("Nintendo - Nintendo 3DS", dat_game("Super Smash Bros. for Nintendo 3DS (USA) (En,Fr,Es)", "crc 66666666", "CTR-P-AXCE"));
    dats.insert(
        "Nintendo - GameCube",
        dat_game("Super Smash Bros. Melee (Korea) (En,Ja)", "crc 77777770", "DL-DOL-GALE-KOR") + &dat_game("Super Smash Bros. Melee (USA) (En,Ja)", "crc 77777771", "DL-DOL-GALE-USA"),
    );
    dats.insert("Nintendo - Wii", dat_game("Mario Kart Wii (Europe, Australia) (En,Fr,De,Es,It)", "crc 88888888", "RVL-RMCP-EUR"));
    dats.insert("Sony - PlayStation", dat_game("Final Fantasy VII (USA) (Disc 1)", "crc 99999999", "SCUS-94163"));
    dats.insert("Sony - PlayStation 2", dat_game("Final Fantasy X (USA, Canada)", &format!("crc AAAAAAAA sha1 {}", "AB".repeat(20)), "SLUS-20312"));
    dats.insert("Sony - PlayStation Portable", dat_game("Grand Theft Auto - Liberty City Stories (USA) (En,Fr,De,Es,It)", "crc BBBBBBBB", "ULUS-10041"));
    dats.insert("Sega - Dreamcast", dat_game("Sonic Adventure (USA) (En,Ja,Fr,De,Es)", "crc CCCCCCCC", "MK-51000"));
    dats.insert("FBNeo - Arcade Games", "game (\n\tname \"Street Fighter II': Champion Edition (World 920513)\"\n\trom ( name sf2ce.zip size 1 crc 01234567 )\n)\n".into());
    let arcade_dat = dats["FBNeo - Arcade Games"].clone();
    let dats: HashMap<String, String> = dats.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    let downloads = Arc::new(AtomicUsize::new(0));
    let fetch: SharedHttp = {
        let downloads = downloads.clone();
        fn_http(move |url: &str| {
            let d = decode_uri_component(url).unwrap();
            let name = d.rsplit('/').next().unwrap().trim_end_matches(".dat").to_string();
            downloads.fetch_add(1, Ordering::SeqCst);
            Ok(match dats.get(&name) {
                Some(t) => HttpResponse::new(200, t.clone()),
                None => HttpResponse::new(404, ""),
            })
        })
    };
    // Base de jaquettes : seulement les noms Switch (id de titre -> nom), comme celle fournie
    let covers_dir = join(&tmp, "jaquettes");
    std::fs::create_dir_all(join(&covers_dir, "switch")).unwrap();
    std::fs::write(join(&covers_dir, "switch\\index.json"), json!({ "keys": {}, "ids": { "0100000000010000": "Super Mario Odyssey [0100000000010000].jpg" } }).to_string()).unwrap();
    let cover_db = Arc::new(CoverDb::new(&covers_dir));

    // ---------- titlematch ----------
    let idx = TitleIndex::new(["donkey kong country", "super mario world"].iter().map(|k| TitleEntry { key: k.to_string(), label: Some(k.to_string()), value: k.to_string() }));
    assert!(idx.find(&["Donkey Kong Country 2"]).is_none(), "une suite n'est jamais le premier jeu");
    assert_eq!(idx.find(&["Super Mario Wrld"]).map(|h| h.value.clone()).as_deref(), Some("super mario world"), "faute de frappe sans numéro");
    let _ = title_key("x");

    // ---------- lecture du contenu ----------
    assert_eq!(norm_serial("gamecube", "DL-DOL-GALE-USA").as_deref(), Some("GALE"));
    assert_eq!(norm_serial("wiiu", "ALZP01").as_deref(), Some("ALZP"));
    assert_eq!(norm_serial("dreamcast", "MK-51000-50").as_deref(), Some("MK5100050"));
    let info = |f: &str, s: &str| read_rom_info(Path::new(f), s);
    assert_eq!(info(&gba_f, "gba").crc, Some(crc_of(&gba)));
    assert_eq!(info(&gba_f, "gba").serial.as_deref(), Some("BPEF"));
    assert_eq!(info(&nes_f, "nes").crc_alt, Some(crc_of(&nes_body)), "NES sans en-tête iNES");
    assert_eq!(info(&snes_f, "snes").crc_alt, Some(crc_of(&snes_body)), "SNES sans en-tête de copieur");
    assert_eq!(info(&v64_f, "n64").crc_alt, Some(crc_of(&n64)), "N64 remise en .z64");
    assert_eq!(info(&v64_f, "n64").serial.as_deref(), Some("NSME"));
    assert_eq!(info(&zip_f, "gb"), RomInfo { crc: Some(crc_of(&zipped)), inner: Some("Tetris (World) (Rev 1)".into()), ..Default::default() }, "CRC lu dans le sommaire du zip");
    let ndsi = info(&nds_f, "nds");
    assert_eq!(ndsi.serial.as_deref(), Some("IRBF"));
    assert_eq!(ndsi.hints[0], "Pokémon Version Noire", "titre français de la bannière, sans l'éditeur");
    assert_eq!(info(&n3ds_f, "3ds").serial.as_deref(), Some("CTR-P-AXCE"));
    assert_eq!(info(&gc_f, "gamecube").serial.as_deref(), Some("GALE"));
    assert_eq!(info(&wbfs_f, "wii").serial.as_deref(), Some("RMCP"));
    assert_eq!(info(&rvz_f, "wii").serial.as_deref(), Some("RMCP"));
    assert_eq!(info(&cue_f, "ps1").serial.as_deref(), Some("SCUS-94163"), ".cue -> .bin brut -> SYSTEM.CNF");
    assert_eq!(info(&ps2_f, "ps2").serial.as_deref(), Some("SLUS-20312"));
    assert_eq!(info(&psp_f, "psp").serial.as_deref(), Some("ULUS-10041"));
    assert_eq!(info(&chd_f, "ps2").sha1, Some("AB".repeat(20)));
    assert_eq!(info(&nsp_f, "switch").title_id.as_deref(), Some("0100000000010000"), "id de titre du ticket");
    assert_eq!(info(&gdi_f, "dreamcast").serial.as_deref(), Some("MK-51000"));
    assert!(info(&join(&tmp, "absent.gba"), "gba").is_empty(), "fichier absent : rien, sans erreur");
    assert_eq!(sniff_system(Path::new(&ps2_f)).as_deref(), Some("ps2"));
    assert_eq!(sniff_system(Path::new(&gc_f)).as_deref(), Some("gamecube"));
    assert_eq!(sniff_system(Path::new(&put("x/vide.iso", &[]))), None);

    // .7z : sommaire lu en Rust (sevenz-rust2)
    let src7 = join(&tmp, "src7");
    std::fs::create_dir_all(&src7).unwrap();
    std::fs::write(join(&src7, "Tetris (World) (Rev 1).gb"), &zipped).unwrap();
    std::fs::write(join(&src7, "lisezmoi.txt"), b"salut").unwrap();
    let seven = join(&tmp, "tetris.7z");
    sevenz_rust2::compress_to_path(&src7, &seven).unwrap();
    assert_eq!(seven_zip_entries(Path::new(&seven)).len(), 2);
    assert_eq!(read_rom_info(Path::new(&seven), "gb"), RomInfo { crc: Some(crc_of(&zipped)), inner: Some("Tetris (World) (Rev 1)".into()), ..Default::default() }, "CRC lu dans le .7z");

    // ---------- listes officielles ----------
    assert_eq!(parse_dat(&arcade_dat)[0].short.as_deref(), Some("sf2ce"));
    let cache_dir = join(&tmp, "cache");
    let gamedb = Arc::new(GameDb::new(&cache_dir, Some(cover_db.clone()), fetch.clone()));
    assert!(gamedb.get("gba").is_none(), "rien avant le téléchargement");

    // ---------- identification de bout en bout ----------
    let store = Store::memory(json!({}));
    let reads = Arc::new(AtomicUsize::new(0));
    let reader: crate::identify::ReadInfo = {
        let reads = reads.clone();
        Arc::new(move |f: &Path, s: &str| {
            reads.fetch_add(1, Ordering::SeqCst);
            read_rom_info(f, s)
        })
    };
    let id = Identifier::with_reader(store.clone(), &cache_dir, gamedb.clone(), reader.clone());
    let folders = [RomFolder::auto(join(&tmp, r))];
    let scan = |id: &Identifier| -> HashMap<String, Game> {
        let ident = id.for_scan();
        scan_library(&folders, &ScanOptions { cover_db: None, identify: Some(&ident) }).games.into_iter().map(|g| (basename(&g.path).to_string(), g)).collect()
    };
    let games_list = |id: &Identifier| {
        let ident = id.for_scan();
        scan_library(&folders, &ScanOptions { cover_db: None, identify: Some(&ident) }).games
    };

    let games = games_list(&id);
    assert!(id.needs_work(&games), "avant : fichiers à lire et listes à télécharger");
    let by = scan(&id);
    assert_eq!(by["pkmn_emer_fr_final.gba"].name, "pkmn emer fr final", "sans liste : nom du fichier");
    assert!(by["pkmn_emer_fr_final.gba"].extra.get("ident").is_none());
    let progress: Mutex<Vec<Progress>> = Mutex::new(vec![]);
    assert!(id.prepare(&games, &|p| progress.lock().unwrap().push(p)));
    {
        let p = progress.lock().unwrap();
        let last = p.last().unwrap();
        let (d, t) = last.message.split_once('/').unwrap();
        assert_eq!(d, t);
    }
    assert!(!id.needs_work(&games), "après : tout est lu");

    let check = |games: &HashMap<String, Game>, file: &str, name: &str, by: Option<&str>, title: Option<Option<&str>>| {
        let g = games.get(file).unwrap_or_else(|| panic!("jeu trouvé : {file}"));
        assert_eq!(g.name, name, "nom de {file}");
        let ident = g.extra.get("ident");
        assert_eq!(ident.and_then(|i| i["by"].as_str()), by, "méthode pour {file}");
        if let Some(t) = title {
            assert_eq!(ident.and_then(|i| i["title"].as_str()), t, "titre officiel de {file}");
        }
    };
    let games = scan(&id);
    check(&games, "pkmn_emer_fr_final.gba", "Pokemon - Version Emeraude", Some("crc"), None);
    // Hack : même code de jeu, contenu différent -> reconnu par son code, distingué par le nom de son fichier
    check(&games, "Pokemon Emeraude (Hack Turbo).gba", "Pokemon - Version Emeraude (Hack Turbo)", Some("serial"), Some(Some("Pokemon - Version Emeraude (France)")));
    check(&games, "smb.nes", "Super Mario Bros.", Some("crc"), None);
    check(&games, "sfc_game_01.smc", "Super Mario World (USA)", Some("crc"), None);
    check(&games, "mario64.v64", "Super Mario 64", Some("crc"), None);
    check(&games, "archive.zip", "Tetris", Some("crc"), None);
    check(&games, "nds_0042.nds", "Pokemon - Version Noire", Some("serial"), None);
    check(&games, "smash.3ds", "Super Smash Bros. for Nintendo 3DS", Some("serial"), None);
    check(&games, "disque 1.iso", "Super Smash Bros. Melee", Some("serial"), Some(Some("Super Smash Bros. Melee (USA) (En,Ja)")));
    check(&games, "mkw.wbfs", "Mario Kart Wii", Some("serial"), None);
    check(&games, "mkw2.rvz", "Mario Kart Wii", Some("serial"), None);
    check(&games, "disc1.cue", "Final Fantasy VII", Some("serial"), None);
    check(&games, "mystere.iso", "Final Fantasy X", Some("serial"), None);
    assert_eq!(games["mystere.iso"].system, "ps2", "console reconnue par le contenu");
    check(&games, "gta.iso", "Grand Theft Auto - Liberty City Stories", Some("serial"), None);
    check(&games, "ffx.chd", "Final Fantasy X", Some("crc"), None);
    check(&games, "odyssey_final.nsp", "Super Mario Odyssey", Some("id"), None);
    check(&games, "disc.gdi", "Sonic Adventure", Some("serial"), None);
    check(&games, "sf2ce.zip", "Street Fighter II': Champion Edition", Some("id"), None);
    // Nom seulement ressemblant : le nom du fichier reste, la proposition est gardée pour vérification
    check(&games, "Donkey Kong Country 2 (Fr).sfc", "Donkey Kong Country 2", Some("guess"), Some(Some("Donkey Kong Country 2 - Diddy's Kong Quest (Europe) (En,Fr,De)")));
    check(&games, "Super Mario Bros 3.sfc", "Super Mario Bros 3", None, Some(None));
    check(&games, "Mon Super Homebrew.sfc", "Mon Super Homebrew", None, Some(None));

    // Deux versions différentes du même titre (USA / Europe) : les étiquettes du nom officiel les distinguent ;
    // deux copies de la même version : rien à ajouter
    assert_eq!(games["sfc_game_01.smc"].name, "Super Mario World (USA)");
    assert_eq!(games["smw_eu.sfc"].name, "Super Mario World (Europe, Rev 1)");
    assert_eq!([games["mkw.wbfs"].name.as_str(), games["mkw2.rvz"].name.as_str()], ["Mario Kart Wii", "Mario Kart Wii"]);

    // Choix à la main
    id.choose(&smb3_f, Some("Super Mario All-Stars (Europe)"));
    check(&games, "Super Mario Bros 3.sfc", "Super Mario Bros 3", None, None); // pas encore rescanné
    let games = scan(&id);
    check(&games, "Super Mario Bros 3.sfc", "Super Mario All-Stars", Some("manual"), None);
    id.choose(&gba_f, Some(""));
    let games = scan(&id);
    check(&games, "pkmn_emer_fr_final.gba", "pkmn emer fr final", Some("manual"), Some(None));
    id.choose(&gba_f, None);
    let games = scan(&id);
    check(&games, "pkmn_emer_fr_final.gba", "Pokemon - Version Emeraude", Some("crc"), None);
    assert!(id.search("snes", "donkey").iter().any(|t| t.starts_with("Donkey Kong Country 2")), "recherche");
    assert_eq!(id.identity_of(&games["smb.nes"]).unwrap().by, Some(By::Crc));

    // Cache : un nouveau lancement ne relit aucun fichier ni ne retélécharge les listes
    let before = (reads.load(Ordering::SeqCst), downloads.load(Ordering::SeqCst));
    let id2 = Identifier::with_reader(store.clone(), &cache_dir, Arc::new(GameDb::new(&cache_dir, Some(cover_db.clone()), fetch.clone())), reader.clone());
    let again = games_list(&id2);
    assert!(!id2.needs_work(&again), "rien à refaire");
    id2.prepare(&again, &|_| {});
    assert_eq!((reads.load(Ordering::SeqCst), downloads.load(Ordering::SeqCst)), before, "aucune relecture");
    assert_eq!(scan(&id2)["smb.nes"].name, "Super Mario Bros.");
    // Fichier modifié : relu
    std::fs::write(&nes_f, [nes.clone(), vec![0u8; 16]].concat()).unwrap();
    let changed = games_list(&id2);
    assert!(id2.needs_work(&changed));
    id2.prepare(&changed, &|_| {});
    assert_eq!(reads.load(Ordering::SeqCst), before.0 + 1, "seul le fichier modifié est relu");

    // Hors ligne au premier lancement : noms de fichiers, sans erreur ; on réessaie plus tard
    let off_cache = join(&tmp, "cache-offline");
    let offline = Arc::new(GameDb::new(&off_cache, Some(cover_db.clone()), fn_http(|_| Err(anyhow::anyhow!("hors ligne")))));
    let id3 = Identifier::new(Store::memory(json!({})), &off_cache, offline.clone());
    let g3 = games_list(&id3);
    id3.prepare(&g3, &|_| {});
    assert_eq!(scan(&id3)["smb.nes"].name, "smb");
    assert!(!offline.stale("nes"), "pas de nouvel essai tout de suite après un échec");
}
