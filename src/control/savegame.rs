//! Ce que le pilote lit dans les sauvegardes du jeu, en lecture seule : l'événement « Demande totale », et
//! l'usure que l'API ne donne pas.
//!
//! L'API ne dit pas si l'événement est en cours (l'écran de la salle de contrôle affiche « MAXIMALE »,
//! POWER_DEMAND_MW garde la demande habituelle). La sauvegarde, elle, contient son début et sa fin
//! exacts (`EVENTO_DEMANDA_TOTAL`). Le jeu programme l'événement à minuit pour 6 h à 10 h, et sa
//! sauvegarde automatique passe juste après : le pilote peut le connaître avant qu'il commence.
//!
//! La sauvegarde garde aussi l'usure exacte des barres de contrôle, et la date du rapport de maintenance que
//! l'API recopie ([`super::condition`]).
//!
//! Le jeu ne dit pas non plus quelle sauvegarde est chargée. Elle se reconnaît à son heure de jeu : au
//! moment où une partie vient d'être chargée ou enregistrée, l'horloge du jeu est à quelques minutes de
//! celle du fichier ([`SaveLink`]).
//!
//! Format : en-tête `NUCSAV\x01`, puis du XML compressé en gzip ; chaque élément contient à son tour du
//! XML, dont les balises sont échappées (`&lt;Dias&gt;7&lt;/Dias&gt;`).

use std::io::Read;
use std::sync::Arc;
use std::time::SystemTime;

use flate2::read::GzDecoder;

const HEADER: &[u8] = b"NUCSAV\x01";
const GZIP: &[u8] = &[0x1f, 0x8b];
/// Taille lue au plus, une fois décompressée (une sauvegarde fait ≈ 2,5 Mo).
const MAX_BYTES: u64 = 128 * 1024 * 1024;
/// Une sauvegarde est celle de la partie si l'horloge du jeu n'a pas avancé de plus que ça depuis
/// (minutes de jeu).
const LINK_MIN: f64 = 10.0;
/// Cycles d'absorption au bout desquels une barre de contrôle n'absorbe plus rien.
pub const ROD_CYCLES: f64 = 250_000.0;

/// Début et fin de l'événement, en minutes de jeu (même horloge que TIME_STAMP).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EventWindow {
    pub start: f64,
    pub end: f64,
}

impl EventWindow {
    pub fn contains(&self, now: f64) -> bool {
        (self.start..self.end).contains(&now)
    }
}

/// Jour, heure et minute d'une horloge TIME_STAMP.
pub fn day_and_time(stamp: f64) -> (i64, String) {
    let minutes = stamp.max(0.0) as i64;
    (minutes / 1440, format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60))
}

/// Le rapport de maintenance gardé dans une sauvegarde.
#[derive(Debug, Clone, PartialEq)]
pub struct SavedReport {
    /// Horloge du jeu quand l'analyse a été faite (minutes).
    pub at: f64,
    /// Toutes les usures qu'il contient (%) : elles disent si c'est le rapport que l'API donne.
    pub wears: Arc<[f64]>,
}

/// Les barres de contrôle posées dans le cœur.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SavedRods {
    /// État de la plus usée (% de ce qu'absorbe une neuve).
    pub state: f64,
    /// Intégrité de la plus abîmée (%).
    pub integrity: f64,
}

/// Ce que le pilote retient d'une sauvegarde.
#[derive(Debug, Clone, PartialEq)]
pub struct SaveNote {
    /// Horloge du jeu au moment de la sauvegarde (minutes).
    pub saved_at: f64,
    /// Date du fichier.
    pub modified: SystemTime,
    /// Événement programmé ou en cours.
    pub event: Option<EventWindow>,
    /// `None` : aucune barre dans le cœur.
    pub rods: Option<SavedRods>,
    pub report: Option<SavedReport>,
    /// Bancs de résistances : dérivation réglée à la main (voir [`super::city`]).
    pub manual_divert: bool,
}

impl SaveNote {
    /// `None` si le fichier n'est pas une sauvegarde lisible (ou si le jeu est en train de l'écrire).
    pub fn parse(bytes: &[u8], modified: SystemTime) -> Option<Self> {
        let body = bytes.strip_prefix(HEADER).unwrap_or(bytes);
        let mut raw = Vec::new();
        if body.starts_with(GZIP) {
            GzDecoder::new(body).take(MAX_BYTES).read_to_end(&mut raw).ok()?;
        } else {
            raw.extend_from_slice(body);
        }
        let xml = String::from_utf8_lossy(&raw);
        let ambient = element(&xml, "AMBIENTE")?;
        let saved_at = stamp(ambient, "")?;
        let event = element(&xml, "EVENTO_DEMANDA_TOTAL")
            .filter(|event| field(event, "Programado") == Some("true"))
            .and_then(|event| Some(EventWindow { start: stamp(event, "Inicio")?, end: stamp(event, "Fin")? }))
            .filter(|window| window.end > window.start);
        let rods = xml
            .split("<BarraDeControl>")
            .skip(1)
            .filter_map(rod_in_core)
            .reduce(|a, b| SavedRods { state: a.state.min(b.state), integrity: a.integrity.min(b.integrity) });
        let report = element(&xml, "MANTENIMIENTO").and_then(saved_report);
        let manual_divert =
            element(&xml, "TRANSFORMACION").and_then(|e| field(e, "IsDerivarAutomaticamente")) == Some("false");
        Some(Self { saved_at, modified, event, rods, report, manual_divert })
    }
}

/// Une barre posée dans le cœur ; `None` : elle est en réserve.
fn rod_in_core(rod: &str) -> Option<SavedRods> {
    let (rod, _) = rod.split_once("</BarraDeControl>")?;
    let number = |name: &str| field(rod, name)?.parse::<f64>().ok();
    if number("_datosPos_IdBanco")? < 0.0 {
        return None;
    }
    let integrity = number("_integridad")?;
    Some(SavedRods { state: integrity * (1.0 - number("_ciclosAbsorvidos")? / ROD_CYCLES).clamp(0.0, 1.0), integrity })
}

/// `None` : le jeu n'a pas de rapport de maintenance.
fn saved_report(element: &str) -> Option<SavedReport> {
    let (_, date) = element.rsplit_once("&lt;Fecha&gt;")?;
    let wears = element.split("&lt;Desgaste&gt;").skip(1).filter_map(|rest| rest.split_once("&lt;")?.0.trim().parse().ok());
    Some(SavedReport { at: stamp(date, "")?, wears: wears.collect() })
}

/// Contenu d'un élément de premier niveau.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = xml.split_once(&format!("<{name}>"))?;
    Some(rest.split_once(&format!("</{name}>"))?.0)
}

/// Première valeur d'un champ, dans le XML échappé d'un élément.
fn field<'a>(element: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = element.split_once(&format!("&lt;{name}&gt;"))?;
    Some(rest.split_once("&lt;")?.0.trim())
}

/// Champs `…Dias`, `…Hora` et `…Minuto`, en minutes de jeu.
fn stamp(element: &str, prefix: &str) -> Option<f64> {
    let part = |name: &str| field(element, &format!("{prefix}{name}"))?.parse::<i32>().ok();
    Some(f64::from(part("Dias")?) * 1440.0 + f64::from(part("Hora")?) * 60.0 + f64::from(part("Minuto")?))
}

/// Reconnaît la sauvegarde de la partie en cours parmi celles du dossier.
#[derive(Debug, Default)]
pub struct SaveLink {
    /// Horloge du jeu à la première lecture d'une partie, tant que sa sauvegarde n'a pas été cherchée.
    anchor: Option<f64>,
    /// Date du fichier le plus récent déjà examiné ; `None` : aucun encore.
    newest: Option<SystemTime>,
}

impl SaveLink {
    /// Une partie vient d'être chargée (ou le pilote démarre) : sa sauvegarde est à chercher.
    pub fn restart(&mut self, now: f64) {
        self.anchor = Some(now);
    }

    /// Sauvegarde de la partie en cours, au moment où elle est reconnue : celle qui vient d'être chargée,
    /// ou celle que le jeu vient d'écrire. `now` : horloge du jeu (minutes).
    pub fn find(&mut self, saves: &[SaveNote], now: f64) -> Option<SaveNote> {
        let newest = saves.iter().map(|save| save.modified).max()?;
        let matches = |save: &&SaveNote, at: f64| (-1.0..=LINK_MIN).contains(&(at - save.saved_at));
        let written = self.newest.and_then(|known| {
            let fresh = saves.iter().filter(|save| save.modified > known && matches(save, now));
            fresh.max_by_key(|save| save.modified).cloned()
        });
        self.newest = Some(newest);
        let loaded = self.anchor.take().and_then(|at| {
            let mut candidates = saves.iter().filter(|save| matches(save, at));
            let first = candidates.next()?;
            // Deux parties différentes à la même heure de jeu : impossible de choisir si elles se contredisent.
            candidates.all(|save| save.event == first.event).then(|| first.clone())
        });
        written.or(loaded)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Duration;

    use flate2::{Compression, write::GzEncoder};

    pub fn at(day: i32, hour: i32, minute: i32) -> f64 {
        f64::from(day * 1440 + hour * 60 + minute)
    }

    pub fn note(saved_at: f64, age: u64, event: Option<EventWindow>) -> SaveNote {
        SaveNote { saved_at, modified: SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 - age), event, rods: None, report: None, manual_divert: false }
    }

    pub const EVENT: EventWindow = EventWindow { start: 10_680.0, end: 12_120.0 };

    /// Comme la sauvegarde du jeu du 28/12/2026, réduite aux éléments lus.
    fn xml(scheduled: bool) -> String {
        format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<nucleares>\n  <partida nivel=\"1\" dia=\"7\" />\n  <AMBIENTE>\n&lt;?xml \
             version=\"1.0\" encoding=\"utf-16\"?&gt;\n&lt;CSaveClass&gt;\n  &lt;FogDensity&gt;0&lt;/FogDensity&gt;\n  \
             &lt;Dias&gt;7&lt;/Dias&gt;\n  &lt;Minuto&gt;6&lt;/Minuto&gt;\n  &lt;Hora&gt;20&lt;/Hora&gt;\n&lt;/CSaveClass&gt;</AMBIENTE>\n  \
             <EVENTO_DEMANDA_TOTAL>&lt;CSaveClass&gt;\n  &lt;Programado&gt;{scheduled}&lt;/Programado&gt;\n  \
             &lt;InicioDias&gt;7&lt;/InicioDias&gt;\n  &lt;InicioHora&gt;10&lt;/InicioHora&gt;\n  &lt;InicioMinuto&gt;0&lt;/InicioMinuto&gt;\n  \
             &lt;FinDias&gt;8&lt;/FinDias&gt;\n  &lt;FinHora&gt;10&lt;/FinHora&gt;\n  &lt;FinMinuto&gt;0&lt;/FinMinuto&gt;\n\
             &lt;/CSaveClass&gt;</EVENTO_DEMANDA_TOTAL>\n  <objetos>\n{}{}{}  </objetos>\n  \
             <TRANSFORMACION>&lt;CSave&gt;\n  &lt;IsDerivarAutomaticamente&gt;true&lt;/IsDerivarAutomaticamente&gt;\n\
             &lt;/CSave&gt;</TRANSFORMACION>\n  <MANTENIMIENTO>&lt;CSaveClass&gt;\n  &lt;Elementos&gt;\n    &lt;CElemento&gt;\n      &lt;Desgaste&gt;25.56&lt;/Desgaste&gt;\n    \
             &lt;/CElemento&gt;\n    &lt;CElemento&gt;\n      &lt;Desgaste&gt;0&lt;/Desgaste&gt;\n    &lt;/CElemento&gt;\n  &lt;/Elementos&gt;\n  \
             &lt;Fecha&gt;\n    &lt;Hora&gt;17&lt;/Hora&gt;\n    &lt;Minuto&gt;14&lt;/Minuto&gt;\n    &lt;Dias&gt;6&lt;/Dias&gt;\n  &lt;/Fecha&gt;\n\
             &lt;/CSaveClass&gt;</MANTENIMIENTO>\n</nucleares>",
            rod(0, 4231),
            rod(0, 4200),
            rod(-1, 12_050)
        )
    }

    fn rod(bank: i32, cycles: u32) -> String {
        format!(
            "    <BarraDeControl>BARRA_DE_CONTROL_49|BarraDeControl|&lt;CSaveClass&gt;\n  &lt;_integridad&gt;100&lt;/_integridad&gt;\n  \
             &lt;_ciclosAbsorvidos&gt;{cycles}&lt;/_ciclosAbsorvidos&gt;\n  &lt;_datosPos_IdBanco&gt;{bank}&lt;/_datosPos_IdBanco&gt;\n\
             &lt;/CSaveClass&gt;</BarraDeControl>\n"
        )
    }

    /// Fichier complet : en-tête, gzip, puis les 32 octets que le jeu ajoute à la fin.
    pub fn file(scheduled: bool) -> Vec<u8> {
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(xml(scheduled).as_bytes()).unwrap();
        [HEADER, &gz.finish().unwrap(), &[0xbe; 32]].concat()
    }

    #[test]
    fn evenement_et_heure_lus_dans_la_sauvegarde() {
        let when = SystemTime::UNIX_EPOCH;
        let save = SaveNote::parse(&file(true), when).expect("sauvegarde lisible");
        assert_eq!((save.saved_at, save.modified, save.event), (at(7, 20, 6), when, Some(EVENT)));
        // Deux barres posées, une usée en réserve.
        let rods = save.rods.unwrap();
        assert!((rods.state - 98.3076).abs() < 1e-9 && rods.integrity == 100.0, "{rods:?}");
        assert_eq!(save.report, Some(SavedReport { at: at(6, 17, 14), wears: [25.56, 0.0].into() }));
        assert_eq!((EVENT.start, EVENT.end), (at(7, 10, 0), at(8, 10, 0)));
        assert!(EVENT.contains(at(7, 10, 0)) && !EVENT.contains(at(7, 9, 59)) && !EVENT.contains(at(8, 10, 0)));
        assert_eq!(day_and_time(EVENT.end), (8, "10:00".to_string()));
        assert_eq!(SaveNote::parse(&file(false), when).unwrap().event, None);
        // Sauvegarde non compressée, d'une version sans l'événement, fichier coupé ou étranger.
        assert_eq!(SaveNote::parse(xml(true).as_bytes(), when), Some(save));
        let old = xml(true).replace("EVENTO_DEMANDA_TOTAL", "AUTRE");
        assert_eq!(SaveNote::parse(old.as_bytes(), when).unwrap().event, None);
        // Barres sorties du cœur : toutes en réserve.
        let without = xml(true).replace("_datosPos_IdBanco&gt;0", "_datosPos_IdBanco&gt;-1");
        assert_eq!(SaveNote::parse(without.as_bytes(), when).unwrap().rods, None);
        // Dérivation des bancs de résistances réglée à la main.
        let by_hand = xml(true).replace("Automaticamente&gt;true", "Automaticamente&gt;false");
        assert_eq!([xml(true), by_hand].map(|x| SaveNote::parse(x.as_bytes(), when).unwrap().manual_divert), [false, true]);
        // Aucun rapport de maintenance dans le jeu.
        let cleared = xml(true).replace("&lt;Fecha&gt;", "");
        assert_eq!(SaveNote::parse(cleared.as_bytes(), when).unwrap().report, None);
        let whole = file(true);
        assert_eq!(SaveNote::parse(&whole[..whole.len() / 2], when), None);
        assert_eq!(SaveNote::parse(b"autre chose", when), None);
    }

    #[test]
    fn sauvegarde_de_la_partie_reconnue_a_son_heure() {
        let saves = [note(at(5, 14, 47), 900, None), note(at(7, 0, 10), 500, Some(EVENT)), note(at(7, 20, 6), 100, Some(EVENT))];
        let mut link = SaveLink::default();
        link.restart(at(7, 20, 7));
        assert_eq!(link.find(&saves, at(7, 20, 7)), Some(saves[2].clone()));
        // Cherchée une seule fois : une vieille sauvegarde n'est pas reconnue quand le jeu repasse à son heure.
        assert_eq!(link.find(&saves, at(7, 20, 8)), None);
        // Pilote ouvert longtemps après le chargement : aucune ne correspond.
        let mut late = SaveLink::default();
        late.restart(at(7, 21, 0));
        assert_eq!(late.find(&saves, at(7, 21, 0)), None);
        // Le jeu vient d'enregistrer : le nouveau fichier est celui de la partie, un fichier d'une autre heure non.
        let mut more = saves.to_vec();
        more.push(note(at(3, 8, 0), 60, None));
        assert_eq!(late.find(&more, at(7, 21, 30)), None);
        more.push(note(at(8, 0, 10), 50, Some(EVENT)));
        assert_eq!(late.find(&more, at(8, 0, 11)), Some(more[4].clone()));
    }

    #[test]
    fn deux_parties_a_la_meme_heure_ne_se_departagent_pas() {
        let mut link = SaveLink::default();
        link.restart(at(7, 20, 8));
        assert_eq!(link.find(&[note(at(7, 20, 6), 10, Some(EVENT)), note(at(7, 20, 1), 20, None)], at(7, 20, 8)), None);
        // Pas encore de sauvegarde lue : la recherche attend.
        link.restart(at(7, 20, 8));
        assert_eq!(link.find(&[], at(7, 20, 8)), None);
        assert!(link.find(&[note(at(7, 20, 6), 10, Some(EVENT))], at(7, 20, 9)).is_some());
    }
}
