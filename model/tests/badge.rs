//! Tests of `BadgeApp` over a window drawn in memory.
#![cfg(feature = "std")]

mod common;

use board_model::{
    badge::{
        app::Page,
        messages::{FromPhone, ToPhone},
        state::{Button, Effect},
        text::CHARSET,
    },
    touch,
};
use common::{
    Device, SCREENS, SHORT, SIZE, Texts, alert, long, opened, permission, question, show, waiting,
};

const BACKGROUND: [u8; 3] = [8, 8, 8];
const BLACK: [u8; 3] = [0, 0, 0];

fn distance(index: usize) -> f64 {
    let (x, y) = ((index % SIZE) as f64, (index / SIZE) as f64);
    (x + 0.5 - 233.0).hypot(y + 0.5 - 233.0)
}

// The round mask hides what is drawn outside the disc, so only the band inside its edge can
// tell a text that the screen would cut.
#[test]
fn every_screen_draws_inside_the_circle() {
    let texts = Texts {
        title: "Un titre très long ".repeat(11)[..200].into(),
        question: "Une question sans fin, ".repeat(12),
        answer: "Une réponse qui continue. ".repeat(47)[..1_200].into(),
    };
    for name in SCREENS {
        let pixels = show(name, &texts).pixels();
        if name == "veille" {
            assert!(pixels.iter().all(|&p| p == BLACK), "{name}: not black");
            continue;
        }
        assert!(pixels.iter().any(|&p| p != BACKGROUND), "{name}: blank");
        // A scrolled content may run under the edge; a fixed text may not.
        let scrolls = [
            "conversations",
            "messages",
            "reglages-pretes",
            "reglages",
            "wifi",
            "question",
            "autorisation-lecture",
            "attente",
        ]
        .iter()
        .any(|list| name.starts_with(list) && name != "reglages-oublier");
        let edge = pixels
            .iter()
            .enumerate()
            .all(|(i, &p)| !(229.0..=232.0).contains(&distance(i)) || p == BACKGROUND);
        assert!(scrolls || edge, "{name}: a text reaches the edge");
    }
}

#[test]
fn every_screen_is_reached() {
    let page = |name| show(name, &Texts::mockup()).app.scene().get_page();
    assert_eq!(page("accueil"), Page::Home);
    assert_eq!(page("ecoute"), Page::Listening);
    assert_eq!(page("traitement-question"), Page::Working);
    assert_eq!(page("reponse"), Page::Answer);
    assert_eq!(page("conversations-pretes"), Page::Conversations);
    assert_eq!(page("messages"), Page::Messages);
    assert_eq!(page("reglages"), Page::Settings);
    assert_eq!(page("panne-telephone"), Page::Failure);
    assert_eq!(page("veille"), Page::Asleep);
    let forget = show("reglages-oublier", &Texts::mockup());
    assert!(forget.app.scene().get_confirm());
}

#[test]
fn a_charge_never_read_is_not_shown() {
    let mut device = Device::new();
    assert_eq!(device.app.scene().get_battery(), "");
    device.app.power(device.now_ms, None, true);
    assert_eq!(device.app.scene().get_battery(), "");
    device.app.power(device.now_ms, Some(40), false);
    assert_eq!(device.app.scene().get_battery(), "40 %");
}

#[test]
fn french_letters_have_glyphs() {
    let mut device = Device::new();
    assert_eq!(device.app.scene().get_charset(), CHARSET);
    let mut draw = |letter: char| {
        device.app.scene().set_heading(String::from(letter).into());
        device.render()
    };
    // Not in the charset: nothing is drawn for it.
    let missing = draw('ж');
    for letter in "àâäçéèêëîïôöùûüÿœæÀÂÇÉÈÊËÎÏÔÙÛŒ«»’€…°".chars()
    {
        assert!(CHARSET.contains(letter), "{letter} is not accepted");
    }
    for letter in CHARSET.chars().filter(|&c| c != ' ') {
        assert!(draw(letter) != missing, "{letter} draws nothing");
    }
}

fn drain(device: &mut Device) -> Vec<Effect> {
    std::iter::from_fn(|| device.app.step(device.now_ms)).collect()
}

/// The list of conversations, its effects dropped.
fn listing() -> Device {
    let mut device = show("conversations", &Texts::mockup());
    drain(&mut device);
    device
}

#[test]
fn a_tap_chooses_a_line() {
    let mut device = listing();
    device.touch(touch::Event::Press(233, 120));
    device.touch(touch::Event::Release(233, 120));
    assert_eq!(
        drain(&mut device),
        [Effect::Phone(ToPhone::NewConversation)]
    );
    assert_eq!(device.app.scene().get_page(), Page::Home);
}

#[test]
fn a_swipe_that_scrolls_chooses_nothing() {
    let mut device = listing();
    device.drag((233, 320), (233, 120));
    assert_eq!(drain(&mut device), []);
    assert_eq!(device.app.scene().get_page(), Page::Conversations);
    assert!(device.app.scene().get_scroll() < 0.0);
    // Scrolled, so a downward swipe scrolls back and does not leave.
    device.drag((233, 120), (233, 320));
    assert_eq!(device.app.scene().get_page(), Page::Conversations);
}

#[test]
fn a_horizontal_swipe_closes_without_choosing() {
    let mut device = listing();
    device.drag((110, 120), (330, 120));
    assert_eq!(drain(&mut device), []);
    assert_eq!(device.app.scene().get_page(), Page::Home);
}

#[test]
fn a_new_content_starts_at_the_top() {
    let mut device = listing();
    device.drag((233, 320), (233, 120));
    assert!(device.app.scene().get_scroll() < 0.0);
    device.app.power(device.now_ms, Some(40), false);
    device.wait(1_000);
    assert!(
        device.app.scene().get_scroll() < 0.0,
        "a battery change moved it"
    );
    device.phone(FromPhone::Conversations(Vec::new()));
    assert_eq!(device.app.scene().get_scroll(), 0.0);

    let mut device = show("reponse", &Texts::mockup());
    device.drag((233, 320), (233, 120));
    assert!(device.app.scene().get_scroll() < 0.0);
    device.drag((330, 233), (110, 233));
    device.drag((110, 233), (330, 233));
    assert_eq!(device.app.scene().get_scroll(), 0.0);
}

#[test]
fn the_touch_that_wakes_does_nothing_else() {
    let mut device = show("veille", &Texts::mockup());
    drain(&mut device);
    device.drag((330, 233), (110, 233));
    assert_eq!(device.app.scene().get_page(), Page::Home);
    assert!(!device.app.asleep());
    assert_eq!(drain(&mut device), []);
    device.drag((330, 233), (110, 233));
    assert_eq!(device.app.scene().get_page(), Page::Conversations);
}

#[test]
fn a_finger_on_the_screen_postpones_sleep() {
    let mut device = Device::new();
    device.wait(14_000);
    device.touch(touch::Event::Press(233, 233));
    device.wait(14_000);
    assert!(!device.app.asleep());
}

#[test]
fn the_forget_button_asks_then_forgets() {
    let mut device = show("reglages-oublier", &Texts::mockup());
    drain(&mut device);
    assert!(device.app.scene().get_confirm());
    // « Oublier », the first of the two buttons.
    let mut y = 233;
    while device.app.scene().get_confirm() && y < 420 {
        device.tap(233, y);
        y += 20;
    }
    assert_eq!(device.app.scene().get_page(), Page::Pairing);
}

#[test]
fn the_second_press_of_pwr_shows_the_next_screen() {
    let mut device = show("accueil", &Texts::mockup());
    device.press(Button::Pwr);
    assert_eq!(device.app.scene().get_page(), Page::Home);
    device.press(Button::Pwr);
    assert_eq!(device.app.scene().get_page(), Page::Listening);
}

#[test]
fn an_idle_screen_is_not_drawn_again() {
    for name in ["accueil", "conversations", "reglages", "reponse", "veille"] {
        let mut device = show(name, &Texts::mockup());
        device.wait(100);
        assert!(!device.redraws(100), "{name} is drawn again");
    }
}

#[test]
fn an_answer_behind_the_list_leaves_it_where_it_is() {
    let mut device = show("traitement", &Texts::mockup());
    device.drag((330, 233), (110, 233));
    device.drag((233, 320), (233, 120));
    device.wait(2_000);
    let scroll = device.app.scene().get_scroll();
    assert!(scroll < 0.0);
    device.phone(FromPhone::Answer {
        turn: 1,
        text: "Oui.".into(),
        cut: false,
    });
    device.wait(16);
    assert_eq!(device.app.scene().get_scroll(), scroll);
}

#[test]
fn a_new_current_conversation_leaves_the_list_where_it_is() {
    let mut device = listing();
    device.drag((233, 320), (233, 120));
    device.wait(2_000);
    let scroll = device.app.scene().get_scroll();
    assert!(scroll < 0.0);
    device.phone(FromPhone::Current {
        id: Some("3".into()),
        title: "Autre".into(),
    });
    device.wait(16);
    assert_eq!(device.app.scene().get_scroll(), scroll);
}

/// The loop of a target, one turn every 16 ms.
fn run(device: &mut Device, ms: u64) {
    for _ in 0..ms / 16 {
        device.wait(16);
    }
    device.wait(ms % 16);
}

/// A list flung by a fast swipe, `frame_ms` per turn, still moving.
fn flung(frame_ms: u64) -> Device {
    let mut device = listing();
    device.turn(frame_ms, [touch::Event::Press(233, 350)]);
    device.turn(frame_ms, [touch::Event::Move(233, 283)]);
    // The last move and the release come in the same turn: Slint flings nothing when they
    // are more than 40 ms apart.
    let last = [
        touch::Event::Move(233, 217),
        touch::Event::Release(233, 150),
    ];
    device.turn(frame_ms, last);
    device.turn(frame_ms, []);
    let before = device.app.scene().get_scroll();
    device.turn(frame_ms, []);
    assert!(device.app.scene().get_scroll() < before, "no inertia");
    device
}

/// A finger put down for `held_ms` on a line, and what it did up to half a second later.
fn touch_a_line(device: &mut Device, frame_ms: u64, held_ms: u64) -> Vec<Effect> {
    let mut effects = device.turn(frame_ms, [touch::Event::Press(233, 200)]);
    for _ in 1..held_ms / frame_ms {
        effects.extend(device.turn(frame_ms, []));
    }
    effects.extend(device.turn(frame_ms, [touch::Event::Release(233, 200)]));
    for _ in 0..500 / frame_ms {
        effects.extend(device.turn(frame_ms, []));
    }
    effects
}

#[test]
fn the_touch_that_stops_a_fling_chooses_nothing() {
    for (frame_ms, held_ms) in [(16, 60), (16, 150), (60, 60), (60, 150)] {
        let mut device = flung(frame_ms);
        let effects = touch_a_line(&mut device, frame_ms, held_ms);
        assert_eq!(effects, [], "frames of {frame_ms} ms, held {held_ms} ms");
        assert_eq!(device.app.scene().get_page(), Page::Conversations);
    }
}

#[test]
fn a_list_at_rest_after_a_fling_lets_a_line_be_chosen() {
    for frame_ms in [16, 60] {
        let mut device = flung(frame_ms);
        let mut scroll = 0.0;
        while scroll != device.app.scene().get_scroll() {
            scroll = device.app.scene().get_scroll();
            // Long enough for the end of the fling to move it, whatever the frame.
            for _ in 0..300 / frame_ms {
                device.turn(frame_ms, []);
            }
        }
        let effects = touch_a_line(&mut device, frame_ms, 60);
        assert_eq!(effects.len(), 1, "frames of {frame_ms} ms: {effects:?}");
        assert_eq!(device.app.scene().get_page(), Page::Home);
    }
}

#[test]
fn a_list_that_changes_under_the_finger_chooses_nothing() {
    let mut device = listing();
    device.touch(touch::Event::Press(233, 160));
    device.wait(20);
    device.phone(FromPhone::Conversations(Vec::new()));
    device.wait(20);
    device.touch(touch::Event::Release(233, 160));
    device.wait(200);
    assert_eq!(drain(&mut device), []);
    assert_eq!(device.app.scene().get_page(), Page::Conversations);
}

#[test]
fn an_answer_under_the_finger_chooses_nothing() {
    let mut device = show("traitement", &Texts::mockup());
    device.drag((330, 233), (110, 233));
    drain(&mut device);
    device.touch(touch::Event::Press(233, 160));
    device.wait(20);
    device.phone(FromPhone::Answer {
        turn: 1,
        text: "Oui.".into(),
        cut: false,
    });
    device.wait(20);
    device.touch(touch::Event::Release(233, 160));
    device.wait(200);
    assert_eq!(drain(&mut device), []);
    assert_eq!(device.app.scene().get_page(), Page::Conversations);
}

#[test]
fn a_held_button_acts_at_its_release() {
    let mut device = show("reglages-oublier", &Texts::mockup());
    device.touch(touch::Event::Press(233, 245));
    run(&mut device, 750);
    device.touch(touch::Event::Release(233, 245));
    device.wait(200);
    assert_eq!(device.app.scene().get_page(), Page::Pairing);
}

#[test]
fn a_second_device_does_not_turn_the_clock_back() {
    let mut first = Device::new();
    first.wait(1_000);
    assert!(Device::new().now_ms >= first.now_ms);
}

#[test]
fn the_settings_rows_open_the_pages_and_the_keyboard_types() {
    let page = |name| show(name, &Texts::mockup()).app.scene().get_page();
    assert_eq!(page("wifi-liste"), Page::Networks);
    assert_eq!(page("clavier-vide"), Page::Password);
    assert_eq!(page("maj-disponible"), Page::Update);
    let typed = show("clavier-saisie", &Texts::mockup());
    assert_eq!(typed.app.scene().get_password(), "••••••••");
    assert!(typed.app.scene().get_can_connect());
    let refused = show("clavier-refuse", &Texts::mockup());
    assert_eq!(
        refused.app.scene().get_password_note(),
        "Mot de passe refusé"
    );
}

/// Lets the app act on a button that a test invoked, as the release of a finger does.
fn released(device: &mut Device) {
    device.touch(touch::Event::Cancel);
    device.wait(16);
}

/// What the radio is asked once `press` has run on the screen `name`.
fn asked(name: &str, press: impl Fn(&Device)) -> Vec<&'static str> {
    let mut device = show(name, &Texts::mockup());
    device.radio.asked.borrow_mut().clear();
    press(&device);
    released(&mut device);
    device.radio.asked.take()
}

#[test]
fn the_buttons_of_the_pages_reach_the_radio() {
    let rescan = asked("wifi-liste", |device| device.app.scene().invoke_rescan());
    assert_eq!(rescan, ["scan"]);
    let forget = asked("wifi-liste", |device| {
        device.app.scene().invoke_forget_network();
    });
    assert_eq!(forget, ["forget"]);
    let cancel = asked("clavier-connexion", |device| {
        device.app.scene().invoke_cancel();
    });
    assert_eq!(cancel, ["cancel"]);
    let check = asked("maj-a-jour", |device| {
        device.app.scene().invoke_check_update();
    });
    assert_eq!(check, ["check"]);
    // « Réessayer » is the same button as « Installer ».
    for name in ["maj-disponible", "maj-echec"] {
        let install = asked(name, |device| device.app.scene().invoke_install());
        assert_eq!(install, ["install"], "{name}");
    }
}

#[test]
fn the_keys_of_the_keyboard_erase_and_show() {
    let mut typed = show("clavier-saisie", &Texts::mockup());
    typed.app.scene().invoke_erase();
    released(&mut typed);
    assert_eq!(typed.app.scene().get_password(), "•••••••");
    typed.app.scene().invoke_toggle_shown();
    released(&mut typed);
    assert_eq!(typed.app.scene().get_password(), "azertyu");
}

#[test]
fn the_wifi_row_opens_the_list() {
    let mut device = show("reglages-eteint", &Texts::mockup());
    device.app.scene().invoke_open_wifi();
    released(&mut device);
    assert_eq!(device.app.scene().get_page(), Page::Networks);
}

const REFUSE: (u16, u16) = (145, 301);
const ALLOW: (u16, u16) = (312, 301);

fn page_of(device: &Device) -> Page {
    device.app.scene().get_page()
}

fn sent(effects: Vec<Effect>) -> Vec<ToPhone> {
    effects
        .into_iter()
        .filter_map(|effect| match effect {
            Effect::Phone(message) => Some(message),
            _ => None,
        })
        .collect()
}

/// A tap, and what left the badge because of it.
fn tapped(device: &mut Device, (x, y): (u16, u16)) -> Vec<ToPhone> {
    drain(device);
    let mut effects = device.turn(16, [touch::Event::Press(x, y)]);
    effects.extend(device.turn(120, [touch::Event::Release(x, y)]));
    sent(effects)
}

fn decide(allow: bool) -> ToPhone {
    ToPhone::Decide {
        id: "a".into(),
        allow,
    }
}

#[test]
fn each_alert_page_matches_its_screen() {
    let page = |name| page_of(&show(name, &Texts::mockup()));
    assert_eq!(page("alerte-question"), Page::Alert);
    assert_eq!(page("alerte-autorisation"), Page::Alert);
    assert_eq!(page("alerte-message"), Page::Alert);
    assert_eq!(page("question"), Page::Question);
    assert_eq!(page("autorisation"), Page::Permission);
    let done = |name| {
        let device = show(name, &Texts::mockup());
        let scene = device.app.scene();
        (scene.get_done_title(), scene.get_done_text())
    };
    assert_eq!(
        done("envoyee"),
        ("Réponse envoyée".into(), "Départ 10 h 46".into())
    );
    assert_eq!(
        done("autorisee"),
        ("Action autorisée".into(), "Envoyer un e-mail".into())
    );
    assert_eq!(
        done("deja-traite"),
        (
            "Déjà traité".into(),
            "Tu as répondu depuis Open WebUI.".into()
        )
    );
}

#[test]
fn a_short_permission_can_be_allowed_at_once() {
    let mut device = show("autorisation", &Texts::mockup());
    assert!(device.app.scene().get_can_allow());
    assert_eq!(tapped(&mut device, ALLOW), [decide(true)]);
    // Locked until the result.
    assert!(device.app.scene().get_locked());
    assert!(!device.app.scene().get_can_allow());
    assert_eq!(tapped(&mut device, REFUSE), []);
}

#[test]
fn allow_appears_at_the_end_of_the_text() {
    let mut device = show("autorisation-longue", &Texts::mockup());
    assert!(!device.app.scene().get_can_allow());
    assert_eq!(tapped(&mut device, ALLOW), []);
    device.wait(600);
    device.tap(233, 190);
    device.wait(600);
    assert!(device.app.scene().get_reading());
    assert!(!device.app.scene().get_can_allow());
    for _ in 0..4 {
        device.drag((233, 400), (233, 60));
        device.wait(2_000);
    }
    assert!(device.app.scene().get_can_allow());
}

#[test]
fn a_permission_that_is_cut_is_only_refused() {
    let mut device = show("autorisation-coupee", &Texts::mockup());
    assert!(!device.app.scene().get_allowable());
    assert!(!device.app.scene().get_can_allow());
    assert_eq!(tapped(&mut device, ALLOW), []);
    device.wait(600);
    // Alone, "Refuser" is in the middle.
    assert_eq!(tapped(&mut device, (233, REFUSE.1)), [decide(false)]);
}

#[test]
fn a_new_content_is_read_again_from_the_top() {
    let mut device = show("autorisation-lecture", &Texts::mockup());
    for _ in 0..4 {
        device.drag((233, 400), (233, 60));
        device.wait(2_000);
    }
    assert!(device.app.scene().get_can_allow());
    let longer = format!("{}\nEncore : oui", long());
    device.phone(alert("a", "Mail à Camille", permission(&longer, false)));
    device.wait(16);
    device.wait(600);
    assert_eq!(device.app.scene().get_scroll(), 0.0);
    assert!(!device.app.scene().get_reading());
    assert!(!device.app.scene().get_can_allow());
    // A short one after it counts at once.
    device.phone(alert("a", "Mail à Camille", permission(SHORT, false)));
    device.wait(16);
    device.wait(16);
    assert!(device.app.scene().get_can_allow());
}

#[test]
fn a_press_begun_before_a_new_content_does_nothing() {
    let mut device = show("autorisation", &Texts::mockup());
    drain(&mut device);
    device.touch(touch::Event::Press(ALLOW.0, ALLOW.1));
    device.phone(alert("a", "Mail à Camille", permission("Autre", false)));
    device.wait(600);
    let effects = device.turn(16, [touch::Event::Release(ALLOW.0, ALLOW.1)]);
    assert_eq!(sent(effects), []);
    assert!(!device.app.scene().get_locked());
}

#[test]
fn a_choice_row_sends_its_index_after_scrolling() {
    let mut device = show("question-bas", &Texts::mockup());
    assert!(device.app.scene().get_scroll() < 0.0);
    // The last row, over « PWR deux fois pour répondre à la voix ».
    let mut chosen = Vec::new();
    for y in (150..340).rev().step_by(20) {
        chosen = tapped(&mut device, (233, y));
        if !chosen.is_empty() {
            break;
        }
    }
    assert_eq!(
        chosen,
        [ToPhone::Choose {
            id: "a".into(),
            question: 0,
            choice: 2
        }]
    );
}

#[test]
fn the_next_question_starts_at_the_top() {
    let mut device = show("question-bas", &Texts::mockup());
    device.phone(alert("a", "Week-end à Annecy", question(1, 3)));
    assert_eq!(device.app.scene().get_scroll(), 0.0);
    assert_eq!(device.app.scene().get_progress(), "Question 2 sur 3");
}

#[test]
fn waiting_rows_come_first() {
    let mut device = show("attente", &Texts::mockup());
    let rows = device.app.scene().get_waiting();
    let shown: Vec<_> = slint::Model::iter(&rows)
        .map(|row| (row.title.to_string(), row.sub.to_string()))
        .collect();
    assert_eq!(
        shown[0],
        ("Week-end à Annecy".into(), "Question en attente".into())
    );
    assert_eq!(shown[1], ("Mail à Camille".into(), "À autoriser".into()));
    assert_eq!(
        shown[2],
        ("Semis de printemps".into(), "Nouveau message".into())
    );
    device.wait(600);
    assert_eq!(
        tapped(&mut device, (233, 150)),
        [ToPhone::OpenAlert("w0".into())]
    );
    // The conversations keep their own ranks under them.
    device.wait(600);
    device.drag((233, 420), (233, 100));
    device.wait(2_000);
    let mut chosen = Vec::new();
    for y in (100..440).step_by(20) {
        chosen = tapped(&mut device, (233, y));
        if chosen.iter().any(|m| matches!(m, ToPhone::NewConversation)) {
            break;
        }
        if !chosen.is_empty() && !matches!(chosen[0], ToPhone::OpenAlert(_)) {
            break;
        }
        device.wait(100);
    }
    assert_eq!(chosen, [ToPhone::NewConversation]);
}

#[test]
fn home_tells_how_many_wait() {
    let mut device = Device::new();
    device.phone(FromPhone::Link(true));
    let said = |device: &mut Device, count| {
        device.phone(waiting(count));
        device.wait(16);
        device.app.scene().get_awaited().to_string()
    };
    assert_eq!(said(&mut device, 0), "");
    assert_eq!(said(&mut device, 1), "1 en attente");
    assert_eq!(said(&mut device, 2), "2 en attente");
    device.tap(233, 270);
    assert_eq!(page_of(&device), Page::Conversations);
}

#[test]
fn a_tap_opens_an_alert_and_chooses_nothing() {
    let mut device = show("alerte-question", &Texts::mockup());
    assert_eq!(tapped(&mut device, (233, 233)), []);
    assert_eq!(page_of(&device), Page::Question);
    opened(&mut device, "Week-end à Annecy", question(1, 2));
    assert_eq!(page_of(&device), Page::Question);
}

#[test]
fn the_reading_view_is_not_read_before_it_is_drawn() {
    let mut device = show("autorisation-longue", &Texts::mockup());
    device.wait(600);
    device.touch(touch::Event::Press(233, 190));
    device.wait(120);
    // In one round of the loop: the release that opens the text, then a second alert, whose
    // receipt is an effect, so the loop steps twice before it draws.
    device.touch(touch::Event::Release(233, 190));
    device.phone(alert("b", "Autre", permission(SHORT, false)));
    device.turn(16, []);
    let scene = device.app.scene();
    assert!(scene.get_reading());
    assert!(scene.get_scroll_max() > 0.0);
    assert!(!scene.get_can_allow());
}

#[test]
fn a_new_title_shows_without_leaving_the_place_read() {
    let mut device = show("question-bas", &Texts::mockup());
    let scroll = device.app.scene().get_scroll();
    device.phone(alert("a", "Week-end à Lyon", question(0, 3)));
    device.wait(16);
    assert_eq!(device.app.scene().get_request_title(), "Week-end à Lyon");
    assert_eq!(device.app.scene().get_scroll(), scroll);
}
