//! Jaquettes et images : chargement paresseux hors du thread de l'interface, cache de textures.
//!
//! Les images (fichiers locaux « file:///… » ou chemins, badges RetroAchievements en https) sont lues et
//! décodées par quelques threads, réduites à la taille d'affichage, puis envoyées à l'interface qui crée
//! la texture. Les dernières demandées passent en premier (défilement rapide de la grille). Le cache garde
//! un nombre limité de textures : les moins récemment affichées sont libérées.

use eframe::egui::{self, Color32, ColorImage, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

/// Variante d'une image : taille maximale et flou (fond de la page d'un jeu).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Variant {
    /// Jaquette de la grille (petite).
    Thumb,
    /// Affiche de la page d'un jeu.
    Large,
    /// Fond flouté.
    Blur,
}

impl Variant {
    fn max_side(self) -> u32 {
        match self {
            Variant::Thumb => 360,
            Variant::Large => 720,
            Variant::Blur => 96,
        }
    }
}

type Key = (String, Variant);

enum Slot {
    Pending,
    Ready(TextureHandle, u64),
    Failed,
}

struct Queue {
    jobs: Mutex<Vec<Key>>,
    cv: Condvar,
}

pub struct Covers {
    slots: HashMap<Key, Slot>,
    queue: Arc<Queue>,
    rx: Receiver<(Key, Option<ColorImage>)>,
    frame: u64,
    gradients: HashMap<(Color32, Color32), TextureHandle>,
}

const MAX_TEXTURES: usize = 700;

impl Covers {
    pub fn new(ctx: &egui::Context) -> Self {
        let queue = Arc::new(Queue { jobs: Mutex::new(vec![]), cv: Condvar::new() });
        let (tx, rx) = channel();
        for i in 0..3 {
            let q = queue.clone();
            let tx: Sender<(Key, Option<ColorImage>)> = tx.clone();
            let ctx = ctx.clone();
            std::thread::Builder::new()
                .name(format!("jaquettes-{i}"))
                .spawn(move || loop {
                    let key = {
                        let mut jobs = q.jobs.lock().unwrap();
                        while jobs.is_empty() {
                            jobs = q.cv.wait(jobs).unwrap();
                        }
                        jobs.pop().unwrap()
                    };
                    let img = load_image(&key.0, key.1);
                    if tx.send((key, img)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                })
                .ok();
        }
        Covers { slots: HashMap::new(), queue, rx, frame: 0, gradients: HashMap::new() }
    }

    /// À appeler une fois par image : reçoit les images décodées, libère les textures anciennes.
    pub fn begin_frame(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        while let Ok((key, img)) = self.rx.try_recv() {
            let slot = match img {
                Some(img) => {
                    let tex = ctx.load_texture(format!("{:?}:{}", key.1, key.0), img, TextureOptions::LINEAR);
                    Slot::Ready(tex, self.frame)
                }
                None => Slot::Failed,
            };
            self.slots.insert(key, slot);
        }
        let ready = self.slots.values().filter(|s| matches!(s, Slot::Ready(..))).count();
        if ready > MAX_TEXTURES {
            let mut ages: Vec<(Key, u64)> =
                self.slots.iter().filter_map(|(k, s)| if let Slot::Ready(_, f) = s { Some((k.clone(), *f)) } else { None }).collect();
            ages.sort_by_key(|(_, f)| *f);
            for (k, f) in ages.into_iter().take(ready - MAX_TEXTURES * 3 / 4) {
                if f + 2 < self.frame {
                    self.slots.remove(&k);
                }
            }
        }
        // Demandes plus vues depuis longtemps : on les oublie (elles reviendront si besoin)
        let mut jobs = self.queue.jobs.lock().unwrap();
        if jobs.len() > 400 {
            let n = jobs.len() - 200;
            let drop: Vec<Key> = jobs.drain(..n).collect();
            for k in drop {
                self.slots.remove(&k);
            }
        }
    }

    /// Texture de l'image si elle est prête ; sinon la demande (None en attendant, ou si illisible).
    pub fn get(&mut self, src: &str, variant: Variant) -> Option<TextureHandle> {
        if src.is_empty() {
            return None;
        }
        let key = (src.to_string(), variant);
        match self.slots.get_mut(&key) {
            Some(Slot::Ready(tex, f)) => {
                *f = self.frame;
                Some(tex.clone())
            }
            Some(Slot::Pending) | Some(Slot::Failed) => None,
            None => {
                self.slots.insert(key.clone(), Slot::Pending);
                self.queue.jobs.lock().unwrap().push(key);
                self.queue.cv.notify_one();
                None
            }
        }
    }



    /// Dégradé « linear-gradient(160deg, couleur, #12141c) » des jaquettes manquantes.
    pub fn gradient(&mut self, ctx: &egui::Context, from: Color32, to: Color32) -> TextureHandle {
        self.gradients
            .entry((from, to))
            .or_insert_with(|| ctx.load_texture(format!("grad-{from:?}-{to:?}"), crate::theme::gradient_image(from, to), TextureOptions::LINEAR))
            .clone()
    }
}

/// « file:///C:/x%20y.png » ou chemin simple -> chemin local.
pub fn local_path(src: &str) -> Option<PathBuf> {
    if src.starts_with("file:") {
        url::Url::parse(src).ok().and_then(|u| u.to_file_path().ok())
    } else if src.starts_with("http://") || src.starts_with("https://") {
        None
    } else {
        Some(PathBuf::from(src))
    }
}

fn load_image(src: &str, variant: Variant) -> Option<ColorImage> {
    let bytes = if src.starts_with("http://") || src.starts_with("https://") {
        let mut resp = ureq::get(src).call().ok()?;
        resp.body_mut().with_config().limit(20 * 1024 * 1024).read_to_vec().ok()?
    } else {
        std::fs::read(local_path(src)?).ok()?
    };
    let img = image::load_from_memory(&bytes).ok()?;
    let max = variant.max_side();
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
    let img = if variant == Variant::Blur { img.blur(4.0) } else { img };
    let rgba = img.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()))
}
