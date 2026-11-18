//! Port de test/romshop.js : lecture d'un faux serveur de ROMs (listing HTML et JSON) puis téléchargement.
//! Le serveur est un vrai petit serveur HTTP local (127.0.0.1) : le test passe par ureq, comme l'app.

use crate::http::default_http;
use crate::romshop::{destination_for, download_rom, links_from_json, list_server, parse_server_url, safe_file_name, RomPart, ShopRom};
use crate::scanner::{scan_library, RomFolder, ScanOptions};
use crate::util::{decode_uri_component, encode_uri_component, join};
use lr_base::Progress;
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Serveur façon `python -m http.server`, ou JSON nginx avec ?json.
fn serve(root: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let root = root.clone();
            std::thread::spawn(move || {
                let mut reader = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let target = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                let mut accept = String::new();
                loop {
                    let mut h = String::new();
                    if reader.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.strip_prefix("accept: ").or_else(|| h.strip_prefix("Accept: ")) {
                        accept = v.trim().to_string();
                    }
                }
                let (pathname, query) = target.split_once('?').unwrap_or((&target, ""));
                let rel = decode_uri_component(pathname).unwrap_or_default();
                let p = root.join(rel.trim_start_matches('/'));
                let respond = |s: &mut std::net::TcpStream, status: &str, headers: &[(&str, String)], body: &[u8]| {
                    let mut head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n", body.len());
                    for (k, v) in headers {
                        head.push_str(&format!("{k}: {v}\r\n"));
                    }
                    head.push_str("\r\n");
                    let _ = s.write_all(head.as_bytes());
                    let _ = s.write_all(body);
                };
                if rel.contains("..") || !p.exists() {
                    return respond(&mut s, "404 Not Found", &[], b"");
                }
                if p.is_dir() {
                    if !rel.ends_with('/') {
                        return respond(&mut s, "301 Moved Permanently", &[("Location", format!("{pathname}/"))], b"");
                    }
                    let mut entries: Vec<(String, bool, u64)> = std::fs::read_dir(&p)
                        .unwrap()
                        .flatten()
                        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir(), e.metadata().map(|m| m.len()).unwrap_or(0)))
                        .collect();
                    entries.sort();
                    if accept == "application/json" || query.split('&').any(|q| q == "json" || q.starts_with("json=")) {
                        let list: Vec<_> = entries
                            .iter()
                            .map(|(n, d, sz)| if *d { json!({ "name": n, "type": "directory" }) } else { json!({ "name": n, "type": "file", "size": sz }) })
                            .collect();
                        return respond(&mut s, "200 OK", &[("Content-Type", "application/json".into())], json!(list).to_string().as_bytes());
                    }
                    let links: String = entries.iter().map(|(n, d, _)| format!("<a href=\"{}{}\">{n}</a>", encode_uri_component(n), if *d { "/" } else { "" })).collect();
                    let html = format!("<html><body><a href=\"../\">Parent</a><a href=\"?C=N;O=D\">Nom</a>{links}<a href=\"/secret.sfc\">x</a></body></html>");
                    return respond(&mut s, "200 OK", &[("Content-Type", "text/html; charset=utf-8".into())], html.as_bytes());
                }
                let data = std::fs::read(&p).unwrap();
                respond(&mut s, "200 OK", &[], &data);
            });
        }
    });
    format!("http://127.0.0.1:{port}")
}

#[test]
fn rom_shop() {
    let tmpd = tempfile::tempdir().unwrap();
    let tmp = tmpd.path().to_string_lossy().into_owned();
    let serve_root = PathBuf::from(join(&tmp, "serveur"));
    let put = |rel: &str, content: &[u8]| {
        let p = serve_root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    };
    put("roms/Super Mario World (USA).sfc", &[1u8; 50000]);
    put("roms/snes/Zelda.zip", b"zip"); // .zip -> console d'après le dossier
    put("roms/PS1/Final Fantasy VII/FF7 (Disc 1).cue", b"FILE \"FF7 (Disc 1).bin\" BINARY");
    put("roms/PS1/Final Fantasy VII/FF7 (Disc 1).bin", &[2u8; 2000]);
    put("roms/inconnu.zip", b"zip"); // console impossible à deviner
    put("roms/notes.txt", b"pas une rom");
    put("secret.sfc", b"hors du dossier"); // au-dessus du dossier de départ : ignoré
    let base = serve(serve_root.clone());
    let http = default_http();

    // --- HTML (sans « / » final, avec redirection) ---
    let roms = list_server(&format!("{base}/roms"), &http).unwrap().roms;
    let by_file: HashMap<String, ShopRom> = roms.iter().map(|r| (r.file.clone(), r.clone())).collect();
    let mut files: Vec<&str> = by_file.keys().map(String::as_str).collect();
    files.sort();
    assert_eq!(files, vec!["FF7 (Disc 1).cue", "Super Mario World (USA).sfc", "Zelda.zip", "inconnu.zip"]);
    assert_eq!(by_file["Super Mario World (USA).sfc"].system.as_deref(), Some("snes"));
    assert_eq!(by_file["Super Mario World (USA).sfc"].name, "Super Mario World");
    assert_eq!(by_file["Zelda.zip"].system.as_deref(), Some("snes"));
    assert_eq!(by_file["FF7 (Disc 1).cue"].system.as_deref(), Some("ps1"));
    assert_eq!(by_file["FF7 (Disc 1).cue"].parts.len(), 2, "la piste .bin part avec le .cue");
    assert_eq!(by_file["inconnu.zip"].system, None);
    assert_eq!(serde_json::to_value(&by_file["inconnu.zip"]).unwrap()["system"], serde_json::Value::Null, "system: null comme en JS");

    // --- JSON (nginx autoindex_format json) : tailles connues ---
    let js = list_server(&format!("{base}/roms/?json"), &http).unwrap();
    assert_eq!(js.roms.len(), 4);
    assert_eq!(js.roms.iter().find(|r| r.file.ends_with(".sfc")).unwrap().size, Some(50000.0));

    // --- Liste JSON simple ---
    assert_eq!(links_from_json(&json!({ "roms": ["snes/a b.sfc"] }))[0].href, "snes/a%20b.sfc");

    // --- Téléchargement ---
    let dest = join(&tmp, "ROMs");
    let folders = [RomFolder::auto(dest.clone())];
    let mario = by_file["Super Mario World (USA).sfc"].clone();
    let ticks: Mutex<Vec<Progress>> = Mutex::new(vec![]);
    let server_url = format!("{base}/roms");
    let r1 = download_rom(&mario, &destination_for(&folders, mario.system.as_deref()).unwrap(), Some(&server_url), &|p| ticks.lock().unwrap().push(p), &http).unwrap();
    assert_eq!(r1.path, join(&join(&dest, "snes"), "Super Mario World (USA).sfc"));
    assert_eq!(std::fs::metadata(&r1.path).unwrap().len(), 50000);
    assert_eq!(ticks.lock().unwrap().last().unwrap().ratio, Some(1.0));
    assert!(!Path::new(&format!("{}.part", r1.path)).exists());
    let again = download_rom(&mario, &join(&dest, "snes"), Some(&server_url), &|_| {}, &http).unwrap();
    assert!(again.skipped);

    let ff7 = by_file["FF7 (Disc 1).cue"].clone();
    let r2 = download_rom(&ff7, &destination_for(&folders, Some("ps1")).unwrap(), Some(&server_url), &|_| {}, &http).unwrap();
    assert!(Path::new(&join(&dest, "ps1\\FF7 (Disc 1)\\FF7 (Disc 1).bin")).exists());
    assert!(r2.path.ends_with("FF7 (Disc 1).cue"));

    // Le jeu téléchargé est bien vu par le scan de la bibliothèque
    let games = scan_library(&folders, &ScanOptions::default()).games;
    assert!(games.iter().any(|g| g.system == "snes" && g.file == "Super Mario World (USA).sfc"));
    assert!(games.iter().any(|g| g.system == "ps1" && g.file == "FF7 (Disc 1).cue"));

    // Fichier manquant : rien de laissé derrière
    let absent = ShopRom { file: "absent.sfc".into(), parts: vec![RomPart { url: format!("{base}/roms/absent.sfc"), file: "absent.sfc".into() }], ..mario.clone() };
    let e = download_rom(&absent, &dest, Some(&server_url), &|_| {}, &http).unwrap_err();
    assert!(e.to_string().contains("HTTP 404"), "{e}");
    assert!(!Path::new(&join(&dest, "absent.sfc.part")).exists());

    // Lien hors du serveur refusé
    let away = ShopRom { file: "y.sfc".into(), parts: vec![RomPart { url: "http://ailleurs.example/y.sfc".into(), file: "y.sfc".into() }], ..mario.clone() };
    let e = download_rom(&away, &dest, Some(&server_url), &|_| {}, &http).unwrap_err();
    assert!(e.to_string().contains("hors du serveur"));

    // Adresses
    assert!(parse_server_url("ftp://x/").unwrap_err().to_string().contains("http"));
    let (u, _) = parse_server_url("192.168.1.2:8080/roms/").unwrap();
    assert_eq!(u.as_str(), "http://192.168.1.2:8080/roms/");
    let (u, headers) = parse_server_url("http://moi:secret@nas/roms/").unwrap();
    assert_eq!(u.as_str(), "http://nas/roms/");
    assert!(headers.contains(&("Authorization".to_string(), "Basic bW9pOnNlY3JldA==".to_string())));
    assert_eq!(safe_file_name("a:b?.sfc"), "a_b_.sfc");
    assert_eq!(safe_file_name("CON.sfc"), "_CON.sfc");
    let e = list_server(&format!("{base}/rien/"), &http).unwrap_err();
    assert!(e.to_string().contains("HTTP 404"), "{e}");
}
