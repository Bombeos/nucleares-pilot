//! Usure et intégrité des composants, lues dans le rapport d'entretien du jeu (MAINTENANCE_REPORT_HTML).
//!
//! Le rapport est un texte mis en page, dans la langue du jeu. L'ordre de ses parties change d'une partie à
//! l'autre (le jeu les range dans l'ordre où leurs composants ont été ajoutés), et leur nombre aussi : chacune
//! se reconnaît donc à son titre, dans les sept langues du jeu ([`TITLES`]). Une partie au titre inconnu est
//! sautée : mieux vaut ne rien savoir d'un composant que lui donner l'usure d'un autre. Son titre est retenu
//! ([`WearReport::unread`]) : une mise à jour du jeu peut en renommer, et ce qui n'a pas été lu n'est pas en
//! bon état pour autant.
//!
//! Le jeu ne le refait que quand le joueur demande une analyse de maintenance : entre deux, il ne bouge pas.
//!
//! Dans une partie, les lignes sont les mêmes dans toutes les langues : l'intégrité puis l'usure en %, et
//! « ---% » pour un composant absent. Le filtre « seulement les dangers » de la tablette du jeu s'applique
//! aussi à ce rapport : il n'y reste alors que ce qui a quelque chose à réparer.

use std::collections::BTreeMap;

use super::plant::{BANKS, FUEL_BAYS, LOOPS};

/// Usure (%) au-dessus de laquelle le jeu propose l'entretien d'un composant.
pub const SERVICEABLE_WEAR: f64 = 10.0;

/// Un composant du rapport. Les numéros commencent à 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Part {
    Core,
    Rods,
    /// Pompe hydraulique d'un banc de barres.
    RodPump(usize),
    Pressurizer,
    Heaters,
    PrimaryPump(usize),
    SteamGen(usize),
    SgPump(usize),
    Turbine(usize),
    Alternator(usize),
    Condenser,
    CirculationPump,
    VacuumPump,
    Ejectors,
    MakeupPump,
    DosingPump,
    FilterPump,
    CleaningPump,
    IonColumn,
    Bank(usize),
    Transformer(usize),
    Diesel(usize),
    Cables,
    /// Pompe de remplissage du circuit primaire, de la piscine du cœur, des réservoirs externe et interne,
    /// des produits chimiques.
    FillPump(usize),
    Tanks,
    Valves,
}

/// Une partie du rapport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Core,
    Rods,
    RodPumps,
    CirculationPumps,
    FreightPumps,
    Pressurizer,
    Heaters,
    SteamGens,
    Condenser,
    Turbines,
    Alternators,
    Diesels,
    Banks,
    Transformers,
    IonColumn,
    DosingPump,
    ChemicalPumps,
    Tanks,
    Ejectors,
    VacuumPump,
    Valves,
    Cables,
}

/// Titre de chaque partie, en français, anglais, espagnol, allemand, russe, ukrainien et chinois (fichiers de
/// langue du jeu du 20/12/2026). Le jeu en a renommé depuis : voir [`RENAMED`].
const TITLES: [(Section, [&str; 7]); 22] = [
    (
        Section::Core,
        [
            "CŒUR DU RÉACTEUR",
            "REACTOR CORE",
            "NÚCLEO DEL REACTOR",
            "REAKTORKERN",
            "АКТИВНАЯ ЗОНА РЕАКТОРА",
            "АКТИВНА ЗОНА РЕАКТОРА",
            "反应堆堆芯",
        ],
    ),
    (
        Section::Rods,
        [
            "BARRES DE COMMANDE",
            "CONTROL RODS",
            "BARRAS DE CONTROL",
            "STEUERSTÄBE",
            "РЕГУЛИРУЮЩИЕ СТЕРЖНИ",
            "РЕГУЛЮВАЛЬНІ СТРИЖНІ",
            "控制棒",
        ],
    ),
    (
        Section::RodPumps,
        [
            "POMPES HYDRAULIQUES DES BARRES DE COMMANDE",
            "CONTROL ROD HYDRAULIC PUMPS",
            "BOMBAS HIDRÁULICAS DE BARRA DE CONTROL",
            "HYDRAULIKPUMPEN DER STEUERSTÄBE",
            "ГИДРАВЛИЧЕСКИЙ ДВИГАТЕЛЬ РЕГУЛИРУЮЩИХ СТЕРЖНЕЙ",
            "ГІДРАВЛІЧНИЙ ДВИГУН КЕРУЮЧИХ СТРИЖНІВ",
            "控制棒液压电机",
        ],
    ),
    (
        Section::CirculationPumps,
        [
            "POMPES DE CIRCULATION",
            "CIRCULATION PUMPS",
            "BOMBAS DE CIRCULACIÓN",
            "UMWÄLZPUMPEN",
            "ЦИРКУЛЯЦИОННЫЕ НАСОСЫ",
            "ЦИРКУЛЯЦІЙНІ НАСОСИ",
            "循环泵",
        ],
    ),
    (
        Section::FreightPumps,
        [
            "POMPES DE REMPLISSAGE",
            "FREIGHT PUMPS",
            "BOMBAS DE CARGA",
            "FÖRDERPUMPEN",
            "НАСОСЫ ПОДПИТКИ",
            "НАСОСИ ПІДЖИВЛЕННЯ",
            "输送泵",
        ],
    ),
    (
        Section::Pressurizer,
        [
            "PRESSURISEUR",
            "PRESSURIZER",
            "PRESURIZADOR",
            "DRUCKHALTER",
            "КОМПЕНСАТОР ДАВЛЕНИЯ",
            "КОМПЕНСАТОР ТИСКУ",
            "稳压器",
        ],
    ),
    (
        Section::Heaters,
        [
            "RÉCHAUFFEURS DU PRESSURISEUR",
            "PRESSURIZER HEATERS",
            "CALENTADORES DEL PRESURIZADOR",
            "DRUCKHALTERHEIZUNGEN",
            "НАГРЕВАТЕЛИ КОМПЕНСАТОРА ДАВЛЕНИЯ",
            "НАГРІВАЧІ КОМПЕНСАТОРА ТИСКУ",
            "稳压器加热器",
        ],
    ),
    (
        Section::SteamGens,
        [
            "GÉNÉRATEURS DE VAPEUR",
            "STEAM GENERATORS",
            "GENERADORES DE VAPOR",
            "DAMPFERZEUGER",
            "ПАРОГЕНЕРАТОРЫ",
            "ПАРОГЕНЕРАТОРИ",
            "蒸汽发生器",
        ],
    ),
    (
        Section::Condenser,
        ["CONDENSEUR", "CONDENSER", "CONDENSADOR", "KONDENSATOR", "КОНДЕНСАТОР", "КОНДЕНСАТОР", "冷凝器"],
    ),
    (Section::Turbines, ["TURBINES", "TURBINES", "TURBINAS", "TURBINEN", "ТУРБИНЫ", "ТУРБІНИ", "汽轮机"]),
    (
        Section::Alternators,
        [
            "GROUPES TURBOALTERNATEURS",
            "TURBINE GENERATORS",
            "TURBOGENERADORES",
            "TURBOGENERATOREN",
            "ТУРБОГЕНЕРАТОРЫ",
            "ТУРБОГЕНЕРАТОРИ",
            "汽轮发电机组",
        ],
    ),
    (
        Section::Diesels,
        [
            "GÉNÉRATEURS DIESEL",
            "DIESEL GENERATORS",
            "GENERADORES DIESEL",
            "DIESELGENERATOREN",
            "ДИЗЕЛЬ-ГЕНЕРАТОРЫ",
            "ДИЗЕЛЬ-ГЕНЕРАТОРИ",
            "柴油发电机",
        ],
    ),
    (
        Section::Banks,
        [
            "BANCS DE RÉSISTANCES",
            "RESISTOR BANKS",
            "BANCOS DE RESISTENCIAS",
            "WIDERSTANDSBÄNKE",
            "БЛОКИ РЕЗИСТОРОВ",
            "БЛОКИ РЕЗИСТОРІВ",
            "电阻器组",
        ],
    ),
    (
        Section::Transformers,
        [
            "TRANSFORMATEURS DE PUISSANCE",
            "POWER TRANSFORMERS",
            "TRANSFORMADORES",
            "LEISTUNGSTRANSFORMATOREN",
            "СИЛОВЫЕ ТРАНСФОРМАТОРЫ",
            "СИЛОВІ ТРАНСФОРМАТОРИ",
            "电力变压器",
        ],
    ),
    (
        Section::IonColumn,
        [
            "COLONNE D'IONS",
            "ION EXCHANGER",
            "INTERCAMBIADOR DE IONES",
            "IONENAUSTAUSCHER",
            "ИОННАЯ КОЛОННА",
            "ІОННА КОЛОНКА",
            "离子柱",
        ],
    ),
    (
        Section::DosingPump,
        [
            "POMPE D'INJECTION DE BORE",
            "BORON DOSING PUMP",
            "BOMBA DOSIFICADORA DE BORO",
            "BORDOSIERPUMPE",
            "НАСОС-ДОЗАТОР (БОР)",
            "ДОЗУВАЛЬНИЙ НАСОС БОРУ",
            "硼计量泵",
        ],
    ),
    (
        Section::ChemicalPumps,
        [
            "POMPES DE CIRCULATION CHIMIQUES",
            "CHEMICAL CIRCULATION PUMPS",
            "BOMBAS DE CIRCULACIÓN QUÍMICA",
            "CHEMIE-UMWÄLZPUMPEN",
            "ХИМ. ЦИРКУЛЯЦИОННЫЙ НАСОС",
            "НАСОС ХІМІЧНОЇ ЦИРКУЛЯЦІЇ",
            "化学循环泵",
        ],
    ),
    (
        Section::Tanks,
        [
            "INTÉGRITÉ DES RÉSERVOIRS",
            "TANK VESSEL INTEGRITY",
            "INTEGRIDAD DE LOS TANQUES",
            "TANKINTEGRITÄT",
            "ЦЕЛОСТНОСТЬ РЕЗЕРВУАРОВ",
            "ЦІЛІСНІСТЬ РЕЗЕРВУАРІВ",
            "储罐完整性",
        ],
    ),
    (
        Section::Ejectors,
        [
            "ÉJECTEUR À JET DE VAPEUR",
            "STEAM JET EJECTOR",
            "EYECTOR DE CHORRO DE VAPOR",
            "DAMPFSTRAHLSAUGER",
            "ПАРОСТРУЙНЫЙ ЭЖЕКТОР",
            "ПАРОВИЙ ЕЖЕКТОР",
            "蒸汽喷射器",
        ],
    ),
    (
        Section::VacuumPump,
        ["POMPE À VIDE", "VACUUM PUMP", "BOMBA DE VACÍO", "VAKUUMPUMPE", "ВАКУУМНЫЙ НАСОС", "ВАКУУМНИЙ НАСОС", "真空泵"],
    ),
    (Section::Valves, ["VANNES", "VALVES", "VÁLVULAS", "VENTILE", "КЛАПАНЫ", "КЛАПАНИ", "阀门"]),
    (
        Section::Cables,
        [
            "CÂBLES ÉLECTRIQUES",
            "ELECTRIC CABLES",
            "CABLES ELÉCTRICOS",
            "Stromleitungen",
            "ЛИНИИ ЭЛЕКТРОПЕРЕДАЧИ",
            "ЕЛЕКТРИЧНІ ЛІНІЇ",
            "电缆",
        ],
    ),
];

/// Titres renommés par la version 2.2.26.230 du jeu (31/12/2026), par langue : son rang dans [`TITLES`], qui
/// garde les anciens pour les joueurs qui n'ont pas encore mis le jeu à jour.
const RENAMED: [(usize, &[(Section, &str)]); 6] = [
    // Français.
    (
        0,
        &[
            (Section::Rods, "BARRES DE CONTRÔLE"),
            (Section::RodPumps, "POMPES HYDRAULIQUES DES BARRES DE CONTRÔLE"),
        ],
    ),
    // Anglais.
    (1, &[(Section::RodPumps, "CONTROL ROD HYDRAULIC MOTORS")]),
    // Espagnol.
    (2, &[(Section::RodPumps, "MOTORES HIDRÁULICOS DE BARRAS DE CONTROL")]),
    // Allemand.
    (
        3,
        &[
            (Section::Cables, "ELEKTROKABEL"),
            (Section::DosingPump, "BOR-DOSIERPUMPE"),
            (Section::Ejectors, "DAMPFSTRAHL-LUFTSAUGER"),
            (Section::FreightPumps, "LADEPUMPEN"),
            (Section::Heaters, "DRUCKHALTERHEIZUNG"),
            (Section::RodPumps, "STEUERSTAB-HYDRAULIKMOTOREN"),
            (Section::Tanks, "BEHÄLTERINTEGRITÄT"),
        ],
    ),
    // Russe.
    (
        4,
        &[
            (Section::Cables, "ЭЛЕКТРИЧЕСКИЕ КАБЕЛИ"),
            (Section::ChemicalPumps, "ХИМИЧЕСКИЕ ЦИРКУЛЯЦИОННЫЕ НАСОСЫ"),
            (Section::DosingPump, "НАСОС-ДОЗАТОР БОРА"),
            (Section::FreightPumps, "ПОДПИТОЧНЫЕ НАСОСЫ"),
            (Section::Heaters, "ЭЛЕКТРОНАГРЕВАТЕЛИ КОМПЕНСАТОРА ДАВЛЕНИЯ"),
            (Section::IonColumn, "ИОНООБМЕННЫЙ ФИЛЬТР"),
            (Section::RodPumps, "ГИДРОДВИГАТЕЛИ РЕГУЛИРУЮЩИХ СТЕРЖНЕЙ"),
            (Section::Tanks, "ЦЕЛОСТНОСТЬ БАКОВ"),
        ],
    ),
    // Chinois.
    (
        6,
        &[
            (Section::Alternators, "汽轮发电机"),
            (Section::Condenser, "凝汽器"),
            (Section::DosingPump, "加硼计量泵"),
            (Section::Ejectors, "射汽抽气器"),
            (Section::FreightPumps, "充水泵"),
            (Section::Heaters, "稳压器电加热器"),
            (Section::IonColumn, "离子交换柱"),
            (Section::RodPumps, "控制棒液压马达"),
            (Section::Tanks, "容器完整性"),
        ],
    ),
];

/// Titres des parties qui ne parlent d'aucun composant suivi : carte des barres, zones et combinaisons contaminées,
/// batteries de secours, tuyauteries, déchets, radiations, combustible, fragments de barres, grue. Dans les mêmes
/// langues, d'après la version 2.2.26.230 du jeu.
const SKIPPED: [&[&str]; 7] = [
    &[
        "CARTE DES BARRES DE CONTRÔLE",
        "ZONES CONTAMINÉES",
        "COMBINAISONS DE PROTECTION",
        "BATTERIES DE SECOURS",
        "TUYAUTERIES",
        "DÉCHETS RADIOACTIFS",
        "RAYONNEMENT ÉMIS",
        "ÉTAT DES BARRES DE COMBUSTIBLE",
        "FRAGMENTS DE BARRES DE CONTRÔLE",
        "GRUE D'EXPLOITATION",
    ],
    &[
        "CONTROL ROD CIRCUIT BOARD",
        "CONTAMINATED AREAS",
        "HAZMAT SUITS",
        "EMERGENCY BATTERIES",
        "PIPES",
        "RADIOACTIVE WASTE",
        "CHEMICAL WASTE",
        "RADIATION EMITTED",
        "FUEL CELL STATUS",
        "CONTROL ROD FRAGMENTS",
        "OPERATING CRANE",
    ],
    &[
        "TABLERO DE CIRCUITO DE LA BARRA DE CONTROL",
        "ÁREAS CONTAMINADAS",
        "TRAJES HAZMAT",
        "BATERÍAS DE EMERGENCIA",
        "TUBERÍAS",
        "RESIDUOS RADIACTIVOS",
        "RESIDUOS QUÍMICOS",
        "EMISIÓN DE RADIACIÓN",
        "ESTADO DEL ELEMENTO COMBUSTIBLE",
        "FRAGMENTOS DE BARRA DE CONTROL",
        "GRÚA EN FUNCIONAMIENTO",
    ],
    &[
        "STEUERSTAB-PLATINE",
        "KONTAMINIERTE BEREICHE",
        "SCHUTZANZÜGE",
        "NOTSTROMBATTERIEN",
        "ROHRLEITUNGEN",
        "RADIOAKTIVER ABFALL",
        "CHEMIEABFÄLLE",
        "ABGEGEBENE STRAHLUNG",
        "ZUSTAND DER BRENNELEMENTE",
        "STEUERSTABFRAGMENTE",
        "BETRIEBSKRAN",
    ],
    &[
        "ПЛАТА УПРАВЛЕНИЯ РЕГУЛИРУЮЩИХ СТЕРЖНЕЙ",
        "ЗАГРЯЗНЁННЫЕ ЗОНЫ",
        "ЗАЩИТНЫЕ КОСТЮМЫ",
        "АВАРИЙНЫЕ АККУМУЛЯТОРЫ",
        "ТРУБОПРОВОДЫ",
        "РАДИОАКТИВНЫЕ ОТХОДЫ",
        "ХИМИЧЕСКИЕ ОТХОДЫ",
        "ИСПУСКАЕМОЕ ИЗЛУЧЕНИЕ",
        "СОСТОЯНИЕ ТОПЛИВНЫХ СБОРОК",
        "ФРАГМЕНТЫ РЕГУЛИРУЮЩИХ СТЕРЖНЕЙ",
        "РАБОЧИЙ КРАН",
    ],
    &[
        "Внутрішній двигун",
        "ЗАБРУДНЕНІ ОБЛАСТІ",
        "ЗАХИСНІ КОСТЮМИ",
        "АВАРІЙНІ БАТАРЕЇ",
        "ТРУБОПРОВОДИ",
        "РАДІОАКТИВНІ ВІДХОДИ",
        "ВИПРОМІНЮВАННЯ",
        "СТАТУС ПАЛИВНИХ БЛОКІВ",
        "ФРАГМЕНТИ КЕРУЮЧОГО СТРИЖНЯ",
        "РОБОЧИЙ КРАН",
    ],
    &[
        "控制棒控制电路板",
        "污染区域",
        "防护服",
        "应急蓄电池",
        "管道",
        "放射性废物",
        "化学废物",
        "辐射释放",
        "燃料组件状态",
        "控制棒碎片",
        "作业吊车",
    ],
];

/// Parties présentes dans tout rapport complet.
const ALWAYS: [Section; 4] = [Section::Core, Section::Pressurizer, Section::Condenser, Section::CirculationPumps];

impl Section {
    fn titled(title: &str) -> Option<Self> {
        let usual = TITLES.iter().find(|(_, titles)| titles.contains(&title)).map(|(section, _)| *section);
        let renamed = || RENAMED.iter().flat_map(|(_, titles)| *titles).find(|(_, renamed)| *renamed == title);
        usual.or_else(|| renamed().map(|(section, _)| *section))
    }

    /// Ce titre a été renommé : le jeu qui l'écrit n'a pas la version 2.2.26.230.
    fn outdated(title: &str) -> bool {
        RENAMED.iter().any(|(lang, renamed)| {
            TITLES.iter().any(|(section, titles)| titles[*lang] == title && renamed.iter().any(|(other, _)| other == section))
        })
    }

    /// Composant de la ligne `i` (parmi celles qui ont un pourcentage), pour les parties d'une ligne par
    /// composant.
    fn part(self, i: usize) -> Option<Part> {
        let one = |part: Part| (i == 0).then_some(part);
        let up_to = |n: usize, part: fn(usize) -> Part| (i < n).then(|| part(i));
        match self {
            Section::CirculationPumps => match (i / LOOPS, i % LOOPS) {
                (0, n) => Some(Part::PrimaryPump(n)),
                (1, n) => Some(Part::SgPump(n)),
                (2, 0) => Some(Part::CirculationPump),
                _ => None,
            },
            // Circuit primaire, circuit secondaire (l'appoint du condenseur), piscine, externe, interne, chimie.
            Section::FreightPumps => match i {
                0 => Some(Part::FillPump(0)),
                1 => Some(Part::MakeupPump),
                2..=5 => Some(Part::FillPump(i - 1)),
                _ => None,
            },
            Section::ChemicalPumps => [Part::FilterPump, Part::CleaningPump].get(i).copied(),
            Section::RodPumps => up_to(FUEL_BAYS, Part::RodPump),
            Section::SteamGens => up_to(LOOPS, Part::SteamGen),
            Section::Turbines => up_to(LOOPS, Part::Turbine),
            Section::Alternators => up_to(LOOPS, Part::Alternator),
            Section::Diesels => up_to(2, Part::Diesel),
            Section::Banks => up_to(BANKS, Part::Bank),
            Section::Transformers => up_to(3, Part::Transformer),
            Section::Pressurizer => one(Part::Pressurizer),
            Section::Heaters => one(Part::Heaters),
            Section::Condenser => one(Part::Condenser),
            Section::DosingPump => one(Part::DosingPump),
            Section::Ejectors => one(Part::Ejectors),
            Section::VacuumPump => one(Part::VacuumPump),
            Section::Cables => one(Part::Cables),
            Section::Core | Section::Rods | Section::IonColumn | Section::Tanks | Section::Valves => None,
        }
    }

    /// Le jeu écrit ses remarques (« Événements : … ») à la fin de la ligne d'une pompe, et sous la ligne d'une
    /// turbine ou d'un alternateur.
    fn notes_on_line(self) -> bool {
        matches!(self, Section::CirculationPumps | Section::FreightPumps | Section::DosingPump | Section::ChemicalPumps)
    }
    fn notes_below(self) -> bool {
        matches!(self, Section::Turbines | Section::Alternators)
    }
}

/// Intégrité et usure d'un composant (%) ; `None` : le rapport ne les donne pas.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Wear {
    pub integrity: Option<f64>,
    pub wear: Option<f64>,
}

impl Wear {
    /// Le composant existe dans la centrale.
    pub fn present(&self) -> bool {
        self.integrity.is_some()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WearReport {
    parts: BTreeMap<Part, Wear>,
    /// Ce que le jeu signale sur un composant, dans sa langue (« Surcharge électrique »…).
    notes: BTreeMap<Part, String>,
    /// Vannes bloquées ou abîmées.
    pub bad_valves: Option<u32>,
    /// Il manque une partie que le rapport complet donne toujours ([`ALWAYS`]) : le joueur a coché le filtre
    /// « seulement les dangers » de la tablette.
    pub filtered: bool,
    /// Titres que le pilote ne connaît pas : il ignore de quels composants parlent ces parties.
    pub unread: Vec<String>,
}

impl WearReport {
    /// `None` : aucune partie reconnue (jeu dans une autre langue, ou réponse illisible).
    pub fn parse(html: &str) -> Option<Self> {
        let mut report = Self::default();
        let mut seen = Vec::new();
        let mut section = None;
        // Lignes avec un pourcentage déjà lues dans cette partie, et le composant de la dernière.
        let (mut row, mut last) = (0, None);
        let mut rods_seen = false;
        let mut outdated = false;
        // Le jeu ne va pas à la ligne après « RAYONNEMENT ÉMIS » ni après les fragments de barres : le titre
        // suivant s'y colle.
        let html = html.replace("<b>", "<br><b>");
        for line in html.split("<br>") {
            let text = without_tags(line);
            let text = text.trim();
            let values = percents(text);
            if values.is_empty() {
                let known = Section::titled(text);
                if known.is_some() || line.contains("<b>") {
                    section = known;
                    (row, last) = (0, None);
                    seen.extend(known);
                    outdated |= Section::outdated(text);
                    // En ukrainien, l'état de la grue est sur la ligne de son titre.
                    let title = text.split([':', '：']).next().unwrap_or_default().trim_end();
                    if known.is_none() && !title.is_empty() && !SKIPPED.iter().any(|titles| titles.contains(&title)) {
                        report.unread.push(title.to_string());
                    }
                } else if section.is_some_and(Section::notes_below) {
                    report.note(last, text);
                } else if section == Some(Section::Valves) && row == 0 {
                    report.bad_valves = first_number(text);
                    row += usize::from(report.bad_valves.is_some());
                }
                continue;
            }
            let Some(section) = section else { continue };
            rods_seen |= section == Section::Rods && row > 0 && values.iter().any(Option::is_some);
            last = report.row(section, row, &values);
            if section.notes_on_line() {
                let after = text.rsplit_once('%').map_or("", |(_, after)| after);
                report.note(last, after.trim_matches([' ', '|']));
            }
            row += 1;
        }
        // Aucune barre dans le cœur ce jour-là : le jeu écrit une intégrité de 0 %, qui n'est celle d'aucune.
        if let Some(rods) = report.parts.get_mut(&Part::Rods)
            && !rods_seen
        {
            rods.integrity = rods.integrity.filter(|x| *x > 0.0);
        }
        // Tous les titres de composants des versions d'avant sont dans TITLES : le reste n'en est pas un.
        if outdated {
            report.unread.clear();
        }
        // Le filtre enlève toujours les barres de contrôle. Et une partie qui manque peut aussi être l'une de
        // celles au titre inconnu.
        let missing = ALWAYS.iter().filter(|section| !seen.contains(section)).count();
        report.filtered = !seen.contains(&Section::Rods) && missing > report.unread.len();
        (!seen.is_empty()).then_some(report)
    }

    /// Une ligne de pourcentages. Rend le composant qu'elle décrit.
    fn row(&mut self, section: Section, i: usize, values: &[Option<f64>]) -> Option<Part> {
        let first = values.first().copied().flatten();
        let part = match section {
            // Une ligne par mesure : l'intégrité, puis l'usure.
            Section::Core if i < 2 => {
                let core = self.parts.entry(Part::Core).or_default();
                *(if i == 0 { &mut core.integrity } else { &mut core.wear }) = first;
                return Some(Part::Core);
            }
            Section::Rods if i == 0 => Part::Rods,
            // Ce que chaque barre absorbait à sa position d'alors : sans elle, cela ne dit rien de leur usure.
            Section::Rods => return None,
            // L'intégrité, puis ce que sa résine peut encore absorber.
            Section::IonColumn if i < 2 => {
                let column = self.parts.entry(Part::IonColumn).or_default();
                match i {
                    0 => column.integrity = first,
                    _ => column.wear = first.map(|left| 100.0 - left),
                }
                return Some(Part::IonColumn);
            }
            // Une dizaine de réservoirs : le plus abîmé.
            Section::Tanks => {
                let tanks = self.parts.entry(Part::Tanks).or_default();
                tanks.integrity = [tanks.integrity, first].into_iter().flatten().reduce(f64::min);
                return Some(Part::Tanks);
            }
            _ => section.part(i)?,
        };
        self.parts.insert(part, Wear { integrity: first, wear: values.get(1).copied().flatten() });
        Some(part)
    }

    /// Note une remarque du jeu, sans son libellé (« Événements : »).
    fn note(&mut self, part: Option<Part>, text: &str) {
        let Some((part, (_, note))) = part.zip(text.split_once([':', '：'])) else { return };
        if !note.trim().is_empty() {
            self.notes.insert(part, note.trim().to_string());
        }
    }

    /// Aucun composant : le jeu n'a pas de rapport, ou il est en train de le refaire.
    pub fn is_empty(&self) -> bool {
        !self.parts.values().any(Wear::present)
    }

    /// Nombre de composants dont l'état n'est plus celui de cet autre rapport.
    pub fn changes(&self, old: &Self) -> usize {
        self.parts.iter().filter(|(part, wear)| old.parts.get(part) != Some(wear)).count()
    }

    /// Ce que le rapport dit d'un composant ; `None` s'il n'en parle pas. Un composant pas construit y est, sans
    /// intégrité ([`Wear::present`]).
    pub fn get(&self, part: Part) -> Option<Wear> {
        self.parts.get(&part).copied()
    }

    pub fn note_on(&self, part: Part) -> Option<&str> {
        self.notes.get(&part).map(String::as_str)
    }
}

fn without_tags(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut inside = false;
    for c in line.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            c if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// « Vannes bloquées ou endommagées: 3 sur 56 » → 3.
fn first_number(line: &str) -> Option<u32> {
    let start = line.find(|c: char| c.is_ascii_digit())?;
    let digits = &line[start..];
    digits[..digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len())].parse().ok()
}

/// « Usure : 25,98% » → 25,98 ; « ---% » → `None`.
fn percents(line: &str) -> Vec<Option<f64>> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(at) = rest.find('%') {
        let before = rest[..at].trim_end();
        let start = before.rfind(|c: char| !(c.is_ascii_digit() || c == ',' || c == '.')).map_or(0, |i| {
            i + before[i..].chars().next().map_or(1, char::len_utf8)
        });
        out.push(before[start..].replace(',', ".").parse::<f64>().ok().filter(|x| x.is_finite()));
        rest = &rest[at + 1..];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wear(integrity: f64, wear: f64) -> Option<Wear> {
        Some(Wear { integrity: Some(integrity), wear: Some(wear) })
    }

    #[test]
    fn les_pourcentages_d_une_ligne() {
        assert_eq!(percents("Boucle 3 : Intégrité : 100% | Usure : 25,98%    | "), [Some(100.0), Some(25.98)]);
        assert_eq!(percents("Unité 1 : intégrité : 100 %"), [Some(100.0)]);
        assert_eq!(percents("Boucle 1: Intégrité: ---%  | Usure: ---%"), [None, None]);
        assert_eq!(percents("Usure : 021%"), [Some(21.0)]);
        assert_eq!(percents("完整性：100%"), [Some(100.0)]);
        assert!(percents("Événements : Surcharge").is_empty());
    }

    /// Extraits du rapport de la partie de l'auteur (29/12/2026), dans leur ordre : les réchauffeurs du
    /// pressuriseur y suivent les vannes, les bancs de résistances viennent avant les transformateurs.
    const LIVE: &str = "<p style=\"font-family:consolas\"><b><span style=\"color: yellow;\">CŒUR DU RÉACTEUR</span></b><br><br>\
        Intégrité: 100%<br>Usure: 007% <br>Concentration en iode: 11841,47 ppm<br>Éléments combustibles coincés: 0<br><br>\
        <b><span style=\"color: yellow;\">BARRES DE COMMANDE</span></b><br><br>Intégrité globale : 100%<br><br>Capacité d'absorption :<br>\
        Barres   | 01   | 02   | 03   | 04   | 05   | 06   | 07   | 08<br>\
        Groupe 1 | 50% | 50% | 50% | 49% | 50% | 50% | 50% | 50%<br>\
        Groupe 2 | ---% | ---% | ---% | ---% | ---% | ---% | ---% | ---%<br><br>\
        <b><span style=\"color: yellow;\">CARTE DES BARRES DE COMMANDE</span></b><br><br>Statut : ACTIVE<br>Endommagée : ---<br><br>\
        <b><span style=\"color: yellow;\">POMPES DE CIRCULATION</span></b><br><br>CIRCUIT PRIMAIRE<br>\
        Boucle 1 : Intégrité : ---% | Usure : ---%    | <br>Boucle 2 : Intégrité : ---% | Usure : ---%    | <br>\
        Boucle 3 : Intégrité : 100% | Usure : 25,56%    | <br><br>CIRCUIT SECONDAIRE<br>\
        Boucle 1 : Intégrité : ---% | Usure : ---%    | <br>Boucle 2 : Intégrité : ---% | Usure : ---%    | <br>\
        Boucle 3 : Intégrité : 100% | Usure : 22,31%    | <br><br>CIRCUIT DE REFROIDISSEMENT<br>\
        Intégrité : 100% | Usure : 17,09%    | <br><br>\
        <b><span style=\"color: yellow;\">POMPES DE REMPLISSAGE</span></b><br><br>\
        Circuit primaire | Intégrité : 100% | Usure : 0%  | <br>Circuit secondaire | Intégrité : 100% | Usure : 3,48%  | <br>\
        Piscine du cœur | Intégrité : 100% | Usure : 0,1%  | Événements : Pompe fonctionnant à sec<br>\
        Réservoir externe | Intégrité : 100% | Usure : 4,22%  | <br>\
        <br><b>ZONES CONTAMINÉES</b><br><br>Décontamination nécessaire dans 0 zones<br><br>\
        <b>COMBINAISONS DE PROTECTION</b><br><br> Intégrité : 100% <br>Contaminé : 0 <br><br>\
        <b><span style=\"color: yellow;\">PRESSURISEUR</span></b><br><br>Intégrité: 100%<br><br>\
        <b><span style=\"color: yellow;\">CONDENSEUR</span></b><br><br>Intégrité: 98%<br><br>\
        <b><span style=\"color: yellow;\">GROUPES TURBOALTERNATEURS</span></b><br><br>\
        Boucle 1 : Intégrité : 100% | Usure : 000%<br><br>Boucle 2 : Intégrité : 100% | Usure : 000%<br><br>\
        Boucle 3 : Intégrité : 097% | Usure : 016%<br>Événements : Surcharge électrique. Désynchronisé avec le bus<br><br>\
        <b><span style=\"color: yellow;\">VANNES</span></b><br><br>Vannes bloquées ou endommagées: 2 sur 56 <br>\
        Vannes touchées par la corrosion: 7<br><br>\
        <b><span style=\"color: yellow;\">RÉCHAUFFEURS DU PRESSURISEUR</span></b><br><br>Intégrité: 100% | Usure: 014% <br><br>\
        <b><span style=\"color: yellow;\">BANCS DE RÉSISTANCES</span></b><br><br>\
        Banc 1 : Intégrité : 100% | Usure : 013% | Blocs : 4 / 4<br>Banc 2 : Intégrité : ---% | Usure : ---% | Blocs : 0 / 0<br><br>\
        <b><span style=\"color: yellow;\">TRANSFORMATEURS DE PUISSANCE</span></b><br><br>Unité 1 : Intégrité : 100% | Usure : 006%<br><br>\
        <b><span style=\"color: yellow;\">COLONNE D'IONS</span></b><br><br>Intégrité : 100%<br>Capacité d'absorption : 098%<br><br>\
        <b><span style=\"color: yellow;\">INTÉGRITÉ DES RÉSERVOIRS</span></b><br><br>RÉSERVOIR EXTERNE 100%<br><br>RÉSERVOIR DE GAZOLE 84%<br><br>\
        RÉSERVOIR DE RINÇAGE 100%<br><br>\
        <b><span style=\"color: yellow;\">ÉJECTEUR À JET DE VAPEUR</span></b><br>Intégrité : 100% | Usure : 8,2%<br><br>\
        <b><span style=\"color: yellow;\">POMPE D'INJECTION DE BORE</span></b><br><br>Intégrité : 100% | Usure : 0,47%  | <br><br>\
        <b><span style=\"color: yellow;\">GÉNÉRATEURS DIESEL</span></b><br><br>Unité 1 : intégrité : 100 %<br>Unité 2 : intégrité : 99 %<br><br>\
        <b><span style=\"color: yellow;\">POMPE À VIDE</span></b><br>Intégrité : 100% | Usure : 10,05% <br><br></p>";

    #[test]
    fn le_vrai_rapport_quel_que_soit_l_ordre_de_ses_parties() {
        let report = WearReport::parse(LIVE).expect("rapport lu");
        assert_eq!(report.get(Part::Core), wear(100.0, 7.0));
        assert_eq!(report.get(Part::PrimaryPump(0)).map(|w| w.present()), Some(false));
        assert_eq!(report.get(Part::PrimaryPump(2)), wear(100.0, 25.56));
        assert_eq!(report.get(Part::SgPump(2)), wear(100.0, 22.31));
        assert_eq!(report.get(Part::CirculationPump), wear(100.0, 17.09));
        assert_eq!(report.get(Part::MakeupPump), wear(100.0, 3.48));
        assert_eq!(report.get(Part::FillPump(2)), wear(100.0, 4.22));
        assert_eq!(report.get(Part::Alternator(2)), wear(97.0, 16.0));
        assert_eq!(report.get(Part::Heaters), wear(100.0, 14.0));
        assert_eq!(report.get(Part::Bank(0)), wear(100.0, 13.0));
        assert_eq!(report.get(Part::Transformer(0)), wear(100.0, 6.0));
        assert_eq!(report.get(Part::IonColumn), wear(100.0, 2.0));
        assert_eq!(report.get(Part::Tanks), Some(Wear { integrity: Some(84.0), wear: None }));
        assert_eq!(report.get(Part::Ejectors), wear(100.0, 8.2));
        assert_eq!(report.get(Part::DosingPump), wear(100.0, 0.47));
        assert_eq!(report.get(Part::Diesel(1)), Some(Wear { integrity: Some(99.0), wear: None }));
        assert_eq!(report.get(Part::VacuumPump), wear(100.0, 10.05));
        assert_eq!(report.get(Part::Condenser), Some(Wear { integrity: Some(98.0), wear: None }));
        assert_eq!(report.get(Part::SteamGen(2)), None, "pas dans cet extrait");
        assert_eq!(report.bad_valves, Some(2));
        assert!(!report.filtered);
    }

    /// Analyse faite pendant que les barres étaient sorties du cœur (partie de l'auteur du 29/12/2026).
    #[test]
    fn sans_barres_le_0_pour_cent_du_jeu_n_est_pas_une_integrite() {
        let rods = |html: &str| WearReport::parse(html).unwrap().get(Part::Rods).unwrap();
        assert_eq!(rods(LIVE).integrity, Some(100.0));
        let destroyed = LIVE.replace("Intégrité globale : 100%", "Intégrité globale : 000%");
        assert_eq!(rods(&destroyed).integrity, Some(0.0), "des barres détruites, elles, sont là");
        let row = |cell: &str| format!("Groupe 1 | {}<br>", [cell; 8].join(" | "));
        let out = destroyed.replace("Groupe 1 | 50% | 50% | 50% | 49% | 50% | 50% | 50% | 50%<br>", &row("---%"));
        assert_ne!(out, destroyed);
        assert!(!rods(&out).present());
    }

    #[test]
    fn les_remarques_du_jeu() {
        let report = WearReport::parse(LIVE).unwrap();
        assert_eq!(report.note_on(Part::Alternator(2)), Some("Surcharge électrique. Désynchronisé avec le bus"));
        assert_eq!(report.note_on(Part::FillPump(1)), Some("Pompe fonctionnant à sec"));
        assert_eq!(report.note_on(Part::PrimaryPump(2)), None);
        assert_eq!(report.note_on(Part::Bank(0)), None, "le nombre de blocs n'est pas une remarque");
    }

    /// En anglais, les balises d'un titre peuvent être dans l'autre sens, et une usure forte est colorée.
    #[test]
    fn le_rapport_dans_une_autre_langue() {
        let english = "<p><b><span style=\"color: yellow;\">REACTOR CORE</span></b><br><br>Integrity: 100%<br>Wear: 007% <br><br>\
            <span style=\"color: yellow;\"><b>CONTROL ROD CIRCUIT BOARD</b></span><br><br>Status: OK<br><br>\
            <b><span style=\"color: yellow;\">EMERGENCY BATTERIES</span></b><br><br>Health: 100% <br><br>\
            <b><span style=\"color: yellow;\">VACUUM PUMP</span></b><br>Integrity: <span style=\"color: yellow;\">88%</span> | \
            <span style=\"color: red;\">Wear: 91.2%</span> <br></p>";
        let report = WearReport::parse(english).unwrap();
        assert_eq!((report.get(Part::Core), report.get(Part::VacuumPump)), (wear(100.0, 7.0), wear(88.0, 91.2)));
        for (n, (section, titles)) in TITLES.iter().enumerate() {
            for title in titles {
                assert_eq!(Section::titled(title), Some(*section), "{title}");
                assert!(!TITLES[..n].iter().any(|(_, others)| others.contains(title)), "« {title} » en double");
            }
        }
    }

    /// Titre de cette partie dans cette langue, selon la version du jeu.
    fn title(section: Section, lang: usize, updated: bool) -> &'static str {
        let renamed = RENAMED.iter().filter(|(l, _)| updated && *l == lang).flat_map(|(_, titles)| *titles).find(|(s, _)| *s == section);
        renamed.map_or_else(|| TITLES.iter().find(|(s, _)| *s == section).unwrap().1[lang], |(_, title)| *title)
    }

    /// Un rapport complet, dont chaque partie a une ligne à 90 % d'intégrité et 20 % d'usure.
    fn full(lang: usize, updated: bool, skipped: &[&str]) -> String {
        let titles = TITLES.iter().map(|(section, _)| title(*section, lang, updated));
        titles.chain(skipped.iter().copied()).map(|t| format!("<b><span>{t}</span></b><br><br>1: 90% | 20%<br><br>")).collect()
    }

    /// Toutes les langues du jeu, avant et après la mise à jour qui a renommé des titres.
    #[test]
    fn chaque_partie_se_lit_dans_toutes_les_versions_du_jeu() {
        for lang in 0..7 {
            for (updated, skipped) in [(true, SKIPPED[lang]), (false, &["UN TITRE D'AVANT"][..])] {
                let report = WearReport::parse(&full(lang, updated, skipped)).unwrap();
                let read = |part: Part| report.get(part).is_some_and(|w| w.present());
                for (section, _) in &TITLES {
                    let part = match section {
                        Section::Core => Part::Core,
                        Section::Rods => Part::Rods,
                        Section::IonColumn => Part::IonColumn,
                        Section::Tanks => Part::Tanks,
                        Section::Valves => continue,
                        _ => section.part(0).unwrap(),
                    };
                    assert!(part == Part::Rods && report.get(part).is_some() || read(part), "langue {lang}, à jour {updated} : {part:?}");
                }
                // L'ukrainien n'a pas changé : rien n'y dit que le jeu est d'avant.
                let unknown = usize::from(!updated && lang == 5);
                assert_eq!((report.unread.len(), report.filtered), (unknown, false), "langue {lang}, à jour {updated} : {:?}", report.unread);
            }
        }
        // Aucun titre ne désigne deux parties.
        let renamed: Vec<&str> = RENAMED.iter().flat_map(|(_, titles)| titles.iter().map(|(_, title)| *title)).collect();
        for (n, title) in renamed.iter().chain(SKIPPED.iter().flat_map(|titles| *titles)).enumerate() {
            assert!(!TITLES.iter().any(|(_, titles)| titles.contains(title)), "« {title} » en double");
            assert!(!renamed[..n.min(renamed.len())].contains(title), "« {title} » en double");
        }
    }

    /// La prochaine mise à jour qui renommera une partie : le pilote dit ce qu'il n'a pas su lire, et ne croit pas
    /// le rapport filtré.
    #[test]
    fn un_titre_inconnu_est_signale() {
        let html = full(6, true, SKIPPED[6]).replace("凝汽器", "新标题");
        let report = WearReport::parse(&html).unwrap();
        assert_eq!((report.unread.as_slice(), report.filtered, report.get(Part::Condenser)), (&["新标题".to_string()][..], false, None));
        // Filtré, avec un titre inconnu : les deux se voient.
        let start = html.find("<b><span>汽轮机").unwrap();
        let report = WearReport::parse(&html[start..]).unwrap();
        assert_eq!((report.unread.len(), report.filtered), (0, true));
        let report = WearReport::parse(&html[html.find("<b><span>新标题").unwrap()..]).unwrap();
        assert_eq!((report.unread.len(), report.filtered), (1, true));
    }

    /// Le jeu ne va pas à la ligne après ce titre-là : la partie suivante s'y colle.
    #[test]
    fn une_partie_collee_au_titre_d_avant_se_lit() {
        let glued = "<b><span style=\"color: red;\">RAYONNEMENT ÉMIS</span></b><b><span style=\"color: yellow;\">POMPE À VIDE";
        let html = LIVE.replace("<b><span style=\"color: yellow;\">POMPE À VIDE", glued);
        assert_ne!(html, LIVE);
        assert_eq!(WearReport::parse(&html), WearReport::parse(LIVE));
        let counted = html.replace("RAYONNEMENT ÉMIS</span></b>", "FRAGMENTS DE BARRES DE CONTRÔLE</span></b><br><br>Quantité : 3");
        assert_eq!(WearReport::parse(&counted), WearReport::parse(LIVE));
    }

    /// Filtre « seulement les dangers » de la tablette : le rapport ne garde que ce qui se répare.
    #[test]
    fn un_rapport_filtre_se_lit_et_se_reconnait() {
        let start = LIVE.find("<b><span style=\"color: yellow;\">POMPE À VIDE").unwrap();
        let report = WearReport::parse(&LIVE[start..]).unwrap();
        assert!(report.filtered);
        assert_eq!(report.get(Part::VacuumPump), wear(100.0, 10.05));
        assert_eq!(report.get(Part::Core), None);
    }

    /// Un titre inconnu : ce qui suit n'est attribué à personne.
    #[test]
    fn une_partie_inconnue_ne_deborde_pas_sur_la_precedente() {
        let html = LIVE.replace("BANCS DE RÉSISTANCES", "BANCS TOUT NEUFS");
        let report = WearReport::parse(&html).unwrap();
        assert_eq!((report.get(Part::Bank(0)), report.get(Part::Heaters)), (None, wear(100.0, 14.0)));
        assert_eq!(WearReport::parse(""), None);
        assert_eq!(WearReport::parse("<p>NOT FOUND</p>"), None);
    }

    #[test]
    fn le_rapport_du_faux_jeu_se_lit() {
        let sim = crate::sim::Sim::new();
        let report = WearReport::parse(&sim.maintenance_report()).expect("rapport lu");
        assert_eq!(report.get(Part::Core), wear(100.0, sim.wear_of(Part::Core)));
        for i in 0..LOOPS {
            assert!([Part::Turbine(i), Part::SteamGen(i), Part::PrimaryPump(i)].iter().all(|p| report.get(*p).unwrap().present()));
        }
        assert_eq!(report.get(Part::VacuumPump).unwrap().wear, Some(sim.wear_of(Part::VacuumPump)));
        assert_eq!(report.get(Part::Diesel(1)).map(|w| w.present()), Some(false));
        assert_eq!(report.get(Part::Bank(3)).unwrap().present(), sim.banks.as_ref().unwrap().built[3]);
    }
}
