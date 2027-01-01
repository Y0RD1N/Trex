//! Las de `scripts/office.test.mjs`: reparto de plantas y despachos, sitio de cada dinosaurio, recorridos, tamaño y textos.
use core::prelude::v1::test;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::building::*;
use super::daylight::{sky_at, sky_hour, Light, DISC};
use super::lettering::{fit_text, text_width, writable};
use super::motion::{pacing, route, Baby, Leg, Place, Riding, Traffic, ADULT_CENTER};
use super::paint::{self, ATLAS};
use super::rooms::{self, Agent, Style, FREE, GENERAL, LEISURE_W, LOUNGE, MAIL, MEETING, NOOK_GROW, OFFICE, RACKS};
use super::stage::{area_box, fit_stage, zoom_on, Area, Focus, Taken, View, SKY_ROOM};

fn project(id: &str, name: &str) -> Project { Project { id: id.into(), name: name.into(), general: id == "g" } }
fn projects() -> Vec<Project> { [("g", "General"), ("a", "trex"), ("b", "nóminas"), ("c", "mangi")].map(|(id, name)| project(id, name)).into() }
fn only(ids: &str) -> Vec<Project> { projects().into_iter().filter(|project| ids.contains(&project.id)).collect() }

fn chat(id: &str, project: &str, agent: Agent, mood: Mood) -> Chat {
    Chat { id: id.into(), project: project.into(), agent, title: id.into(), profile: "Claude Code".into(), mood, activity: None, need: None, tasks: (0, 0), updated_at: 1000, babies: Vec::new(), partner: None }
}
fn rest(id: &str, project: &str) -> Chat { chat(id, project, Agent::Claude, Mood::Idle) }
fn busy(id: &str, project: &str) -> Chat { chat(id, project, Agent::Claude, Mood::Work) }
fn late(chat: Chat, updated_at: u64) -> Chat { Chat { updated_at, ..chat } }

fn signs(building: &Building) -> Vec<Option<&str>> { building.floors.iter().map(|floor| floor.sign.as_deref()).collect() }
fn spots(building: &Building, chats: &[Chat]) -> Spots { place_all(building, chats, &Spots::default()).spots }
fn kinds(building: &Building) -> Vec<RoomKind> { building.rooms.iter().filter(|room| room.level == 0 && room.area.x >= INSIDE_X + 200).map(|room| room.kind).collect() }

#[test]
fn a_floor_for_each_project_in_sight_a_room_for_each_chat_and_general_on_the_ground() {
    let building = build(&projects(), &[rest("1", "a"), chat("2", "a", Agent::Codex, Mood::Idle), rest("3", "c"), rest("4", "g")]);
    assert_eq!(signs(&building), [Some("mangi"), Some("nóminas"), Some("trex"), Some("General")], "el primer proyecto, junto al puente");
    assert_eq!(building.floors.iter().map(|floor| floor.level).collect::<Vec<_>>(), [3, 2, 1, 0]);
    let two = building.room("2").unwrap();
    assert_eq!((two.kind, two.agent, building.room("4").unwrap().level), (RoomKind::Office, Some(Agent::Codex), 0));
    let keys: HashSet<&str> = building.rooms.iter().map(|room| room.key.as_str()).chain(building.floors.iter().map(|floor| floor.key.as_str())).collect();
    assert_eq!(keys.len(), building.rooms.len() + building.floors.len(), "las claves no se repiten");
}

#[test]
fn the_floors_are_the_projects_of_the_side_bar() {
    let chats = [rest("1", "a"), rest("2", "b"), busy("3", "c")];
    assert_eq!(signs(&build(&only("ac"), &chats)), [Some("mangi"), Some("trex"), None], "sin General, la planta baja no lleva su nombre");
    let turned: Vec<Project> = [0, 3, 1].map(|index| projects()[index].clone()).into();
    assert_eq!(signs(&build(&turned, &chats)), [Some("trex"), Some("mangi"), Some("General")]);
    assert_eq!(signs(&build(&only("gb"), &[])), [Some("nóminas"), Some("General")], "un proyecto sin chats también tiene planta");
    assert!(!build(&only("ga"), &chats).rooms.iter().any(|room| matches!(room.chat.as_deref(), Some("2" | "3")) || matches!(room.project.as_deref(), Some("b" | "c"))), "de los que no se ven no queda nada");
    assert_eq!(signs(&build(&only("g"), &[])), [None, Some("General")], "Trex nunca se queda sin plantas");
    assert_eq!(signs(&build(&[], &[])), [None, None]);
    let free: BTreeSet<Option<String>> = build(&only("gb"), &[]).rooms.iter().filter(|room| room.kind == RoomKind::Free).map(|room| room.project.clone()).collect();
    assert_eq!(free, [Some("b".to_string()), Some("g".to_string())].into(), "y un despacho libre para abrir el primer chat");
    // Con General oculto, su despacho es una sala de espera.
    assert_eq!(kinds(&build(&only("a"), &[busy("1", "g")])), [RoomKind::Lounge, RoomKind::Mail]);
    assert_eq!(kinds(&build(&only("ga"), &[])), [RoomKind::Free, RoomKind::Mail]);
}

#[test]
fn hiding_a_project_leaves_the_others_as_they_were() {
    let names = ["trex", "nóminas", "mangi", "skydive", "tienda-web", "api", "blog"];
    let natural: Vec<&str> = names.iter().enumerate().filter(|(index, name)| names.iter().position(|other| Style::of(other) == Style::of(name)) == Some(*index)).map(|(_, name)| *name).collect();
    assert!(natural.len() >= 4);
    let chats = [busy("1", "trex"), rest("2", "mangi")];
    let looks = |list: &[&str]| -> HashMap<String, Style> { build(&[project("g", "General")].into_iter().chain(list.iter().map(|name| project(name, name))).collect::<Vec<_>>(), &chats).floors.into_iter().map(|floor| (floor.key, floor.style)).collect() };
    let whole = looks(&natural);
    for hidden in &natural { for (key, style) in looks(&natural.iter().copied().filter(|name| name != hidden).collect::<Vec<_>>()) { assert_eq!(whole.get(&key), Some(&style), "{key} sin {hidden}"); } }
    // Las claves salen del proyecto: la ficha y la cámara siguen en su planta aunque se añada otra debajo.
    let (low, high) = (build(&only("gc"), &chats), build(&projects(), &chats));
    assert_eq!((low.floors[0].key.as_str(), low.floors[0].level, high.floors[0].key.as_str(), high.floors[0].level), ("floor-c", 1, "floor-c", 3));
}

#[test]
fn one_more_chat_adds_a_room_and_only_the_awake_raise_another_floor() {
    let many = |count: usize, mood: Mood| build(&only("ga"), &(0..count).map(|index| late(chat(&format!("c{index}"), "a", Agent::Claude, mood), index as u64)).collect::<Vec<_>>());
    let offices = |building: &Building| -> BTreeSet<String> { building.rooms.iter().filter(|room| room.kind == RoomKind::Office).map(|room| room.key.clone()).collect() };
    assert_eq!([1, 3, 12].map(|count| many(count, Mood::Idle).floors.len()), [2, 2, 2]);
    assert_eq!(offices(&many(12, Mood::Idle)), ["c10", "c11", "c9"].map(String::from).into(), "los que descansan dejan sitio a los cuartitos: despacho, los tres últimos");
    assert_eq!([5, 6, 11].map(|count| many(count, Mood::Work).floors.len()), [2, 3, 4]);
    assert_eq!(signs(&many(6, Mood::Work)), [None, Some("trex"), Some("General")], "solo la primera lleva el nombre");
    for count in [5, 6, 11] { assert_eq!(offices(&many(count, Mood::Work)).len(), count); }
}

#[test]
fn general_keeps_two_rooms_on_the_ground_and_goes_up_if_more_work() {
    let working = |count: usize| (0..count).map(|index| busy(&format!("g{index}"), "g")).collect::<Vec<_>>();
    assert_eq!(kinds(&build(&only("ga"), &working(1))), [RoomKind::Office, RoomKind::Mail]);
    assert_eq!(kinds(&build(&only("ga"), &working(2))), [RoomKind::Office, RoomKind::Office]);
    assert_eq!(kinds(&build(&only("ga"), &[Chat { partner: Some(Agent::Codex), ..busy("p", "g") }])), [RoomKind::Meeting, RoomKind::Free]);
    assert_eq!(signs(&build(&only("ga"), &working(4))), [Some("General"), Some("trex"), Some("General")]);
}

/// Oficinas de todo tipo, siempre las mismas: la suerte sale de una semilla.
fn offices(times: usize) -> Vec<(Vec<Chat>, Building)> {
    let mut seed = 7u32;
    let mut next = |top: usize| { seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); seed as usize % top };
    let names = ["trex", "nóminas", "mangi", "skydive", "tienda-web", "api", "blog", "docs", "facturas"];
    (0..times).map(|_| {
        let mut all: Vec<Project> = names[..next(names.len() + 1)].iter().map(|name| project(name, name)).collect();
        if all.is_empty() || next(5) > 0 { all.insert(0, project("g", "General")); }
        let chats: Vec<Chat> = (0..next(26)).map(|index| {
            let home = all[next(all.len())].id.clone();
            let (agent, mood) = (Agent::ALL[next(4)], [Mood::Work, Mood::Ask, Mood::Done, Mood::Idle, Mood::Idle, Mood::Idle, Mood::Off][next(7)]);
            Chat { partner: (next(6) == 0).then_some(Agent::Codex), updated_at: next(1000) as u64, ..chat(&format!("c{index}"), &home, agent, mood) }
        }).collect();
        let building = build(&all, &chats);
        (chats, building)
    }).collect()
}

#[test]
fn whoever_comes_the_floors_are_full_nothing_overlaps_and_every_drawing_reaches() {
    for (chats, building) in offices(400) {
        for (index, floor) in building.floors.iter().enumerate() {
            let inside = floor.area.x..floor.area.x + floor.area.w;
            let mut row: Vec<&Room> = building.rooms.iter().filter(|room| room.level == floor.level && inside.contains(&room.area.x)).collect();
            row.sort_by_key(|room| room.area.x);
            let mut x = floor.area.x;
            for room in row { assert_eq!(room.area.x, x, "{} deja un hueco", room.key); x += room.area.w + PARTITION; }
            assert_eq!(x - PARTITION, floor.area.x + floor.area.w, "la planta {} no se llena", floor.level);
            assert_eq!(floor.area.w, if building.attic && index == 0 { ATTIC_W } else if floor.level > 0 { INSIDE_W } else { 182 });
            assert!(ATLAS.pieces.contains_key(&format!("wall-{}", floor.style.name())));
        }
        for room in &building.rooms {
            assert!(room.area.x >= 0 && room.area.x + room.area.w <= WIDTH && room.area.y >= 0, "{}", room.key);
            let Some(art) = &room.art else { continue };
            let dark = matches!(room.kind, RoomKind::Office | RoomKind::Meeting | RoomKind::Free | RoomKind::Nook | RoomKind::Servers).then(|| format!("{art}-dark"));
            for name in [art.clone()].into_iter().chain(dark) { let cut = ATLAS.pieces[&name]; assert!(cut.w >= room.area.w && cut.h == room.area.h, "{name} a {}", room.area.w); }
        }
        for chat in chats.iter().filter(|chat| chat.awake()) { assert!(building.room(&chat.id).is_some(), "quien está despierto tiene despacho"); }
        if chats.iter().any(|chat| chat.partner.is_some()) { continue; }
        for floor in &building.floors {
            let here: Vec<&String> = building.rooms.iter().filter(|room| room.level == floor.level).filter_map(|room| room.art.as_ref()).collect();
            assert_eq!(here.iter().collect::<HashSet<_>>().len(), here.len(), "cuartos repetidos en una planta: {here:?}");
        }
        let all: Vec<&String> = building.rooms.iter().filter(|room| matches!(room.kind, RoomKind::Office | RoomKind::Nook)).filter_map(|room| room.art.as_ref()).collect();
        assert!(all.iter().collect::<HashSet<_>>().len() == all.len() || chats.len() > 12, "cuartos repetidos: {all:?}");
    }
}

#[test]
fn each_project_has_its_style_and_keeps_it() {
    let styles = |building: &Building| -> BTreeMap<String, &'static str> { building.floors.iter().filter_map(|floor| Some((floor.sign.clone()?, floor.style.name()))).collect() };
    let chats = ["a", "b", "c"].map(|id| rest(id, id));
    assert_eq!(styles(&build(&projects(), &chats)), [("trex", "ladrillo"), ("nóminas", "madera"), ("mangi", "vineta"), ("General", "general")].map(|(name, style)| (name.to_string(), style)).into());
    assert_eq!(styles(&build(&only("c"), &chats[2..]))["mangi"], "vineta");
    let many: Vec<Project> = (0..rooms::COUNT * 2 + 2).map(|index| project(&format!("p{index}"), "mismo nombre")).collect();
    let mut seen: Vec<Style> = build(&many, &[]).floors.iter().map(|floor| floor.style).collect();
    seen.pop();
    seen.reverse();
    for round in 0..2 { assert_eq!(seen[round * rooms::COUNT..(round + 1) * rooms::COUNT].iter().collect::<HashSet<_>>().len(), rooms::COUNT, "mientras hay estilos, no se repite ninguno"); }
    assert!(seen.windows(2).all(|pair| pair[0] != pair[1]), "dos plantas seguidas nunca se parecen");
}

#[test]
fn a_floor_without_chats_shows_its_own_rooms_and_its_playroom() {
    let mut all = vec![project("g", "General")];
    all.extend(Style::all().map(|style| project(&format!("p{}", style.0), &(0..).map(|n| format!("p{n}")).find(|name| Style::of(name) == style).unwrap())));
    all.push(project("z", "remate"));
    let building = build(&all, &[]);
    for style in Style::all() {
        let floor = building.floor(&format!("floor-p{}", style.0)).unwrap();
        let here: Vec<&str> = building.rooms.iter().filter(|room| room.level == floor.level && room.kind == RoomKind::Nook).filter_map(|room| room.art.as_deref()).collect();
        assert_eq!(floor.style, style);
        assert!(here.contains(&style.play()), "{}: {here:?}", style.name());
        assert!(here.iter().all(|art| *art == style.play() || *art == format!("meeting-{}", style.name()) || style.nooks().iter().any(|(name, _)| name == art)), "{}: {here:?}", style.name());
    }
}

#[test]
fn the_top_floor_leaves_a_terrace_if_it_has_room_to_spare() {
    let top = |count: usize, mood: Mood| build(&only("gac"), &[rest("base", "a")].into_iter().chain((0..count).map(|index| chat(&format!("c{index}"), "c", Agent::Claude, mood))).collect::<Vec<_>>()).attic;
    assert_eq!([1, 2, 5].map(|count| top(count, Mood::Idle)), [true; 3]);
    assert!(!top(3, Mood::Work));
    assert!(!build(&only("ga"), &[rest("sola", "a")]).attic, "con una sola planta, la azotea entera");
}

#[test]
fn the_rooms_measure_what_their_drawings_do() {
    let wide = |name: &str| ATLAS.pieces.get(name).map_or(0, |cut| cut.w);
    for style in Style::all() {
        for (name, w) in style.nooks() { assert_eq!(wide(name), w + NOOK_GROW, "{name}"); }
        assert_eq!((wide(style.play()), wide(&format!("{}-dark", style.play()))), (LEISURE_W, LEISURE_W));
    }
    assert_eq!(Style::all().map(Style::play).collect::<HashSet<_>>().len(), rooms::COUNT, "una sala de recreo por estilo");
    for name in RACKS { assert!(wide(name) > 0, "{name}"); }
    for style in Style::all().chain([GENERAL]) {
        assert_eq!((wide(&format!("free-{}", style.name())), wide(&format!("meeting-{}", style.name()))), (FREE.w + FREE.grow, MEETING.w));
        for agent in Agent::ALL { for look in 0..agent.looks() { assert_eq!(wide(&format!("{}{look}-{}", agent.id(), style.name())), OFFICE.w + OFFICE.grow); } }
    }
    assert_eq!((wide("mail"), wide("lounge")), (MAIL.w + MAIL.grow, LOUNGE.w + LOUNGE.grow));
}

#[test]
fn who_works_is_in_its_room_and_who_waits_at_home() {
    let chats = [busy("trabaja", "a"), chat("pide", "a", Agent::Trex, Mood::Ask), chat("acaba", "a", Agent::Agy, Mood::Done), late(chat("reciente", "a", Agent::Codex, Mood::Idle), 9), late(rest("lee", "a"), 8),
        late(chat("corre", "a", Agent::Codex, Mood::Idle), 7), late(chat("cerrado", "a", Agent::Trex, Mood::Off), 99)];
    let spots = self::spots(&build(&projects(), &chats), &chats);
    let at = |id: &str| { let spot = spots.get(id).unwrap(); (spot.room.as_str(), spot.pose) };
    assert_eq!(["trabaja", "pide", "acaba"].map(at), [("trabaja", Pose::Work), ("pide", Pose::Ask), ("acaba", Pose::Done)]);
    assert_eq!(["reciente", "lee", "corre", "cerrado"].map(|id| at(id).0), ["canteen", "den-claude", "den-codex", "den-trex"], "al comedor va el último en responder");
    assert_eq!(spots.iter().count(), chats.len());
    let pair = [rest("uno", "a"), chat("dos", "a", Agent::Trex, Mood::Idle)];
    assert_eq!(self::spots(&build(&projects(), &pair), &pair).iter().map(|(_, spot)| spot.room.clone()).collect::<BTreeSet<_>>(), ["den-claude", "den-trex"].map(String::from).into(), "con poca gente, cada uno en su planta");
}

#[test]
fn who_does_not_fit_is_counted_and_nobody_shares_a_seat() {
    for (chats, building) in offices(200) {
        let placed = place_all(&building, &chats, &Spots::default());
        let taken: Vec<String> = placed.spots.iter().map(|(_, spot)| format!("{} {} {}", spot.room, spot.seat, spot.flip)).collect();
        assert_eq!(taken.iter().collect::<HashSet<_>>().len(), taken.len());
        assert_eq!(chats.iter().filter(|chat| placed.spots.has(&chat.id)).count() + placed.hidden.values().sum::<usize>(), chats.len());
        for (_, spot) in placed.spots.iter() { assert!(ATLAS.sprites.contains_key(&format!("{}-{}", spot.agent.id(), spot.pose.id()))); }
        assert_eq!(place_all(&building, &chats, &placed.spots).spots, placed.spots, "volver a repartir sin cambios no mueve a nadie");
    }
}

#[test]
fn who_stays_in_the_same_room_keeps_its_seat() {
    let first = [late(rest("a1", "a"), 5)];
    let before = spots(&build(&projects(), &first), &first);
    let chats = [late(rest("a2", "a"), 9), first[0].clone()];
    let building = build(&projects(), &chats);
    let seats = |spots: &Spots| ["a1", "a2"].map(|id| spots.get(id).unwrap().seat);
    assert_eq!(seats(&place_all(&building, &chats, &before).spots), [0, 1]);
    assert_eq!(seats(&spots(&building, &chats)), [1, 0], "sin memoria, el más reciente elige primero");
}

#[test]
fn a_chat_of_two_has_a_meeting_room_and_the_second_is_there_only_while_they_work() {
    let pair = |mood| [Chat { partner: Some(Agent::Codex), ..chat("pareja", "a", Agent::Claude, mood) }];
    let (working, resting) = (pair(Mood::Work), pair(Mood::Idle));
    let building = build(&projects(), &working);
    let here = spots(&building, &working);
    assert_eq!(building.room("pareja").unwrap().kind, RoomKind::Meeting);
    let second = here.get(&partner_id("pareja")).unwrap();
    assert_eq!((here.get("pareja").unwrap().room.as_str(), second.room.as_str(), second.agent), ("pareja", "pareja", Agent::Codex));
    assert_eq!(spots(&build(&projects(), &resting), &resting).iter().map(|(id, _)| id.to_string()).collect::<Vec<_>>(), ["pareja"]);
}

#[test]
fn every_drawing_the_view_asks_for_exists() {
    for agent in Agent::ALL {
        for pose in [Pose::Work, Pose::Ask, Pose::Done, Pose::Coffee, Pose::Sleep, Pose::Talk, Pose::Walk] { assert!(ATLAS.sprites.contains_key(&format!("{}-{}", agent.id(), pose.id()))); }
        for name in [format!("baby-{}", agent.id()), format!("baby-{}-back", agent.id())] { assert!(ATLAS.sprites.contains_key(&name), "{name}"); }
        assert!(agent == Agent::Agy || ATLAS.sprites.contains_key(&format!("screen-{}", agent.id())));
    }
    for name in ["screen-ask", "screen-done", "screen-term", "desk-on", "desk-off", "fire", "embers", "leds", "steam", "beacon", "plan", "talk-left", "talk-right", "capsule", "cabin"] { assert!(ATLAS.sprites.contains_key(name), "{name}"); }
    for name in ["house", "cave", "bridge", "basement", "roof", "garden", "terrace", "shaft", "shaft-low", "slab", "facade", "exit", "porch", "tunnel", "lobby", "mail", "van", "volcano", "hills", "city", "ground", "disc", "halo", "lamp", "bench"] { assert!(ATLAS.pieces.contains_key(name), "{name}"); }
    for name in (1..=8).map(|bone| format!("bone{bone}")).chain((1..=4).map(|level| format!("lava{level}"))) { assert!(ATLAS.pieces.contains_key(&name), "{name}"); }
    let (disc, city) = (ATLAS.pieces["disc"], ATLAS.pieces["city"]);
    assert_eq!((disc.w, disc.h), (DISC, DISC));
    assert!(ATLAS.sleepy.len() > 300 && ATLAS.sleepy.iter().all(|(x, y)| *x >= 0 && x + 2 <= city.w && *y >= 0 && y + 2 <= city.h));
}

#[test]
fn the_light_follows_the_hour_and_a_chosen_one_shows_its_own_sky() {
    let of = |hour: f64| Light::at(hour);
    assert_eq!((0..24).map(|hour| of(f64::from(hour))).collect::<Vec<_>>(), [vec![Light::Night; 6], vec![Light::Morning; 4], vec![Light::Day; 7], vec![Light::Evening; 3], vec![Light::Night; 4]].concat());
    assert_eq!([5.99, 9.99, 16.99, 19.99].map(of), [Light::Night, Light::Morning, Light::Day, Light::Evening]);
    for light in Light::ALL { for hour in [3., 13.] { assert_eq!(of(sky_hour(light, hour)), light); } }
    assert_eq!((sky_hour(Light::Night, 3.), sky_hour(Light::Day, 16.5)), (3., 16.5));
}

#[test]
fn the_sun_and_the_moon_cross_the_sky_without_leaving_it_or_hiding_behind_the_building() {
    for (w, h) in [(1440., 816.), (1920., 1040.), (900., 700.), (560., 760.), (380., 700.)] { for street in [288, 320, 690] {
        let world = fit_stage(View { w, h }, street, 1., Focus::All).world;
        let place = |hour: f64| sky_at(hour % 24., world, street).disc;
        for hour in (0..96).map(|quarter| f64::from(quarter) / 4.) {
            let (x, y) = place(hour);
            assert!(x >= 0 && x + DISC <= world.w && y >= 0 && y < world.y + street, "{w}x{h}, calle {street}, {hour} h");
            if x + DISC > world.x + 1 && x < world.x + WIDTH - 1 { assert!(y * 2 + DISC < world.y * 2, "tapado: {w}x{h}, calle {street}, {hour} h"); }
        }
        for (from, to) in [(24, 79), (80, 119)] { for quarter in from..to { assert!(place(f64::from(quarter + 1) / 4.).0 >= place(f64::from(quarter) / 4.).0, "siempre hacia la derecha"); } }
    } }
    let world = fit_stage(View { w: 1440., h: 816. }, 318, 1., Focus::All).world;
    let sky = |hour: f64| sky_at(hour, world, 318);
    assert!([6., 8., 12., 18.5].into_iter().all(|hour| (sky(hour).stars, sky(hour).asleep) == (0., 0.)));
    assert!(sky(19.5).stars > 0. && sky(19.5).stars < sky(20.5).stars && [23., 0., 3.].into_iter().all(|hour| sky(hour).stars == 1.));
    assert!(sky(21.).asleep == 0. && sky(3.).asleep == 1. && sky(0.).asleep > 0. && sky(0.).asleep < 1. && sky(5.5).asleep < 1.);
}

#[test]
fn the_summary_says_first_what_waits_for_you() {
    let need = Need { kind: Wants::Permission, item: Some("p".into()), label: "Ejecutar npm test".into(), full: Some("npm test".into()), command: true, note: None };
    let of = |id: &str, mood: Mood| chat(id, "a", Agent::Claude, mood);
    let first = summarize(&[Chat { need: Some(need), ..of("Uno", Mood::Ask) }, of("Dos", Mood::Work)]);
    assert_eq!((first.text.as_str(), first.chat.as_deref(), first.mood), ("«Uno» te necesita: Ejecutar npm test", Some("Uno"), Some(Mood::Ask)));
    assert_eq!(summarize(&[of("1", Mood::Ask), of("2", Mood::Ask)]).text, "2 chats esperan tu respuesta.");
    assert_eq!(summarize(&[Chat { babies: vec!["x".into()], ..of("Uno", Mood::Work) }]).text, "«Uno» está trabajando con un subagente.");
    assert_eq!(summarize(&[of("Uno", Mood::Done), of("Dos", Mood::Work), of("Tres", Mood::Work)]).text, "«Uno» ha terminado y 2 chats están trabajando.");
    assert_eq!(summarize(&[of("Uno", Mood::Idle)]).mood, None);
    assert!(summarize(&[]).text.contains("vacía"));
}

#[test]
fn the_skeleton_is_whole_only_when_nothing_is_left() {
    let with = |mood: Mood, done: usize, total: usize| Chat { tasks: (done, total), ..chat("1", "a", Agent::Claude, mood) };
    assert_eq!(bones(&[]), (0, 0, 8));
    assert_eq!((bones(&[with(Mood::Work, 9, 10)]).2, bones(&[with(Mood::Work, 4, 4)]).2), (7, 8));
    assert_eq!(bones(&[with(Mood::Idle, 4, 4), with(Mood::Work, 0, 4)]).2, 0, "lo ya terminado en un chat en reposo no cuenta");
    assert_eq!([None, Some(0.), Some(20.), Some(50.), Some(80.), Some(95.)].map(lava), [0, 0, 1, 2, 3, 4]);
}

const TICK: f32 = 0.07;
fn run(traffic: &mut Traffic, seconds: f32) { for _ in 0..(seconds / TICK) as usize { traffic.step(TICK); } }
/// Lleva a uno a su sitio y devuelve por dónde ha pasado.
fn follow(traffic: &mut Traffic, id: &str) -> Vec<(f32, i32, f32)> {
    let mut path = Vec::new();
    while let Some(walker) = traffic.walkers.iter().find(|walker| walker.id == id) { path.push((walker.x, walker.level, walker.feet)); traffic.step(TICK); assert!(path.len() < 1400, "no llega"); }
    path
}

#[test]
fn from_home_to_the_office_over_the_bridge_and_from_the_cave_through_the_gallery() {
    let legs = |from: (f32, i32), to: (f32, i32)| Vec::from(route(Place { x: from.0, level: from.1 }, Place { x: to.0, level: to.1 }));
    assert_eq!(legs((60., 2), (400., 3)), [Leg::Walk(179.), Leg::Climb(1), Leg::Walk(254.), Leg::Lift(3), Leg::Walk(400.)], "baja por la barra");
    assert_eq!(legs((60., 0), (400., 1)), [Leg::Walk(171.), Leg::Climb(1), Leg::Walk(400.)], "sube por la escalera");
    assert_eq!(legs((60., -1), (400., 0)), [Leg::Walk(254.), Leg::Lift(0), Leg::Walk(400.)]);
    assert_eq!(legs((400., 2), (60., -1)), [Leg::Walk(254.), Leg::Lift(-1), Leg::Walk(60.)]);
    assert_eq!(legs((400., 2), (600., 2)), [Leg::Walk(600.)]);
}

#[test]
fn who_gets_work_walks_to_its_room_and_may_turn_back() {
    let (working, resting) = ([busy("1", "b"), rest("2", "a")], [rest("1", "b"), rest("2", "a")]);
    let building = build(&projects(), &working);
    let (desk, den) = (spots(&building, &working).get("1").unwrap().clone(), spots(&building, &resting).get("1").unwrap().clone());
    let mut traffic = Traffic::new(building.clone());
    assert!(traffic.travel("1", &den, &desk));
    let path = follow(&mut traffic, "1");
    assert!(path.iter().any(|(x, level, _)| *x > 190. && *x < 234. && *level == 1), "pasa por el puente");
    let (x, level, _) = path[path.len() - 1];
    assert!((x - desk.x - ADULT_CENTER).abs() < 4. && level == 2, "llega a su mesa");
    assert_eq!(traffic.lift.passenger, None);
    for (x, level, feet) in path { if feet != feet_of(level, building.street) as f32 { assert!(x > 165. && x < 185. || (x - 254.).abs() < 1., "flota en x {x}"); } }
    traffic.travel("1", &desk, &den);
    run(&mut traffic, 3.);
    traffic.travel("1", &den, &desk);
    assert_eq!(follow(&mut traffic, "1").last().unwrap().1, 2, "a mitad de camino da la vuelta");
    assert!(traffic.walkers.is_empty() && traffic.still());
}

#[test]
fn the_lift_takes_one_at_a_time_and_nobody_gets_stuck() {
    let chats: Vec<Chat> = (0..9).map(|index| busy(&format!("c{index}"), "b")).collect();
    let building = build(&projects(), &chats);
    let desks = spots(&building, &chats);
    let target = Spot { agent: Agent::Codex, room: den_of(Agent::Codex), level: 2, x: 20., ..desks.get("c0").unwrap().clone() };
    let mut traffic = Traffic::new(building);
    for chat in &chats[..8] { assert!(traffic.travel(&chat.id, desks.get(&chat.id).unwrap(), &target)); }
    assert!(!traffic.travel("c8", desks.get("c8").unwrap(), &target), "con demasiada gente, aparece ya allí");
    for _ in 0..2200 { traffic.step(TICK); assert!(traffic.walkers.iter().filter(|walker| walker.riding == Riding::Inside).count() <= 1); }
    assert!(traffic.walkers.is_empty());
}

#[test]
fn raising_a_floor_keeps_who_was_on_the_way_unless_its_floor_is_now_another() {
    let (before, after) = ([busy("1", "a")], [busy("1", "a"), rest("b", "b"), rest("c", "c")]);
    let (small, tall) = (build(&only("ga"), &before), build(&projects(), &after));
    let (den, desk) = (spots(&small, &[rest("1", "a")]).get("1").unwrap().clone(), spots(&small, &before).get("1").unwrap().clone());
    let mut traffic = Traffic::new(small);
    traffic.travel("1", &den, &desk);
    run(&mut traffic, 1.);
    traffic.rebuild(tall.clone());
    assert_eq!(traffic.walkers.len(), 1);
    assert_eq!(traffic.walkers[0].feet, feet_of(traffic.walkers[0].level, tall.street) as f32);
    let mut other = Traffic::new(tall);
    other.travel("x", &Spot { level: 2, x: 500., ..desk.clone() }, &Spot { level: 2, x: 300., ..desk.clone() });
    other.rebuild(build(&only("gac"), &after));
    assert!(other.walkers.is_empty());
    other.travel("ido", &desk, &den);
    other.keep(|_| false);
    assert!(other.walkers.is_empty(), "si su chat se cierra, desaparece");
}

#[test]
fn the_babies_come_and_go_and_leave_when_their_errand_ends() {
    let mut traffic = Traffic::new(build(&projects(), &[busy("1", "a")]));
    traffic.set_babies(&[Baby { id: "k".into(), agent: Agent::Claude, room: "1".into() }]);
    let (mut loads, mut levels) = (BTreeSet::new(), BTreeSet::new());
    for _ in 0..2900 { traffic.step(TICK); loads.insert(traffic.walkers[0].loaded); levels.insert(traffic.walkers[0].level); }
    assert_eq!((loads, levels), ([false, true].into(), [-1, 0, 1].into()), "pasan por el sótano y el vestíbulo");
    traffic.set_babies(&[]);
    run(&mut traffic, 60.);
    assert!(traffic.walkers.is_empty());
}

#[test]
fn the_van_waits_by_the_door_and_leaves_through_the_tunnel_when_the_changes_go_up() {
    let building = build(&projects(), &[rest("1", "a")]);
    let (garage, van) = (building.room("garage").unwrap().area, ATLAS.pieces["van"]);
    assert_eq!(garage.x + garage.w, INSIDE_X + INSIDE_W, "el garaje llega al muro de la calle");
    assert!(van.dx > 0 && van.dx + van.w <= garage.w && van.dy + van.h <= garage.h, "cabe aparcada");
    assert_eq!(ATLAS.pieces["basement"].w + ATLAS.pieces["basement"].dx, WIDTH, "el sótano no asoma por fuera del edificio");
    let mut traffic = Traffic::new(building);
    traffic.park(None, false);
    assert_eq!(traffic.van.away, None, "todavía no se sabe");
    traffic.park(Some(true), false);
    assert_eq!(traffic.van.away, Some(0.), "al abrir la vista ya está aparcada");
    assert!(traffic.still());
    traffic.park(Some(false), false);
    assert!(!traffic.still());
    let mut last = 0.;
    for _ in 0..215 { let Some(away) = traffic.van.away else { break }; assert!(away >= last); last = away; traffic.step(TICK); }
    assert!(last > (WIDTH - garage.x) as f32 && traffic.van.away.is_none(), "sale del dibujo");
    traffic.park(Some(true), false);
    assert!(traffic.van.away.unwrap() > (WIDTH - garage.x) as f32, "vuelve por donde se fue");
    run(&mut traffic, 12.);
    assert_eq!(traffic.van.away, Some(0.));
}

#[test]
fn a_capsule_goes_from_room_to_room_and_to_the_mail_if_the_chat_has_none() {
    let building = build(&projects(), &[rest("1", "a"), rest("2", "b")]);
    let target = building.room("2").unwrap().area;
    let street = building.street as f32;
    let mut traffic = Traffic::new(building);
    assert!(traffic.send("m", "1", "2"));
    assert!(!traffic.send("m", "1", "2"), "el mismo mensaje no sale dos veces");
    let capsule = &traffic.capsules[0];
    assert!(capsule.points.windows(2).all(|pair| pair[0].0 == pair[1].0 || pair[0].1 == pair[1].1), "solo tramos rectos");
    let last = capsule.points[capsule.points.len() - 1];
    assert!(last.0 > target.x as f32 && last.0 < (target.x + target.w) as f32 && last.1 > target.y as f32);
    assert_eq!((capsule.at().0, capsule.at().1), capsule.points[0]);
    assert!(traffic.send("n", "1", "en casa"));
    assert!(traffic.capsules[1].points.last().unwrap().1 > street - 64., "acaba en el correo de la planta baja");
    assert!(!traffic.send("o", "nadie", "tampoco"));
    run(&mut traffic, 30.);
    assert!(traffic.capsules.is_empty());
}

#[test]
fn who_runs_at_the_gym_comes_and_goes_without_jumping() {
    let spot = Spot { agent: Agent::Codex, x: 0., y: 0., flip: false, pose: Pose::Walk, room: "den-codex".into(), level: 2, seat: 0, lap: Some(42.) };
    let center = |time: f64| { let (x, flip) = pacing(&spot, Some(time)); x + if flip { 60. - ADULT_CENTER } else { ADULT_CENTER } };
    for tick in 0..172 { let time = f64::from(tick) * 0.07; assert!((center(time + 0.07) - center(time)).abs() < 3.); }
    assert_eq!(pacing(&spot, None), (0., false), "con movimiento reducido, quieto");
}

#[test]
fn the_drawing_grows_in_sharp_steps_and_scrolls_before_getting_tiny() {
    for ratio in [1., 1.25, 1.5, 2., 1.375] { for w in [420., 700., 1100., 1800., 3000.] { for street in [288, 900] { for focus in [Focus::All, Focus::Home, Focus::Hq] {
        let fit = fit_stage(View { w, h: 800. }, street, ratio, focus);
        let steps = fit.px * ratio * if fit.px * ratio < 2. { 4. } else { 2. };
        assert!((steps - steps.round()).abs() < 1e-4, "{} a {ratio}", fit.px);
        assert!(fit.px >= 1.4 - 1e-6 && fit.px <= 4. + 1e-6);
        assert!(fit.world.x >= 0 && fit.world.y >= SKY_ROOM && fit.world.w as f32 * fit.px >= w - 1e-2 && fit.world.h as f32 * fit.px >= 800. - 1e-2, "{w} a {ratio}, calle {street}, {focus:?}");
    } } } }
    for w in [1520., 1180.] { let fit = fit_stage(View { w, h: 850. }, 288, 1., Focus::All); assert!(!fit.scroll_x && !fit.scroll_y); }
    assert!(fit_stage(View { w: 1100., h: 800. }, 900, 1., Focus::All).scroll_y);
    for w in [420., 1180., 1520., 1900.] { for focus in [Focus::Home, Focus::Hq] {
        let view = View { w, h: 800. };
        let (whole, near) = (fit_stage(view, 288, 1., Focus::All), fit_stage(view, 288, 1., focus));
        assert!(near.px >= whole.px && (w < 1180. || near.px > whole.px && area_box(focus, 288, 100).w as f32 * near.px <= w), "{focus:?} a {w}");
    } }
}

#[test]
fn the_camera_centers_the_place_without_showing_what_is_outside_the_drawing() {
    let (view, building) = (View { w: 1200., h: 800. }, build(&projects(), &[rest("1", "a")]));
    for ratio in [1., 1.25] {
        let fit = fit_stage(view, building.street, ratio, Focus::All);
        for area in building.rooms.iter().map(|room| room.area).chain(building.floors.iter().map(|floor| floor.area)) {
            let camera = zoom_on(area, &fit, view, Taken { top: 56., right: 340., bottom: 0. }, ratio);
            assert!(camera.scale >= 1. - 1e-6 && camera.scale <= 3. + 1e-6 && camera.x <= 0. && camera.y <= 0.);
            let quarters = camera.scale * fit.px * ratio * 4.;
            assert!((quarters - quarters.round()).abs() < 1e-3, "nítido también de cerca: {quarters}");
            let left = (fit.world.x + area.x) as f32 * fit.px * camera.scale + camera.x;
            assert!(left >= -1. && left + area.w as f32 * fit.px * camera.scale <= view.w - 340. + 1., "queda a la vista: {left}");
        }
    }
}

#[test]
fn the_signs_use_only_letters_that_exist_and_fit() {
    let glyphs = &ATLAS.glyphs;
    assert_eq!(writable("  Gestión   de nóminas ", glyphs), "Gestión de nóminas");
    for text in ["Ünïcödé", "日本語", "a_b/c.d", "🦖 trex", "ÑANDÚ"] { assert!(writable(text, glyphs).chars().all(|letter| glyphs.contains_key(&letter))); }
    assert_eq!((writable("🦖 trex", glyphs).as_str(), writable("ÓSCAR", glyphs).as_str()), ("trex", "OSCAR"));
    let long = fit_text("un-proyecto-con-un-nombre-larguísimo", glyphs, 78);
    assert!(long.ends_with('…') && text_width(&long, glyphs) <= 78);
    assert_eq!(fit_text("trex", glyphs, 78), "trex");
}

#[test]
fn a_drawing_grows_without_gaps_or_overlaps_whatever_its_place() {
    // Lo que ocupa cada píxel suelto coincide con lo que ocupa en el fondo, aunque la ampliación no sea entera.
    for scale in [5, 6, 7, 9, 10, 13, 20, 26] {
        for at in -7..40 { assert_eq!(paint::on_screen(at + 1, scale) - paint::on_screen(at, scale), ((at * scale).rem_euclid(4) + scale) / 4); }
    }
    let light = paint::Sheet::read(Light::Day);
    let chats = [busy("1", "a"), chat("2", "b", Agent::Codex, Mood::Ask)];
    let building = build(&projects(), &chats);
    let spots = spots(&building, &chats);
    let world = Area { w: 800, h: 480, x: 58, y: 60 };
    let scene = paint::Scene { building: &building, chats: &chats, spots: &spots, extras: &paint::Extras { bones: 3, lava: 2, van: Some(true), terminals: 2, active: None }, world, sky: sky_at(12., world, building.street) };
    let back = light.still(&scene);
    let near = paint::enlarge(&back, 10, (100, 50), 640, 360);
    assert_eq!((near.size(0).width.0, near.size(0).height.0), (640, 360));
    let lit = paint::lit_rooms(&scene);
    assert!(lit.contains("1") && lit.contains("2") && lit.contains("servers") && !building.rooms.iter().any(|room| room.kind == RoomKind::Nook && room.project.as_deref() == Some("c") && lit.contains(room.key.as_str())));
    let still = paint::moving(&scene, None, None);
    assert_eq!(still, paint::moving(&scene, None, None));
    assert_ne!(still, paint::moving(&scene, None, Some(0.)));
    for one in &still {
        let (w, h) = one.size();
        let image = light.enlarged(one, 10, (2, 0));
        assert_eq!((image.size(0).width.0, image.size(0).height.0), ((2 + w * 10) / 4 + 2, h * 10 / 4 + 2));
    }
}
